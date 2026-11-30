//! 前台就地编辑（分包）。
//!
//! 三处入口共用一个编辑器（[`InlineVariant`]）：阅读页、笔记流里的随记，以及笔记流顶部
//! 发布框展开的新笔记。站长在阅读页点「编辑」，正文栏原地变成编辑器：标题是同样大小的衬线输入框，正文是排版
//! 一致的 Tiptap，左栏换成版本状态，页面顶部保持原样；保存状态与操作收进正文栏底部的
//! 悬浮操作条。更多设置（版本、笔记本、知识库、历史版本、回收站）复用后台的
//! [`MetadataPanel`]，桌面从右侧浮出，手机用底部抽屉。工作稿停止输入后自动保存，
//! 读者只看到发布后的版本。
//!
//! 视图与接口客户端都在 `#[leptos::lazy]` 分包里，访客不会下载；样式在 admin.css
//! （`styles/pages/notes-edit.css`），站长打开笔记页时随页面声明。

use leptos::ev::KeyboardEvent;
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::composer::{focus_editor, NoteComposer};
use super::drafts::use_draft_protection;
use super::metadata::MetadataPanel;
use super::parse_tags;
use super::save::{persist, use_autosave};
use super::state::{use_editor_state, EditorState, SaveStatus};
use crate::api::error::ApiError;
use crate::api::notes::{act_on_note, get_owned_note, save_note};
use crate::components::ui::{
    button_class, use_toast, BottomSheet, ButtonSize, ButtonVariant, Icon, IconName,
    SegmentedControl, SegmentedItem, SegmentedKind, SegmentedSize, StatusDot,
};
use crate::models::note::{Note, NoteAction, NoteDraft, NoteKind};
use crate::routes::Route;
use crate::utils::time::{sleep_ms, ymd};

/// 编辑器出现在哪里。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum InlineVariant {
    /// 阅读页：左栏换成版本状态，正文栏原地变成编辑器。
    Document,
    /// 笔记流里的随记：时间列不动，正文原地变成编辑器。
    Moment,
    /// 笔记流顶部发布框展开的新笔记：与发布框同形的卡片。
    Compose,
}

/// [`inline_note_editor`] 的参数。
pub(crate) struct InlineEditorProps {
    pub variant: InlineVariant,
    /// 本地恢复副本的归属（站长的用户 id），与后台编辑同一条笔记时共用副本。
    pub owner: i32,
    /// 要编辑的笔记（完整工作稿）；`None` 为新笔记。
    pub note: Option<Note>,
    /// 发布框带过来的内容（类型、正文、标签），写在 `note` 之上；其余入口为 `None`。
    pub seed: Option<NoteDraft>,
    /// 编辑器挂进页面后调用：调用方这时才收起原来的视图，中间没有空白帧。
    pub on_mount: Callback<()>,
    /// 退出编辑，带上最后保存的笔记：发布、撤回、移入回收站（`deleted_at`）等状态都在里面。
    /// 新笔记什么都没保存就取消时为 `None`。
    pub on_close: Callback<Option<Note>>,
}

/// 就地编辑视图（分包）。浏览器端先调用 `preload_inline_editor` 预加载分包，
/// 再在 `<Suspense>` 里等待视图。
#[leptos::lazy]
pub(crate) fn inline_note_editor(props: InlineEditorProps) -> AnyView {
    let InlineEditorProps {
        variant,
        owner,
        note,
        seed,
        on_mount,
        on_close,
    } = props;
    view! { <InlineNoteEditor variant owner note seed on_mount on_close/> }.into_any()
}

/// 提前下载就地编辑视图的分包，点「编辑」时与取数并行。
#[cfg(feature = "hydrate")]
pub(crate) async fn preload_inline_editor() {
    __preload_inline_note_editor().await;
}

/// 读取要编辑的完整笔记（工作稿、版本号、笔记本）。分包：访客不加载接口客户端。
#[leptos::lazy]
pub(crate) async fn load_owned_note(id: i32) -> Result<Note, ApiError> {
    get_owned_note(id, None).await
}

/// [`quick_publish`] 失败：`saved` 为已经存下、但没发布成功的笔记。
pub(crate) struct QuickPublishFailure {
    pub saved: Option<Box<Note>>,
    pub error: ApiError,
}

impl QuickPublishFailure {
    fn new(saved: Option<Note>, error: ApiError) -> Self {
        Self {
            saved: saved.map(Box::new),
            error,
        }
    }
}

/// 发布框的「发布」：存成笔记并立即发布。保存成功、发布失败时把已保存的笔记交回
/// （[`QuickPublishFailure::saved`]），重试只补发布；正文或标签改过则先更新这条笔记，
/// 不会多出一条重复的私密草稿。
#[leptos::lazy]
pub(crate) async fn quick_publish(
    saved: Option<Note>,
    draft: NoteDraft,
) -> Result<Note, QuickPublishFailure> {
    let note = match saved {
        Some(note) if note.content_md == draft.content_md && note.tags == draft.tags => note,
        Some(note) => {
            let update = NoteDraft {
                id: Some(note.id),
                expected_version: Some(note.version),
                notebook_ids: note.notebook_ids.clone(),
                ..draft
            };
            match save_note(update, Some(note.notebook_ids.clone())).await {
                Ok(updated) => updated,
                Err(error) => return Err(QuickPublishFailure::new(Some(note), error)),
            }
        }
        None => save_note(draft, None)
            .await
            .map_err(|error| QuickPublishFailure::new(None, error))?,
    };
    act_on_note(note.id, note.version, NoteAction::Publish)
        .await
        .map_err(|error| QuickPublishFailure::new(Some(note), error))
}

/// 版本差几个；`None` 表示快照与工作稿一致或还没有快照。
fn behind(work: Option<i32>, snapshot: Option<i32>) -> Option<i32> {
    match (work, snapshot) {
        (Some(w), Some(s)) if w > s => Some(w - s),
        _ => None,
    }
}

/// 快照状态点的语气：最新为陶土色，落后为警示色，没有快照为灰。
fn snapshot_tone(work: Option<i32>, snapshot: Option<i32>) -> &'static str {
    match snapshot {
        None => "muted",
        Some(_) if behind(work, snapshot).is_some() => "warning",
        Some(_) => "clay",
    }
}

/// 发布按钮的文字：已与工作稿一致、更新已有公开版、首次发布。
fn publish_label(up_to_date: bool, published: bool) -> &'static str {
    if up_to_date {
        "已发布"
    } else if published {
        "发布更新"
    } else {
        "发布"
    }
}

/// 等进行中的保存结束，再存下尚未保存的修改。图片还在上传、保存失败或编辑器已关闭时
/// 返回 false，编辑器保持打开，原因显示在操作条上。
async fn settle(state: EditorState) -> bool {
    for _ in 0..100 {
        if !state.busy_now() {
            break;
        }
        sleep_ms(100).await;
    }
    match state.dirty_now() {
        Some(true) => persist(state, None).await,
        Some(false) => !state.busy_now(),
        None => false,
    }
}

/// 视口是否为手机宽度（与样式断点 767px 一致）；设置面板据此选底部抽屉。
fn narrow_viewport() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        web_sys::window()
            .and_then(|w| w.inner_width().ok())
            .and_then(|w| w.as_f64())
            .is_some_and(|w| w < 768.0)
    }
    #[cfg(not(target_arch = "wasm32"))]
    false
}

#[component]
fn InlineNoteEditor(
    variant: InlineVariant,
    owner: i32,
    note: Option<Note>,
    seed: Option<NoteDraft>,
    on_mount: Callback<()>,
    on_close: Callback<Option<Note>>,
) -> impl IntoView {
    let toast = use_toast();
    let created = note.as_ref().map(|n| ymd(&n.created_at, '.'));
    // 已有笔记与后台编辑共用本地副本；发布框展开的新笔记单独一份。
    let slot = note
        .as_ref()
        .map(|n| n.id.to_string())
        .unwrap_or_else(|| "front-new".into());
    let state = use_editor_state(note, toast);
    if let Some(seed) = seed {
        state.tags.set(seed.tags.join(", "));
        state.draft.update(|draft| {
            draft.kind = seed.kind;
            draft.title = seed.title;
            draft.content_md = seed.content_md;
            draft.tags = seed.tags;
        });
    }
    let (recovery, cache_failed) = use_draft_protection(owner, slot, state.draft, move || {
        state.dirty() || state.busy() || state.uploading.get()
    });
    use_autosave(state, recovery);
    // 挂进页面之后再让调用方收起原来的视图。
    Effect::new(move |_| on_mount.run(()));

    let error = Memo::new(move |_| state.error());
    let recovering = Memo::new(move |_| recovery.with(Option::is_some));
    let dirty = Memo::new(move |_| state.dirty());
    let work = Memo::new(move |_| state.saved.with(|n| n.as_ref().map(|n| n.version)));
    let published = Memo::new(move |_| {
        state
            .saved
            .with(|n| n.as_ref().and_then(|n| n.published_version))
    });
    let knowledge = Memo::new(move |_| {
        state
            .saved
            .with(|n| n.as_ref().and_then(|n| n.knowledge_version))
    });
    let status = Memo::new(move |_| {
        SaveStatus::of(
            state.busy(),
            !error.get().is_empty(),
            dirty.get(),
            recovering.get(),
            work.get(),
        )
    });
    let failed = Memo::new(move |_| status.get() == SaveStatus::Failed);
    let locked = Memo::new(move |_| state.busy() || recovering.get());
    let up_to_date =
        Memo::new(move |_| !dirty.get() && work.get().is_some() && published.get() == work.get());
    let kind = Memo::new(move |_| state.draft.with(|d| d.kind));

    let drawer_open = RwSignal::new(false);
    let sheet_open = RwSignal::new(false);
    let open_settings = move || {
        if narrow_viewport() {
            sheet_open.set(true);
        } else {
            drawer_open.update(|open| *open = !*open);
        }
    };

    let save_now = move || {
        spawn_local(async move {
            persist(state, None).await;
        });
    };
    // 「完成」「取消」：存下未保存的修改再退出。新笔记什么都没写时直接收起。
    let finish = move || {
        spawn_local(async move {
            let untouched = state.saved_now() == Some(None) && state.dirty_now() == Some(false);
            if untouched {
                on_close.run(None);
            } else if settle(state).await {
                if let Some(saved) = state.saved_now() {
                    on_close.run(saved);
                }
            }
        });
    };
    let publish = move || {
        spawn_local(async move {
            // 自动保存可能正在进行：等它结束，发布的才是最新内容。
            for _ in 0..100 {
                if !state.busy_now() {
                    break;
                }
                sleep_ms(100).await;
            }
            if persist(state, Some(NoteAction::Publish)).await {
                if let Some(saved) = state.saved_now() {
                    on_close.run(saved);
                }
            }
        });
    };
    // 设置面板里移入回收站：带着已删除的笔记退出，调用方决定去向。
    let trashed = Callback::new(move |()| {
        if let Some(saved) = state.saved_now() {
            on_close.run(saved);
        }
    });

    let rail = (variant == InlineVariant::Document).then(|| {
        let hint = move || match (published.get(), behind(work.get(), published.get())) {
            (None, _) => ("private", "未公开：访客看不到这条笔记。".to_string()),
            (Some(_), Some(n)) => (
                "ahead",
                format!("工作稿比公开版新 {n} 个版本，发布后读者才能看到。"),
            ),
            (Some(_), None) => ("", "公开版与工作稿一致。".to_string()),
        };
        view! {
            <aside class="notes-side note-rail note-edit-rail" aria-label="编辑状态">
                <a class="notes-back page-back" href=Route::Notes.to_string()>
                    <Icon name=IconName::ArrowLeft size=14/>
                    "全部笔记"
                </a>
                <div class="note-rail-book">
                    <p class="notes-side-label">"版本"</p>
                </div>
                <ul class="note-edit-versions">
                    <li>
                        <StatusDot label="工作稿"/>
                        <span class="note-edit-version-num">
                            {move || work.get().map(|v| format!("v{v}")).unwrap_or_default()}
                        </span>
                    </li>
                    <li>
                        <StatusDot
                            label="公开版"
                            tone=Signal::derive(move || {
                                snapshot_tone(work.get(), published.get()).to_string()
                            })
                        />
                        <span class="note-edit-version-num">
                            {move || {
                                published
                                    .get()
                                    .map(|v| format!("v{v}"))
                                    .unwrap_or_else(|| "未公开".into())
                            }}
                        </span>
                    </li>
                    <li>
                        <StatusDot
                            label="AI 知识库"
                            tone=Signal::derive(move || {
                                snapshot_tone(work.get(), knowledge.get()).to_string()
                            })
                        />
                        <span class="note-edit-version-num">
                            {move || {
                                knowledge
                                    .get()
                                    .map(|v| format!("v{v}"))
                                    .unwrap_or_else(|| "未收录".into())
                            }}
                        </span>
                    </li>
                </ul>
                <p class="note-edit-rail-hint" data-tone=move || hint().0>
                    {move || hint().1}
                </p>
                <button
                    class="notes-side-item note-edit-rail-more"
                    type="button"
                    aria-controls="note-edit-drawer"
                    on:click=move |_| open_settings()
                >
                    <Icon name=IconName::SlidersHorizontal size=15 class="notes-side-icon"/>
                    <span class="notes-side-text">"更多设置"</span>
                </button>
            </aside>
        }
    });

    let indicator = move || {
        if failed.get() {
            view! {
                <button
                    class="write-status"
                    type="button"
                    data-tone=move || status.get().tone()
                    data-state=move || status.get().key()
                    title=move || error.get()
                    on:click=move |_| save_now()
                >
                    <span class="write-status-dot" aria-hidden="true"></span>
                    <span role="status">{move || status.get().label()}</span>
                </button>
            }
            .into_any()
        } else {
            view! {
                <span
                    class="write-status"
                    data-tone=move || status.get().tone()
                    data-state=move || status.get().key()
                    data-pulse=move || (status.get() == SaveStatus::Saving).then_some("true")
                >
                    <span class="write-status-dot" aria-hidden="true"></span>
                    <span role="status" aria-live="polite">
                        {move || status.get().label()}
                    </span>
                </span>
            }
            .into_any()
        }
    };

    let banner = move || {
        recovery.get().map(|local| {
            view! {
                <div class="write-banner" role="alert">
                    <Icon name=IconName::RotateCcwClock size=18/>
                    <div>
                        <p class="write-banner-title">"这个标签页留有未保存的内容"</p>
                        <p>
                            "恢复只修改工作稿，不会发布；若服务端已有新版本，请先核对内容。选择之前编辑器暂停输入。"
                        </p>
                        <div class="write-banner-actions">
                            <button
                                class=button_class(ButtonVariant::Primary, ButtonSize::Sm)
                                type="button"
                                on:click=move |_| {
                                    state.restore_local(local.clone());
                                    recovery.set(None);
                                }
                            >
                                "恢复未保存内容"
                            </button>
                            <button
                                class=button_class(ButtonVariant::Ghost, ButtonSize::Sm)
                                type="button"
                                on:click=move |_| recovery.set(None)
                            >
                                "使用服务端版本"
                            </button>
                        </div>
                    </div>
                </div>
            }
        })
    };

    let kind_tabs = (variant != InlineVariant::Moment).then(|| {
        view! {
            <div class="note-document-kicker note-edit-kicker">
                <SegmentedControl
                    class="note-edit-kind"
                    aria_label="笔记类型"
                    kind=SegmentedKind::Radio
                    size=SegmentedSize::Sm
                    items=vec![
                        SegmentedItem::new("moment".to_string(), "随记"),
                        SegmentedItem::new("topic".to_string(), "主题笔记"),
                    ]
                    value=Signal::derive(move || kind.get().as_str().to_string())
                    on_change=Callback::new(move |value: String| {
                        if !locked.get_untracked() {
                            state
                                .draft
                                .update(|d| {
                                    d.kind = if value == "topic" {
                                        NoteKind::Topic
                                    } else {
                                        NoteKind::Moment
                                    };
                                });
                        }
                    })
                />
            </div>
        }
    });
    let title_class = match variant {
        InlineVariant::Document => "note-document-title note-edit-title",
        InlineVariant::Moment => "note-moment-title note-edit-title",
        InlineVariant::Compose => "note-edit-title note-edit-compose-title",
    };
    let meta = match variant {
        InlineVariant::Document => Some(
            view! {
                <p class="note-document-meta note-edit-meta tabular-nums">
                    <span>{created.map(|day| format!("记录于 {day}"))}</span>
                    <span>{move || work.get().map(|v| format!("工作稿 v{v}"))}</span>
                    <span>
                        {move || match published.get() {
                            Some(v) => format!("公开版 v{v}"),
                            None => "未公开".to_string(),
                        }}
                    </span>
                </p>
            }
            .into_any(),
        ),
        InlineVariant::Compose => Some(
            view! {
                <p class="note-document-meta note-edit-meta tabular-nums">
                    {move || match work.get() {
                        Some(v) => format!("已存为私密草稿 · 工作稿 v{v} · 发布后所有人可见"),
                        None => "新笔记 · 发布后所有人可见".to_string(),
                    }}
                </p>
            }
            .into_any(),
        ),
        InlineVariant::Moment => None,
    };
    let close_label = if variant == InlineVariant::Compose {
        "取消"
    } else {
        "完成"
    };
    let tags = state.tags;

    let content = view! {
        {banner}
        {move || {
            cache_failed
                .get()
                .then(|| {
                    view! {
                        <p class="write-notice" role="alert">
                            "浏览器无法保存本地恢复副本，请先保存到服务端再离开。"
                        </p>
                    }
                })
        }}
        {kind_tabs}
        <label class="sr-only" for="note-edit-title">
            "笔记标题"
        </label>
        <textarea
            id="note-edit-title"
            class=title_class
            rows="1"
            maxlength="200"
            readonly=move || recovering.get()
            placeholder=move || {
                if kind.get() == NoteKind::Moment {
                    "标题可选，先记下来…"
                } else {
                    "给这篇笔记一个标题"
                }
            }
            prop:value=move || state.draft.with(|d| d.title.clone())
            on:input=move |ev| {
                let value = event_target_value(&ev).replace(['\n', '\r'], "");
                state.draft.update(|d| d.title = value);
            }
            on:keydown=move |e: KeyboardEvent| {
                if e.key() == "Enter" && !e.is_composing() {
                    e.prevent_default();
                    focus_editor();
                }
            }
        >
            {state.draft.with_untracked(|d| d.title.clone())}
        </textarea>
        {meta}
        <label class="note-edit-tags">
            <Icon name=IconName::Tag size=13/>
            <span class="sr-only">"标签"</span>
            <input
                placeholder="添加标签，用逗号分隔"
                autocomplete="off"
                disabled=move || locked.get()
                prop:value=move || tags.get()
                on:input=move |ev| {
                    let value = event_target_value(&ev);
                    state.draft.update(|d| d.tags = parse_tags(&value));
                    tags.set(value);
                }
            />
        </label>
        <div class="note-document-body note-edit-body">
            <div class="write-editor-wrap" inert=move || recovering.get().then_some("true")>
                {move || {
                    let _ = state.editor_epoch.get();
                    let initial = state.draft.with_untracked(|d| d.content_md.clone());
                    view! {
                        <NoteComposer
                            initial=initial
                            on_change=Callback::new(move |md: String| {
                                state.draft.update(|d| d.content_md = md)
                            })
                            uploading=state.uploading
                        />
                    }
                }}
            </div>
        </div>
        <div class="note-edit-bar" role="toolbar" aria-label="编辑操作">
            {indicator}
            <div class="note-edit-bar-actions">
                <button
                    id="note-edit-settings"
                    class=button_class(ButtonVariant::Ghost, ButtonSize::Sm)
                    type="button"
                    aria-label="设置"
                    aria-controls="note-edit-drawer"
                    aria-expanded=move || (drawer_open.get() || sheet_open.get()).to_string()
                    on:click=move |_| open_settings()
                >
                    <Icon name=IconName::SlidersHorizontal size=15/>
                    <span class="note-edit-bar-label">"设置"</span>
                </button>
                <button
                    class=button_class(ButtonVariant::Ghost, ButtonSize::Sm)
                    type="button"
                    disabled=move || state.busy()
                    on:click=move |_| finish()
                >
                    {close_label}
                </button>
                {move || {
                    if up_to_date.get() {
                        // 公开版已是最新：安静的状态文字，不放一个褪色的主按钮。
                        view! {
                            <span class="note-edit-published">
                                <Icon name=IconName::Check size=14/>
                                {publish_label(true, true)}
                            </span>
                        }
                            .into_any()
                    } else {
                        view! {
                            <button
                                class=button_class(ButtonVariant::Primary, ButtonSize::Sm)
                                type="button"
                                disabled=move || locked.get()
                                on:click=move |_| publish()
                            >
                                {move || publish_label(false, published.get().is_some())}
                            </button>
                        }
                            .into_any()
                    }
                }}
            </div>
        </div>
    };
    let on_keydown = move |e: KeyboardEvent| {
        if (e.meta_key() || e.ctrl_key()) && e.key() == "s" {
            e.prevent_default();
            if !locked.get_untracked() {
                save_now();
            }
        }
    };
    let frame = match variant {
        InlineVariant::Document => view! {
            <article
                class="note-document note-edit"
                data-variant="document"
                aria-label="编辑笔记"
                on:keydown=on_keydown
            >
                {content}
            </article>
        }
        .into_any(),
        InlineVariant::Moment => view! {
            <div class="note-edit" data-variant="moment" role="group" aria-label="编辑随记" on:keydown=on_keydown>
                {content}
            </div>
        }
        .into_any(),
        InlineVariant::Compose => view! {
            <section class="note-edit note-edit-card" data-variant="compose" aria-label="写笔记" on:keydown=on_keydown>
                {content}
            </section>
        }
        .into_any(),
    };

    view! {
        {rail}
        {frame}
        {move || {
            drawer_open
                .get()
                .then(|| {
                    view! {
                        <div
                            id="note-edit-drawer"
                            class="note-edit-drawer"
                            on:keydown=move |e: KeyboardEvent| {
                                if e.key() == "Escape" {
                                    e.prevent_default();
                                    drawer_open.set(false);
                                }
                            }
                        >
                            <MetadataPanel
                                state
                                open=drawer_open
                                locked
                                on_trashed=trashed
                                hide_tags=true
                            />
                        </div>
                    }
                })
        }}
        // 设置面板含固定 id、挂载即取数，只在抽屉打开（含滑出动画）期间渲染。
        <BottomSheet id="note-edit-sheet" label="笔记设置" open=sheet_open>
            {move || {
                sheet_open
                    .get()
                    .then(|| {
                        view! {
                            <MetadataPanel
                                state
                                open=sheet_open
                                locked
                                on_trashed=trashed
                                hide_tags=true
                            />
                        }
                    })
            }}
        </BottomSheet>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_tone_marks_missing_current_and_stale_versions() {
        assert_eq!(snapshot_tone(Some(3), None), "muted");
        assert_eq!(snapshot_tone(Some(3), Some(3)), "clay");
        assert_eq!(snapshot_tone(Some(5), Some(3)), "warning");
        assert_eq!(behind(Some(5), Some(3)), Some(2));
        assert_eq!(behind(Some(3), Some(3)), None);
        assert_eq!(behind(None, Some(3)), None);
    }

    #[test]
    fn publish_label_follows_public_state() {
        assert_eq!(publish_label(true, true), "已发布");
        assert_eq!(publish_label(false, true), "发布更新");
        assert_eq!(publish_label(false, false), "发布");
    }
}

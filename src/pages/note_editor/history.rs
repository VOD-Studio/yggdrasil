use super::{save::restore_revision, state::EditorState};
use crate::api::notes::{get_owned_note, note_history};
use crate::components::enhance_assets::MarkdownStyles;
use crate::components::ui::{Button, ButtonSize, ButtonVariant, IconButton, IconName};
use crate::models::note::{Note, NoteRevision};
use crate::utils::error::failure_message;
use crate::utils::time::{hm, md, to_local};
use leptos::prelude::*;
use leptos::task::spawn_local;

/// 历史版本：每次保存成新版本后重新读取，可只读预览，也可恢复为新的工作稿。
///
/// 位于路由的 `<Suspense>` 内且会重新读取，因此不用 `Resource`：Effect + 世代号写镜像信号，
/// 刷新期间保留上一份列表。错误已转成中文提示文本。
#[component]
pub(crate) fn HistoryPanel(
    state: EditorState,
    #[prop(into)] locked: Signal<bool>,
) -> impl IntoView {
    // 只有换了笔记或版本号才重新读取；发布、收录不产生新版本。
    let key = Memo::new(move |_| state.saved.with(|n| n.as_ref().map(|n| (n.id, n.version))));
    let current = Memo::new(move |_| key.get().map(|(_, version)| version));
    type Revisions = Option<(i32, Vec<NoteRevision>)>;
    let revisions = RwSignal::new(None::<Result<Revisions, String>>);
    let generation = StoredValue::new(0_u64);
    let preview = RwSignal::new(None::<(i32, i32)>);
    Effect::new(move |_| {
        let key = key.get();
        let Some(token) = generation.try_update_value(|g| {
            *g += 1;
            *g
        }) else {
            return;
        };
        let Some((id, _)) = key else {
            revisions.set(Some(Ok(None)));
            return;
        };
        spawn_local(async move {
            let result = note_history(id)
                .await
                .map(|items| Some((id, items)))
                .map_err(|e| failure_message("历史版本加载失败", &e));
            if generation.try_get_value() == Some(token) {
                let _ = revisions.try_set(Some(result));
            }
        });
    });

    // 自动保存刷新列表时，保留已有的版本行和其中的预览触发按钮。
    let items = move || {
        revisions.with(|result| match result {
            Some(Ok(Some((id, items)))) => items.iter().cloned().map(|item| (*id, item)).collect(),
            _ => Vec::new(),
        })
    };

    view! {
        <section class="note-side-section" aria-labelledby="note-history-h">
            <div class="note-side-head">
                <h2 id="note-history-h">"历史版本"</h2>
                <span>"恢复会生成新草稿"</span>
            </div>
            {move || revisions.with(|result| match result {
                Some(Ok(None)) => Some(
                    view! { <p class="note-side-hint">"保存后开始记录版本。"</p> }.into_any(),
                ),
                Some(Err(message)) => Some(
                    view! { <p class="note-side-hint" role="alert">{message.clone()}</p> }.into_any(),
                ),
                None => Some(
                    view! { <p class="note-side-hint" role="status">"正在读取历史版本…"</p> }.into_any(),
                ),
                Some(Ok(Some(_))) => None,
            })}
            <ol class="note-history">
                <For each=items key=|(id, revision)| (*id, revision.version) let(row)>
                    {
                        let (id, revision) = row;
                        let version = revision.version;
                        let t = to_local(revision.created_at);
                        let when = format!("{} {}", md(&t, '-'), hm(&t));
                        let title = (!revision.title.is_empty())
                            .then(|| format!(" · {}", revision.title));
                        view! {
                            <li>
                                <span class="note-history-v">{format!("v{version}")}</span>
                                <span class="note-history-when">{when} {title}</span>
                                <div class="note-history-actions">
                                    <button
                                        type="button"
                                        aria-label=format!("预览 v{version}")
                                        aria-haspopup="dialog"
                                        on:click=move |_| preview.set(Some((id, version)))
                                    >
                                        "预览"
                                    </button>
                                    {move || {
                                        if current.get() == Some(version) {
                                            view! { <span class="note-history-current">"当前"</span> }
                                                .into_any()
                                        } else {
                                            view! {
                                                <button
                                                    type="button"
                                                    aria-label=format!("恢复 v{version}")
                                                    disabled=move || locked.get()
                                                    on:click=move |_| {
                                                        spawn_local(async move {
                                                            restore_revision(state, version).await;
                                                        });
                                                    }
                                                >
                                                    "恢复"
                                                </button>
                                            }
                                                .into_any()
                                        }
                                    }}
                                </div>
                            </li>
                        }
                    }
                </For>
            </ol>
            {move || preview.get().map(|(id, version)| view! {
                <RevisionPreview id version on_close=Callback::new(move |()| preview.set(None))/>
            })}
        </section>
    }
}

#[component]
fn RevisionPreview(id: i32, version: i32, on_close: Callback<()>) -> impl IntoView {
    let dialog = NodeRef::<leptos::html::Dialog>::new();
    let heading = format!("历史版本 v{version}");
    let result = RwSignal::new(None::<Result<Note, String>>);
    let load = move || {
        result.set(None);
        spawn_local(async move {
            let value = get_owned_note(id, Some(version))
                .await
                .map_err(|e| failure_message("版本预览加载失败", &e));
            let _ = result.try_set(Some(value));
        });
    };
    Effect::new(move |_| load());

    // 手机设置抽屉是顶层 popover。原生模态框可叠在抽屉上，并把焦点还给触发按钮。
    #[cfg(target_arch = "wasm32")]
    Effect::new(move |_| {
        if let Some(dialog) = dialog.get() {
            let _ = dialog.show_modal();
        }
    });
    let close = move |_| {
        #[cfg(target_arch = "wasm32")]
        if let Some(dialog) = dialog.get_untracked() {
            dialog.close();
        }
    };

    view! {
        <dialog
            node_ref=dialog
            class="dialog-panel animate-modal-panel-enter note-history-dialog"
            closedby="any"
            aria-labelledby="note-history-preview-h"
            on:close=move |_| on_close.run(())
            on:keydown=move |event| {
                if event.key() == "Escape" {
                    event.stop_propagation();
                }
            }
        >
            <header class="note-history-dialog-head">
                <h2 id="note-history-preview-h">{heading}</h2>
                <IconButton icon=IconName::X label="关闭预览" onclick=close/>
            </header>
            <div class="note-history-dialog-body" data-local-anchor-scroll="true">
                {move || match result.get() {
                    None => {
                        view! { <p class="note-history-message" role="status">"正在加载版本…"</p> }
                            .into_any()
                    }
                    Some(Err(message)) => view! {
                        <p class="note-history-message" role="alert">{message}</p>
                        <Button variant=ButtonVariant::Secondary size=ButtonSize::Sm onclick=move |_| load()>
                            "重新加载"
                        </Button>
                    }.into_any(),
                    Some(Ok(note)) => {
                        let title = note.display_title();
                        let styles = MarkdownStyles::for_html(&note.content_html).links();
                        let body = if note.content_html.trim().is_empty() {
                            view! { <p class="note-history-message">"这版没有正文。"</p> }.into_any()
                        } else {
                            view! { <div class="md-content" inner_html=note.content_html></div> }.into_any()
                        };
                        view! {
                            {styles}
                            <h3 class="note-history-dialog-title">{title}</h3>
                            {body}
                        }.into_any()
                    }
                }}
            </div>
        </dialog>
    }
}

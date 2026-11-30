//! 笔记：列表 `/notes`、笔记本目录 `/notes/book/:id` 与阅读页 `/notes/:slug?book=`。
//!
//! 列表与阅读页共用 880px 容器内的「200px 左栏 + 内容」布局：列表页左栏是筛选，
//! 阅读页左栏是所在笔记本的目录，进入阅读时布局不跳。
//!
//! 数据加载：三个路由在 `LazyRoute::data()` 里建 `Resource` 取 SSR 数据，`view()` 在
//! `Suspense` 内消费。会刷新的数据（筛选切换、加载更多、重试）一律走
//! `Effect` / 事件处理里的 `spawn_local` 写镜像信号，不再触碰 `Resource`，
//! 否则外层 `Suspense` 会把整页退回骨架屏。

use std::future::Future;

use chrono::{DateTime, Datelike, NaiveDate, Utc};
use leptos::ev::SubmitEvent;
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_meta::{Stylesheet, Title};
use leptos_router::hooks::{use_params_map, use_query_map};
use leptos_router::{lazy_route, LazyRoute};

use crate::api::auth::get_current_user;
use crate::api::error::ApiError;
use crate::api::notes::{
    get_note, get_note_context, list_notebook_entries, list_notebooks, list_notes, note_stats,
};
use crate::components::empty_state::{EmptyState, EmptyStateAction};
use crate::components::enhance_assets::{EnhanceScript, LightboxAssets, MarkdownStyles};
use crate::components::mascot::Mascot;
use crate::components::post::post_content::{
    hydration_skeleton, PostContent, HYDRATION_PLACEHOLDER,
};
use crate::components::skeletons::delayed_skeleton::DelayedSkeleton;
use crate::components::skeletons::notes_route_skeleton::{
    NoteReaderSkeleton, NotebookSkeleton, NotesPageSkeleton,
};
use crate::components::ui::{
    button_class, use_sheet_close, use_toast, BottomSheet, Button, ButtonSize, ButtonVariant,
    Composer, ComposerInput, Icon, IconButton, IconName, LoadError, StatusDot, ToastTone,
};
use crate::hooks::ssr_resource::{prefetch_route_data, route_data, unit, PageJson, RouteData};
use crate::models::note::*;
use crate::models::public_note::PublicNote;
use crate::models::user::UserRole;
use crate::pages::not_found::{NotFound, PageLoadFailed};
use crate::pages::note_editor::drafts::{clear_submitted, use_draft_protection};
use crate::pages::note_editor::inline::{
    inline_note_editor, load_owned_note, quick_publish, InlineEditorProps, InlineVariant,
};
use crate::pages::note_editor::parse_tags;
use crate::routes::Route;
use crate::static_assets::{self, ADMIN_CSS};
use crate::utils::error::{failure_message, is_not_found};
use crate::utils::time::{hm, md, sleep_ms, ymd};

/// 列表一页的条数，与服务端 `store::list` 一致。
const PAGE_SIZE: i64 = 20;
/// 筛选框输入停顿多久后查询。
const FILTER_DEBOUNCE_MS: u32 = 300;
/// 左栏常用标签数。
const SIDE_TAGS: usize = 8;

/// 笔记类型筛选：全部、随记、主题笔记。
const KINDS: [(Option<NoteKind>, &str); 3] = [
    (None, "全部"),
    (Some(NoteKind::Moment), "随记"),
    (Some(NoteKind::Topic), "主题笔记"),
];

fn note_time(note: &Note) -> DateTime<Utc> {
    note.updated_at
}

/// 阅读页地址；有笔记本上下文时带上 `?book=`。
fn note_route(slug: &str, book: Option<i32>) -> Route {
    Route::NoteDetail {
        slug: slug.to_string(),
        book: book.map(|id| id.to_string()).unwrap_or_default(),
    }
}

/// 按天分组的笔记流。列表已按时间降序；相邻同一天的笔记归为一组。
#[derive(Clone, Debug, PartialEq)]
struct DayGroup {
    date: NaiveDate,
    notes: Vec<Note>,
}

impl DayGroup {
    /// 按日期和组首笔记区分分组。分页追加同日笔记时保留首屏已水合的正文节点。
    fn key(&self) -> (NaiveDate, i32) {
        (self.date, self.notes[0].id)
    }
}

fn group_by_day(notes: &[Note]) -> Vec<DayGroup> {
    let mut groups: Vec<DayGroup> = Vec::new();
    for note in notes {
        let date = note_time(note).date_naive();
        match groups.last_mut() {
            Some(group) if group.date == date => group.notes.push(note.clone()),
            _ => groups.push(DayGroup {
                date,
                notes: vec![note.clone()],
            }),
        }
    }
    groups
}

/// 组标题旁的相对日期：今天、昨天、一周内的星期几；跨年时写年份。
fn relative_day(date: NaiveDate, today: NaiveDate) -> String {
    const WEEKDAYS: [&str; 7] = ["周一", "周二", "周三", "周四", "周五", "周六", "周日"];
    match (today - date).num_days() {
        0 => "今天".to_string(),
        1 => "昨天".to_string(),
        2..=6 => WEEKDAYS[date.weekday().num_days_from_monday() as usize].to_string(),
        _ if date.year() != today.year() => date.year().to_string(),
        _ => String::new(),
    }
}

/// 今天的日期只在浏览器挂载后取得：服务端渲染不写相对日期，避免水合不一致与缓存过期。
fn use_today() -> RwSignal<Option<NaiveDate>> {
    let today = RwSignal::new(None::<NaiveDate>);
    Effect::new(move |_| {
        let now = DateTime::<Utc>::from_timestamp_millis(crate::utils::time::now_millis());
        today.set(now.map(|t| t.date_naive()));
    });
    today
}

fn notebook_title(books: &[Notebook], note: &Note) -> Option<(i32, String)> {
    note.notebook_ids
        .iter()
        .find_map(|id| books.iter().find(|b| b.id == *id))
        .map(|b| (b.id, b.title.clone()))
}

/// 列表页首屏随 SSR 预取的筛选：第一页、无筛选条件。
fn first_filter() -> NoteFilter {
    NoteFilter {
        page: 1,
        ..Default::default()
    }
}

/// 当前访客是站长（管理员）时返回其用户 id，用来显示前台编辑入口。
///
/// SSR 读会话写进页面，水合直接复用，入口不会闪现。`/notes*` 因此按访客输出不同的 HTML：
/// 这些路由始终 `no-store`，也不在 SSR HTML 缓存白名单里（`middleware::cache_control_for_path`、
/// `ssr_cache`），放进任何共享缓存之前必须先去掉这些分支。
///
/// 悬停预取也带上它：预取缓存只在当前标签页、命中即取走、10 秒过期，结果属于同一个
/// 会话；不预取的话，已预取公开数据的导航还要多等这一个往返。
#[leptos::lazy]
async fn fetch_viewer() -> PageJson<Option<i32>> {
    PageJson::new(get_current_user().await.map(|response| {
        response
            .user
            .filter(|user| user.role == UserRole::Admin)
            .map(|user| user.id)
    }))
}

/// 站长打开笔记页时声明后台样式：编辑入口随 SSR 输出，样式须在首帧就位。
/// 后台样式的类名都限定在后台与编辑器容器内，不影响公开页面的其他部分。
#[component]
fn EditorStyles() -> impl IntoView {
    view! { <Stylesheet href=static_assets::url(ADMIN_CSS)/> }
}

// ======================= 列表页 =======================

/// 笔记列表路由，对应 `/notes`。
pub struct NotesRoute {
    books: RouteData<Vec<Notebook>>,
    stats: RouteData<NoteStats>,
    first: RouteData<NotePage>,
    viewer: RouteData<Option<i32>>,
}

// 取数函数随分包加载，见 `hooks::ssr_resource`。

/// 公开笔记本目录；列表页与笔记本页共用。
#[leptos::lazy]
async fn fetch_notebooks() -> PageJson<Vec<Notebook>> {
    PageJson::new(list_notebooks().await)
}

#[leptos::lazy]
async fn fetch_note_stats() -> PageJson<NoteStats> {
    PageJson::new(note_stats().await)
}

#[leptos::lazy]
async fn fetch_note_page(filter: NoteFilter) -> PageJson<NotePage> {
    PageJson::with_hydration(load_note_page(filter).await, |page| {
        let mut page = page.clone();
        for note in &mut page.notes {
            if !note.content_html.is_empty() {
                let skeleton = hydration_skeleton(&note.content_html);
                // 旧数据可能只含空白，保留正文分支所需的非空值。
                note.content_html = if skeleton.is_empty() {
                    " ".into()
                } else {
                    skeleton
                };
            }
        }
        page
    })
}

/// 筛选和分页共用的请求，首次水合不用加载接口客户端。
#[leptos::lazy]
async fn load_note_page(filter: NoteFilter) -> Result<NotePage, ApiError> {
    list_notes(filter).await
}

/// 列表页首屏数据；无参，便于 `unit` 包成可作预取键的取数函数。
fn first_note_page() -> impl Future<Output = PageJson<NotePage>> + Send + 'static {
    fetch_note_page(first_filter())
}

#[lazy_route]
impl LazyRoute for NotesRoute {
    fn data() -> Self {
        Self {
            books: route_data(|| (), unit(fetch_notebooks)),
            stats: route_data(|| (), unit(fetch_note_stats)),
            first: route_data(|| (), unit(first_note_page)),
            viewer: route_data(|| (), unit(fetch_viewer)),
        }
    }

    fn view(this: Self) -> AnyView {
        let NotesRoute {
            books,
            stats,
            first,
            viewer,
        } = this;
        view! {
            <Title text="笔记 · Yggdrasil"/>
            <div class="notes">
                <Suspense fallback=|| {
                    view! {
                        <DelayedSkeleton>
                            <NotesPageSkeleton/>
                        </DelayedSkeleton>
                    }
                }>
                    {move || Suspend::new(async move {
                        // 目录与概况只影响左栏，失败时按空处理；列表失败由列表自己提示重试。
                        let books = books.await.unwrap_or_default();
                        let stats = stats.await.ok();
                        let first = first.await;
                        // 会话校验失败按访客处理：只是不显示发布框与编辑入口。
                        let viewer = viewer.await.ok().flatten();
                        view! { <NotesBody books stats first viewer/> }
                    })}
                </Suspense>
            </div>
        }
        .into_any()
    }
}

impl NotesRoute {
    /// 悬停预取：与 `data()` 相同的取数函数与 source。
    pub fn prefetch_data() {
        prefetch_route_data((), unit(fetch_notebooks));
        prefetch_route_data((), unit(fetch_note_stats));
        prefetch_route_data((), unit(first_note_page));
        prefetch_route_data((), unit(fetch_viewer));
    }
}

/// 当前显示的笔记列表及其筛选；与请求中的筛选不同时表示新结果仍在加载。
#[derive(Clone)]
struct ShownNotes {
    filter: NoteFilter,
    result: Result<NotePage, ApiError>,
}

/// [`place_note`] 对列表做了什么；调用方据此调整总数。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Placement {
    /// 公开版就是这一版：原地替换。
    Replaced,
    /// 新公开的笔记：插到最前。
    Inserted,
    /// 不再公开或已移入回收站：移除。
    Removed,
    /// 读者看到的没变（公开版仍是旧版本），或不该出现在这份列表里。
    Unchanged,
}

/// 站长在笔记流里发布、修改、撤回笔记后，把结果直接放进已显示的列表，不重新请求。
///
/// 公开版就是这一版时原地替换，并沿用列表里原来的时间：位置不跳，正在看的地方不变，
/// 下次加载再按新的发布时间排到前面。不在列表里且 `insert` 时插到最前（列表按发布时间
/// 倒序）。撤回或移入回收站则移除；公开版仍是旧版本时读者看到的没变，不动。
fn place_note(notes: &mut Vec<Note>, note: &Note, insert: bool) -> Placement {
    let index = notes.iter().position(|item| item.id == note.id);
    let public = note.deleted_at.is_none() && note.published_version.is_some();
    let current = public && note.published_version == Some(note.version);
    match index {
        Some(index) if !public => {
            notes.remove(index);
            Placement::Removed
        }
        Some(index) if current => {
            let mut next = note.clone();
            next.updated_at = notes[index].updated_at;
            notes[index] = next;
            Placement::Replaced
        }
        None if current && insert => {
            notes.insert(0, note.clone());
            Placement::Inserted
        }
        _ => Placement::Unchanged,
    }
}

/// 新公开的笔记能否直接插进按 `filter` 显示的列表：类型与标签筛选可以本地判断；
/// 搜索词与笔记本筛选由服务端匹配，这时不插入，下次加载自然出现。
fn fits_filter(filter: &NoteFilter, note: &Note) -> bool {
    filter.query.trim().is_empty()
        && filter.notebook_id.is_none()
        && filter.kind.is_none_or(|kind| kind == note.kind)
        && (filter.tag.is_empty() || note.tags.contains(&filter.tag))
}

/// [`use_note_page`] 的返回值。
#[derive(Clone, Copy)]
struct NotePageHandle {
    /// 当前显示的列表。
    shown: RwSignal<ShownNotes>,
    on_retry: Callback<()>,
    /// 「重试中」标志。
    retrying: RwSignal<bool>,
    /// 把站长刚改过的笔记放进列表（`(笔记, 可否插入)`，见 [`place_note`]），
    /// 同时更新缓存的默认筛选页。
    place: Callback<(Note, bool)>,
}

/// 首屏随 SSR 预取挂载；之后的筛选切换在后台请求，结果返回前继续显示当前列表。
/// 不能重新触发 `Resource`：外层 `Suspense` 会再次挂起回骨架屏，页面高度坍缩并带动
/// 滚动位置跳动。回到默认筛选时复用完整预取结果，只有水合骨架时重新取数。
fn use_note_page(
    filter: RwSignal<NoteFilter>,
    first: Result<NotePage, ApiError>,
) -> NotePageHandle {
    let first_filter = first_filter();
    let first_complete = first.as_ref().is_ok_and(|page| {
        !page
            .notes
            .iter()
            .any(|note| note.content_html.contains(HYDRATION_PLACEHOLDER))
    });
    let shown = RwSignal::new(ShownNotes {
        filter: first_filter.clone(),
        result: first.clone(),
    });
    let default_page = StoredValue::new(first.ok().filter(|_| first_complete));
    let retry = RwSignal::new(0_u32);
    let retrying = RwSignal::new(false);
    // 世代号：任何一次筛选变化或重试都会作废更早发出的请求。
    let generation = StoredValue::new(0_u64);

    Effect::new(move |previous: Option<u32>| {
        let wanted = filter.get();
        let nonce = retry.get();
        let retried = previous.is_some_and(|p| p != nonce);
        let id = generation.try_update_value(|g| {
            *g += 1;
            *g
        });
        let Some(id) = id else { return nonce };

        if !retried {
            if shown.with_untracked(|s| s.filter == wanted) {
                return nonce;
            }
            // 回到挂载时的筛选：预取结果可用就直接复用。
            if wanted == first_filter {
                if let Some(page) = default_page.get_value() {
                    shown.set(ShownNotes {
                        filter: wanted,
                        result: Ok(page),
                    });
                    return nonce;
                }
            }
        }
        if retried {
            retrying.set(true);
        }
        let is_default = wanted == first_filter;
        spawn_local(async move {
            let result = load_note_page(wanted.clone()).await;
            // 之后又有新的筛选或重试：这份结果作废。
            if generation.try_get_value() != Some(id) {
                return;
            }
            if is_default {
                default_page.set_value(result.as_ref().ok().cloned());
            }
            let _ = shown.try_set(ShownNotes {
                filter: wanted,
                result,
            });
            let _ = retrying.try_set(false);
        });
        nonce
    });

    let on_retry = Callback::new(move |()| retry.update(|n| *n += 1));
    let place = Callback::new(move |(note, insertable): (Note, bool)| {
        // 首屏列表的正文在水合数据里只是占位（`fetch_note_page`）：插入或移除会改变当天
        // 分组的键，整组条目按占位重建后正文变空。这时改为重新取当前筛选（服务端已更新），
        // 结果返回前继续显示原列表。原地替换只重建被替换的那一条，可以直接放。
        let reshapes_skeleton = shown.with_untracked(|shown| {
            let insert = insertable && fits_filter(&shown.filter, &note);
            shown.result.as_ref().is_ok_and(|page| {
                page.notes
                    .iter()
                    .any(|item| item.content_html.contains(HYDRATION_PLACEHOLDER))
                    && matches!(
                        place_note(&mut page.notes.clone(), &note, insert),
                        Placement::Inserted | Placement::Removed
                    )
            })
        });
        if reshapes_skeleton {
            on_retry.run(());
            return;
        }
        let adjust =
            |page: &mut NotePage, insert: bool| match place_note(&mut page.notes, &note, insert) {
                Placement::Inserted => page.total += 1,
                Placement::Removed => page.total = (page.total - 1).max(0),
                Placement::Replaced | Placement::Unchanged => {}
            };
        shown.update(|shown| {
            let insert = insertable && fits_filter(&shown.filter, &note);
            if let Ok(page) = &mut shown.result {
                adjust(page, insert);
            }
        });
        default_page.update_value(|page| {
            if let Some(page) = page {
                adjust(page, insertable);
            }
        });
    });
    NotePageHandle {
        shown,
        on_retry,
        retrying,
        place,
    }
}

/// 「更早的记录」追加的页：属于哪个筛选、已加载到第几页。筛选变化后自然作废。
#[derive(Clone, Default, PartialEq)]
struct OlderPages {
    filter: NoteFilter,
    last_page: i32,
    notes: Vec<Note>,
}

#[component]
fn NotesBody(
    books: Vec<Notebook>,
    stats: Option<NoteStats>,
    first: Result<NotePage, ApiError>,
    viewer: Option<i32>,
) -> impl IntoView {
    let entry_id = crate::bridges::navigation::entry_id();
    // 首帧与服务端一致用默认筛选；历史记录里保存的筛选在挂载后恢复。
    let filter = RwSignal::new(first_filter());
    // 恢复完成前不写回，避免用默认值覆盖要恢复的记录。
    let restored = RwSignal::new(false);
    Effect::new(move |_| {
        if let Some(mut saved) = crate::bridges::navigation::read_state::<NoteFilter>("notes") {
            saved.page = 1;
            if filter.with_untracked(|f| *f != saved) {
                filter.set(saved);
            }
        }
        restored.set(true);
    });
    Effect::new(move |_| {
        if restored.get() {
            crate::bridges::navigation::write_state(&entry_id, "notes", &filter.get());
        }
    });
    let NotePageHandle {
        shown,
        on_retry,
        retrying,
        place,
    } = use_note_page(filter, first);

    let total_text = stats
        .as_ref()
        .map(|stats| format!("{} 条 · {} 个笔记本", stats.total(), books.len()));

    view! {
        {viewer.is_some().then(|| view! { <EditorStyles/> })}
        <header class="notes-header page-enter">
            <div>
                <h1 class="notes-title page-title">"笔记"</h1>
                <p class="notes-intro">"随手记下的发现，和反复琢磨后成形的主题。"</p>
            </div>
            {total_text.map(|text| view! { <p class="notes-count tabular-nums">{text}</p> })}
        </header>
        <div class="notes-layout">
            <NotesSide filter books=books.clone() stats/>
            <NoteStream filter shown books on_retry retrying owner=viewer place/>
        </div>
    }
}

/// 左栏：筛选框、类型、笔记本与常用标签。窄屏只留筛选框与横排类型。
#[component]
fn NotesSide(
    filter: RwSignal<NoteFilter>,
    books: Vec<Notebook>,
    stats: Option<NoteStats>,
) -> impl IntoView {
    let query = RwSignal::new(filter.get_untracked().query);
    let composing = RwSignal::new(false);
    let request = RwSignal::new(0_u64);
    // 筛选被外部改写（恢复历史状态、清除筛选）时，输入框跟着变。
    Effect::new(move |_| {
        let current = filter.with(|f| f.query.clone());
        if query.with_untracked(|q| q.trim() != current) {
            query.set(current);
        }
    });
    let apply_query = move || {
        request.update(|r| *r += 1);
        let id = request.get_untracked();
        if composing.get_untracked() {
            return;
        }
        spawn_local(async move {
            sleep_ms(FILTER_DEBOUNCE_MS).await;
            if request.try_get_untracked() != Some(id) {
                return;
            }
            let q = query.get_untracked().trim().to_string();
            if filter.with_untracked(|f| f.query != q) {
                filter.update(|f| f.query = q);
            }
        });
    };

    let count = |kind: Option<NoteKind>| {
        stats.as_ref().map(|s| match kind {
            None => s.total(),
            Some(NoteKind::Moment) => s.moments,
            Some(NoteKind::Topic) => s.topics,
        })
    };
    let kinds = KINDS
        .into_iter()
        .map(|(kind, label)| {
            let count = count(kind);
            view! {
                <button
                    type="button"
                    class="notes-side-item"
                    aria-pressed=move || filter.with(|f| f.kind == kind).to_string()
                    on:click=move |_| {
                        if filter.with_untracked(|f| f.kind != kind) {
                            filter.update(|f| f.kind = kind);
                        }
                    }
                >
                    <span>{label}</span>
                    {count
                        .map(|n| {
                            view! { <span class="notes-side-count tabular-nums">{n}</span> }
                        })}
                </button>
            }
        })
        .collect_view();
    let tags = stats
        .as_ref()
        .map(|s| s.tags.iter().take(SIDE_TAGS).cloned().collect::<Vec<_>>())
        .unwrap_or_default();

    let books_group = (!books.is_empty()).then(|| {
        view! {
            <nav class="notes-side-group notes-side-extra" aria-label="笔记本">
                <p class="notes-side-label">"笔记本"</p>
                {books
                    .into_iter()
                    .map(|book| {
                        view! {
                            <a
                                class="notes-side-item"
                                href=Route::NotebookDetail { id: book.id }.to_string()
                            >
                                <Icon name=IconName::BookOpen size=15 class="notes-side-icon"/>
                                <span class="notes-side-text">{book.title}</span>
                                <span class="notes-side-count tabular-nums">{book.note_count}</span>
                            </a>
                        }
                    })
                    .collect_view()}
            </nav>
        }
    });
    let tags_group = (!tags.is_empty()).then(|| {
        view! {
            <div class="notes-side-group notes-side-extra">
                <p class="notes-side-label" id="notes-tags-label">
                    "标签"
                </p>
                <div class="notes-side-tags" role="group" aria-labelledby="notes-tags-label">
                    {tags
                        .into_iter()
                        .map(|(tag, n)| {
                            let pressed_tag = tag.clone();
                            let click_tag = tag.clone();
                            view! {
                                <button
                                    type="button"
                                    class="chip"
                                    aria-pressed=move || {
                                        filter.with(|f| f.tag == pressed_tag).to_string()
                                    }
                                    title=format!("{n} 条")
                                    on:click=move |_| {
                                        let next = if filter.with_untracked(|f| f.tag == click_tag) {
                                            String::new()
                                        } else {
                                            click_tag.clone()
                                        };
                                        filter.update(|f| f.tag = next);
                                    }
                                >
                                    {tag}
                                </button>
                            }
                        })
                        .collect_view()}
                </div>
            </div>
        }
    });

    view! {
        <aside class="notes-side page-enter" style="--enter-index: 1" aria-label="笔记筛选">
            <form
                class="notes-filter"
                role="search"
                on:submit=move |event| {
                    event.prevent_default();
                    request.update(|r| *r += 1);
                    let q = query.get_untracked().trim().to_string();
                    filter.update(|f| f.query = q);
                }
            >
                <Icon name=IconName::Search size=14/>
                <label class="sr-only" for="notes-filter-input">
                    "筛选笔记"
                </label>
                <input
                    id="notes-filter-input"
                    type="search"
                    placeholder="筛选笔记"
                    autocomplete="off"
                    maxlength="200"
                    value=query.get_untracked()
                    prop:value=move || query.get()
                    on:input=move |event| {
                        query.set(event_target_value(&event));
                        apply_query();
                    }
                    on:compositionstart=move |_| composing.set(true)
                    on:compositionend=move |_| {
                        composing.set(false);
                        apply_query();
                    }
                />
            </form>
            <nav class="notes-side-group" aria-label="笔记类型">
                <p class="notes-side-label">"类型"</p>
                <div class="notes-kinds">{kinds}</div>
            </nav>
            {books_group}
            {tags_group}
        </aside>
    }
}

/// 站长在笔记流里编辑：同一时间只开一个编辑器（发布框展开的新笔记记为 0），
/// 编辑结果直接放进已显示的列表（[`place_note`]）。只有站长的页面提供这个上下文。
#[derive(Clone, Copy)]
struct StreamEditing {
    owner: i32,
    active: RwSignal<Option<i32>>,
    /// 刚发布或刚更新的笔记，播一次出现动画。
    fresh: RwSignal<Option<i32>>,
    place: Callback<Note>,
}

impl StreamEditing {
    /// 占用编辑器；已有别的编辑器打开时提示并返回 false。
    fn claim(self, id: i32, toast: crate::components::ui::Toaster) -> bool {
        if self
            .active
            .get_untracked()
            .is_some_and(|active| active != id)
        {
            toast.show(ToastTone::Info, "先完成正在编辑的笔记");
            return false;
        }
        self.active.set(Some(id));
        true
    }

    fn release(self, id: i32) {
        if self.active.try_get_untracked() == Some(Some(id)) {
            let _ = self.active.try_set(None);
        }
    }
}

/// 打开编辑器前并行预热：正文编辑器脚本与就地编辑分包。
fn warm_editor() {
    crate::bridges::library::preload_browser_library(
        crate::bridges::library::BrowserLibrary::Tiptap,
    );
    #[cfg(feature = "hydrate")]
    spawn_local(crate::pages::note_editor::inline::preload_inline_editor());
}

/// 按天分组的笔记流，底部「更早的记录」按页追加。站长（`owner`）在顶部有发布框，
/// 随记可原地编辑。
#[component]
fn NoteStream(
    filter: RwSignal<NoteFilter>,
    shown: RwSignal<ShownNotes>,
    books: Vec<Notebook>,
    on_retry: Callback<()>,
    retrying: RwSignal<bool>,
    owner: Option<i32>,
    place: Callback<(Note, bool)>,
) -> impl IntoView {
    let today = use_today();
    let older = RwSignal::new(OlderPages::default());
    let editing = owner.map(|owner| {
        let fresh = RwSignal::new(None::<i32>);
        let ctx = StreamEditing {
            owner,
            active: RwSignal::new(None),
            fresh,
            place: Callback::new(move |note: Note| {
                // 追加页里已有这条时只在那里替换，不再插到第一页。
                let mut in_older = false;
                older.update(|older| {
                    in_older = older.notes.iter().any(|item| item.id == note.id);
                    place_note(&mut older.notes, &note, false);
                });
                let id = note.id;
                let visible =
                    note.published_version == Some(note.version) && note.deleted_at.is_none();
                place.run((note, !in_older));
                if visible {
                    fresh.set(Some(id));
                    // 可能要等列表重新取回才出现，留足时间再清掉标记。
                    set_timeout(
                        move || {
                            if fresh.try_get_untracked() == Some(Some(id)) {
                                let _ = fresh.try_set(None);
                            }
                        },
                        std::time::Duration::from_millis(2500),
                    );
                }
            }),
        };
        provide_context(ctx);
        ctx
    });
    let compose = editing.map(|ctx| view! { <NoteCompose ctx/> });
    let loading_more = RwSignal::new(false);
    let more_failed = RwSignal::new(false);
    let loading = move || shown.with(|s| s.filter != filter.get());
    let books = std::sync::Arc::new(books);
    // 资源首次需要时加载，保留到离开笔记流。分页和筛选使用同一组资源。
    let assets = Memo::new(move |previous: Option<&(bool, MarkdownStyles)>| {
        let (mut has_body, mut styles) = previous.copied().unwrap_or_default();
        shown.with(|shown| {
            if let Ok(page) = &shown.result {
                older.with(|extra| {
                    let more = if extra.filter == shown.filter {
                        extra.notes.as_slice()
                    } else {
                        &[]
                    };
                    for note in page.notes.iter().chain(more) {
                        if !note.content_html.is_empty() {
                            has_body = true;
                            styles.include(MarkdownStyles::for_html(&note.content_html));
                        }
                    }
                });
            }
        });
        (has_body, styles)
    });

    let body = move || {
        let ShownNotes {
            filter: shown_filter,
            result,
        } = shown.get();
        match result {
            Ok(page) => {
                let filtered = !shown_filter.query.is_empty()
                    || shown_filter.kind.is_some()
                    || !shown_filter.tag.is_empty();
                let total = page.total;
                // 追加的页只在属于当前显示的筛选时才算数。
                let all = Memo::new({
                    let shown_filter = shown_filter.clone();
                    move |_| {
                        let mut all = page.notes.clone();
                        older.with(|extra| {
                            if extra.filter == shown_filter {
                                all.extend(extra.notes.iter().cloned());
                            }
                        });
                        all
                    }
                });
                let empty = Memo::new(move |_| all.with(|all| all.is_empty()));
                let groups = Memo::new(move |_| all.with(|all| group_by_day(all)));
                #[cfg(target_arch = "wasm32")]
                Effect::new(move |_| {
                    if all.with(|notes| notes.iter().any(|note| !note.content_html.is_empty())) {
                        request_animation_frame(move || {
                            // 列表更新后再扫描已提交的 DOM；切走路由或筛选已作废则跳过。
                            if all.try_with_untracked(|_| ()).is_some() {
                                use crate::bridges::globals;
                                let selector = ".notes-stream .post-content";
                                globals::init_post_content(selector);
                                globals::init_lightbox(&[selector]);
                                globals::scroll_to_hash();
                            }
                        });
                    }
                });
                let loaded_pages = {
                    let shown_filter = shown_filter.clone();
                    move || {
                        older.with(|extra| {
                            if extra.filter == shown_filter {
                                extra.last_page
                            } else {
                                1
                            }
                        })
                    }
                };
                let has_more = {
                    let loaded_pages = loaded_pages.clone();
                    move || i64::from(loaded_pages()) * PAGE_SIZE < total
                };
                let books = books.clone();
                let active_tag = {
                    let tag = shown_filter.tag.clone();
                    Signal::derive(move || tag.clone())
                };
                let on_more = {
                    let base = shown_filter.clone();
                    move |_| {
                        let base = base.clone();
                        let page = loaded_pages() + 1;
                        loading_more.set(true);
                        more_failed.set(false);
                        spawn_local(async move {
                            let result = load_note_page(NoteFilter {
                                page,
                                ..base.clone()
                            })
                            .await;
                            let _ = loading_more.try_set(false);
                            match result {
                                Ok(next) => {
                                    let _ = older.try_update(|o| {
                                        if o.filter != base {
                                            *o = OlderPages {
                                                filter: base.clone(),
                                                last_page: 1,
                                                notes: Vec::new(),
                                            };
                                        }
                                        o.last_page = page;
                                        o.notes.extend(next.notes);
                                    });
                                }
                                Err(_) => {
                                    let _ = more_failed.try_set(true);
                                }
                            }
                        });
                    }
                };

                (move || {
                    if empty.get() {
                        if filtered {
                            view! {
                                <EmptyState
                                    icon=IconName::SearchX
                                    title="没有找到相关笔记"
                                    description="换个关键词或类型，或者清除筛选看看全部。"
                                    action=EmptyStateAction::new(
                                        "清除筛选",
                                        move |_| filter.set(first_filter()),
                                    )
                                />
                            }
                            .into_any()
                        } else {
                            view! {
                                <EmptyState
                                    mascot=Mascot::Doze
                                    title="还没有公开的笔记"
                                    description="随手记下的发现会按天出现在这里。"
                                />
                            }
                            .into_any()
                        }
                    } else {
                        let books = books.clone();
                        let on_more = on_more.clone();
                        let has_more = has_more.clone();
                        view! {
                            <For
                                each=move || groups.with(|groups| groups.iter().map(DayGroup::key).enumerate().collect::<Vec<_>>())
                                key=|(_, key)| *key
                                children=move |(index, key)| {
                                    let notes = Signal::derive(move || {
                                        groups.with(|groups| groups.get(index).filter(|group| group.key() == key)
                                            .map(|group| group.notes.clone()).unwrap_or_default())
                                    });
                                    view! {
                                        <DaySection
                                            date=key.0
                                            notes
                                            books=books.clone()
                                            today
                                            active_tag
                                            filter
                                        />
                                    }
                                }
                            />
                            <Show when=has_more.clone()>
                                <div class="notes-more">
                                    <Button
                                        variant=ButtonVariant::Secondary
                                        loading=loading_more
                                        onclick=on_more.clone()
                                    >
                                        "更早的记录"
                                    </Button>
                                    <Show when=move || more_failed.get()>
                                        <p class="notes-more-error" role="alert">
                                            "没能加载更早的记录，再试一次。"
                                        </p>
                                    </Show>
                                </div>
                            </Show>
                        }
                        .into_any()
                    }
                })
                .into_any()
            }
            Err(_) => view! {
                <LoadError
                    title="笔记暂时没能加载"
                    retrying=Signal::derive(move || loading() || retrying.get())
                    on_retry=move |_| on_retry.run(())
                />
            }
            .into_any(),
        }
    };

    view! {
        <Show when=move || assets.get().0>
            <EnhanceScript/>
            <LightboxAssets/>
        </Show>
        {move || assets.get().1.links()}
        <section
            class="notes-stream page-enter"
            style="--enter-index: 2"
            aria-label="笔记列表"
            aria-busy=move || loading().to_string()
        >
            {compose}
            {body}
        </section>
    }
}

/// 一天的笔记：日期标题（浏览器端再补相对日期）加该天的随记与主题卡片。
#[component]
fn DaySection(
    date: NaiveDate,
    notes: Signal<Vec<Note>>,
    books: std::sync::Arc<Vec<Notebook>>,
    today: RwSignal<Option<NaiveDate>>,
    #[prop(into)] active_tag: Signal<String>,
    filter: RwSignal<NoteFilter>,
) -> impl IntoView {
    view! {
        <section class="notes-day" aria-label=date.to_string()>
            <div class="notes-day-head">
                <time class="notes-day-date tabular-nums" datetime=date.to_string()>
                    {md(&date, '.')}
                </time>
                {move || {
                    today
                        .get()
                        .map(|today| {
                            view! { <span class="notes-day-rel">{relative_day(date, today)}</span> }
                        })
                }}
            </div>
            <For
                each=move || notes.get()
                key=|note| (note.id, note.version)
                children=move |note| {
                    if note.kind == NoteKind::Topic {
                        let book = notebook_title(&books, &note);
                        view! { <TopicCard note book/> }.into_any()
                    } else {
                        view! {
                            <MomentEntry
                                note
                                active_tag
                                on_tag=move |tag: String| filter.update(|f| f.tag = tag)
                            />
                        }.into_any()
                    }
                }
            />
        </section>
    }
}

/// 随记：无卡片，「时间 + 正文」两列；正文直接渲染，悬停时出现「链接」。
/// 站长还有「编辑」：时间列不动，正文原地变成编辑器（阅读内容收起而不卸载，正文增强不用
/// 重新初始化）；发布后用返回的笔记替换这一条。
#[component]
fn MomentEntry(
    note: Note,
    #[prop(into)] active_tag: Signal<String>,
    #[prop(into)] on_tag: Callback<String>,
) -> impl IntoView {
    let editing = use_context::<StreamEditing>();
    let id = note.id;
    let time = hm(&note_time(&note));
    let book = note.notebook_ids.first().copied();
    let href = note_route(&note.slug, book).to_string();
    let body = if note.content_html.is_empty() {
        view! {
            <p class="note-moment-summary">{note.summary.clone()}</p>
            <a class="note-moment-more" href=href.clone()>
                "继续阅读"
            </a>
        }
        .into_any()
    } else {
        view! {
            <div class="note-moment-body">
                <PostContent content_html=note.content_html.clone() managed=true/>
            </div>
        }
        .into_any()
    };
    let tags = note
        .tags
        .iter()
        .map(|tag| {
            let pressed = tag.clone();
            let picked = tag.clone();
            view! {
                <button
                    type="button"
                    class="note-moment-tag"
                    aria-pressed=move || (active_tag.get() == pressed).to_string()
                    on:click=move |_| on_tag.run(picked.clone())
                >
                    {format!("#{tag}")}
                </button>
            }
        })
        .collect_view();

    let opening = RwSignal::new(false);
    let session = RwSignal::new(None::<Note>);
    let mounted = RwSignal::new(false);
    if let Some(ctx) = editing {
        on_cleanup(move || ctx.release(id));
    }
    let edit_button = editing.map(|ctx| {
        let toast = use_toast();
        let start = move |_| {
            if opening.get_untracked() || session.with_untracked(Option::is_some) {
                return;
            }
            if !ctx.claim(id, toast) {
                return;
            }
            opening.set(true);
            warm_editor();
            spawn_local(async move {
                let result = load_owned_note(id).await;
                #[cfg(feature = "hydrate")]
                crate::pages::note_editor::inline::preload_inline_editor().await;
                if opening.try_set(false).is_some() {
                    return;
                }
                match result {
                    Ok(note) => session.set(Some(note)),
                    Err(error) => {
                        ctx.release(id);
                        toast.error(failure_message("没能打开编辑器", &error));
                    }
                }
            });
        };
        view! {
            <button
                type="button"
                class="note-moment-link note-moment-edit"
                aria-busy=move || opening.get().then_some("true")
                on:click=start
            >
                <Icon name=IconName::Pencil size=14/>
                "编辑"
            </button>
        }
    });
    let editor = move || {
        let ctx = editing?;
        let note = session.get()?;
        let props = InlineEditorProps {
            variant: InlineVariant::Moment,
            owner: ctx.owner,
            note: Some(note),
            seed: None,
            on_mount: Callback::new(move |()| {
                let _ = mounted.try_set(true);
            }),
            on_close: Callback::new(move |latest: Option<Note>| {
                let _ = mounted.try_set(false);
                let _ = session.try_set(None);
                ctx.release(id);
                if let Some(note) = latest {
                    ctx.place.run(note);
                }
            }),
        };
        Some(view! {
            <Suspense fallback=|| ()>
                {Suspend::new(async move { inline_note_editor(props).await })}
            </Suspense>
        })
    };
    let fresh = editing.map(|ctx| ctx.fresh);

    view! {
        <article
            class="note-moment"
            data-editing=move || mounted.get().then_some("true")
            data-fresh=move || fresh.is_some_and(|fresh| fresh.get() == Some(id)).then_some("true")
        >
            <time class="note-moment-time tabular-nums" datetime=note_time(&note).to_rfc3339()>
                {time}
            </time>
            <div class="note-moment-main">
                <div class="note-moment-view" hidden=move || mounted.get()>
                    {(!note.title.trim().is_empty())
                        .then(|| view! { <h2 class="note-moment-title">{note.title.clone()}</h2> })}
                    {body} <div class="note-moment-foot">
                        {tags} {edit_button}
                        <a class="note-moment-link" href=href aria-label="打开这条随记">
                            <Icon name=IconName::Link size=14/>
                            "链接"
                        </a>
                    </div>
                </div>
                {editor}
            </div>
        </article>
    }
}

/// 笔记流顶部的发布框（只有站长）：写一句随记、加标签，直接发布，发布后插到列表最前。
/// 「展开完整编辑器」把内容带进同一张卡片里的完整编辑器，可以改成主题笔记、加标题和
/// 图片。存下了但发布失败的笔记留在 \`pending\`，重试只补发布，不会重复建草稿。
#[component]
fn NoteCompose(ctx: StreamEditing) -> impl IntoView {
    let toast = use_toast();
    let text = RwSignal::new(String::new());
    let tags = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let pending = RwSignal::new(None::<Note>);
    let (recovery, cache_failed) =
        use_draft_protection(ctx.owner, "front-quick".into(), text, move || {
            !text.get().is_empty() || busy.get()
        });
    let recovering = Memo::new(move |_| recovery.with(Option::is_some));
    let empty = Memo::new(move |_| text.with(|t| t.trim().is_empty()));
    let filled = Memo::new(move |_| {
        !empty.get() || tags.with(|t| !t.trim().is_empty()) || pending.with(Option::is_some)
    });
    let opening = RwSignal::new(false);
    let session = RwSignal::new(None::<(Option<Note>, NoteDraft)>);
    let mounted = RwSignal::new(false);
    on_cleanup(move || ctx.release(0));

    let publish = move || {
        if busy.get_untracked() || recovering.get_untracked() || empty.get_untracked() {
            return;
        }
        busy.set(true);
        let content_md = text.get_untracked();
        let draft = NoteDraft {
            kind: NoteKind::Moment,
            content_md: content_md.clone(),
            tags: parse_tags(&tags.get_untracked()),
            ..Default::default()
        };
        let saved = pending.get_untracked();
        spawn_local(async move {
            let result = quick_publish(saved, draft).await;
            if busy.try_set(false).is_some() {
                return;
            }
            match result {
                Ok(note) => {
                    pending.set(None);
                    tags.set(String::new());
                    // 发布期间继续输入的内容保留在发布框里。
                    text.update(|current| {
                        clear_submitted(current, &content_md);
                    });
                    ctx.place.run(note);
                    toast.success("已发布");
                }
                Err(failure) => {
                    let message = if failure.saved.is_some() {
                        "已存为私密草稿，发布失败"
                    } else {
                        "发布失败"
                    };
                    pending.set(failure.saved.map(|note| *note));
                    toast.error(failure_message(message, &failure.error));
                }
            }
        });
    };
    let expand = move || {
        if opening.get_untracked() || !ctx.claim(0, toast) {
            return;
        }
        opening.set(true);
        warm_editor();
        let seed = NoteDraft {
            kind: NoteKind::Moment,
            content_md: text.get_untracked(),
            tags: parse_tags(&tags.get_untracked()),
            ..Default::default()
        };
        let saved = pending.get_untracked();
        spawn_local(async move {
            #[cfg(feature = "hydrate")]
            crate::pages::note_editor::inline::preload_inline_editor().await;
            if opening.try_set(false).is_some() {
                return;
            }
            session.set(Some((saved, seed)));
        });
    };
    let editor = move || {
        let (note, seed) = session.get()?;
        let props = InlineEditorProps {
            variant: InlineVariant::Compose,
            owner: ctx.owner,
            note,
            seed: Some(seed),
            on_mount: Callback::new(move |()| {
                let _ = mounted.try_set(true);
                // 内容已交给编辑器：清空发布框，它的本地副本随之移除。
                text.set(String::new());
                tags.set(String::new());
                pending.set(None);
            }),
            on_close: Callback::new(move |latest: Option<Note>| {
                let _ = mounted.try_set(false);
                let _ = session.try_set(None);
                ctx.release(0);
                let Some(note) = latest.filter(|note| note.deleted_at.is_none()) else {
                    return;
                };
                if note.published_version != Some(note.version) {
                    toast.show(
                        ToastTone::Info,
                        "已存为私密草稿，访客看不到；可以在后台「笔记」里继续编辑。",
                    );
                } else if note.kind == NoteKind::Topic {
                    crate::navigation::push(&note_route(&note.slug, None).to_string());
                } else {
                    ctx.place.run(note);
                }
            }),
        };
        Some(view! {
            <Suspense fallback=|| ()>
                {Suspend::new(async move { inline_note_editor(props).await })}
            </Suspense>
        })
    };
    let locked = Signal::derive(move || busy.get() || recovering.get());

    view! {
        <div class="notes-compose-slot" hidden=move || mounted.get()>
            {move || {
                recovery
                    .get()
                    .map(|local| {
                        view! {
                            <div class="notes-compose-banner" role="alert">
                                <Icon name=IconName::RotateCcwClock size=16/>
                                <p>"这个标签页有一条还没发布的随记。"</p>
                                <button
                                    class=button_class(ButtonVariant::Secondary, ButtonSize::Sm)
                                    type="button"
                                    on:click=move |_| {
                                        text.set(local.clone());
                                        recovery.set(None);
                                    }
                                >
                                    "恢复"
                                </button>
                                <button
                                    class=button_class(ButtonVariant::Ghost, ButtonSize::Sm)
                                    type="button"
                                    on:click=move |_| recovery.set(None)
                                >
                                    "放弃"
                                </button>
                            </div>
                        }
                    })
            }}
            <form
                class="notes-compose"
                data-filled=move || filled.get().then_some("true")
                on:submit=move |ev: SubmitEvent| {
                    ev.prevent_default();
                    publish();
                }
            >
                <Composer stacked=true class="notes-compose-box">
                    <ComposerInput
                        multiline=true
                        aria_label="写一条随记"
                        placeholder="此刻有什么发现？"
                        disabled=locked
                        value=text
                        oninput=Callback::new(move |value: String| text.set(value))
                        on_submit=Callback::new(move |()| publish())
                    />
                    <div class="notes-compose-foot">
                        <label class="notes-compose-tags">
                            <Icon name=IconName::Tag size=13/>
                            <span class="sr-only">"随记标签"</span>
                            <input
                                placeholder="标签，用逗号分隔"
                                autocomplete="off"
                                disabled=move || locked.get()
                                prop:value=move || tags.get()
                                on:input=move |ev| tags.set(event_target_value(&ev))
                            />
                        </label>
                        <span class="notes-compose-hint">
                            {move || {
                                if pending.with(Option::is_some) {
                                    "已存为私密草稿，还没发布"
                                } else {
                                    "发布后所有人可见"
                                }
                            }}
                        </span>
                        <IconButton
                            icon=IconName::NotebookPen
                            label="展开完整编辑器"
                            size=ButtonSize::Sm
                            disabled=Signal::derive(move || locked.get() || opening.get())
                            onclick=Callback::new(move |_| expand())
                        />
                        <button
                            class=button_class(ButtonVariant::Primary, ButtonSize::Sm)
                            type="submit"
                            disabled=move || locked.get() || empty.get()
                        >
                            {move || {
                                if busy.get() {
                                    "发布中…"
                                } else if pending.with(Option::is_some) {
                                    "重试发布"
                                } else {
                                    "发布"
                                }
                            }}
                        </button>
                    </div>
                </Composer>
            </form>
            {move || {
                cache_failed
                    .get()
                    .then(|| {
                        view! {
                            <p class="notes-compose-note" role="alert">
                                "浏览器无法保存本地恢复副本，请先发布再离开。"
                            </p>
                        }
                    })
            }}
        </div>
        {editor}
    }
}

/// 主题笔记：浮起卡片，衬线标题、两行摘要与「N 节 · 更新于」。
#[component]
fn TopicCard(note: Note, book: Option<(i32, String)>) -> impl IntoView {
    let updated = md(&note_time(&note), '.');
    let meta = if note.sections > 0 {
        format!("{} 节 · 更新于 {updated}", note.sections)
    } else {
        format!("更新于 {updated}")
    };
    let href = note_route(&note.slug, book.as_ref().map(|(id, _)| *id)).to_string();
    let book_label = book.map(|(_, title)| {
        view! {
            <span class="note-topic-book">
                <Icon name=IconName::BookOpen size=13/>
                {title}
            </span>
        }
    });
    let summary = (!note.summary.trim().is_empty())
        .then(|| view! { <p class="note-topic-summary">{note.summary.clone()}</p> });
    view! {
        <article class="note-topic">
            <div class="note-topic-top">
                <span class="badge">"主题笔记"</span>
                {book_label}
            </div>
            <h2 class="note-topic-title">
                <a class="note-topic-link" href=href>
                    {note.display_title()}
                </a>
            </h2>
            {summary} <div class="note-topic-foot">
                <span class="tabular-nums">{meta}</span>
                <span class="note-topic-arrow" aria-hidden="true">
                    <Icon name=IconName::ArrowRight size=15/>
                </span>
            </div>
        </article>
    }
}

// ======================= 笔记本目录 =======================

/// 笔记本目录路由，对应 `/notes/book/:id`。
pub struct NotebookRoute {
    id: Memo<Option<i32>>,
    books: RouteData<Vec<Notebook>>,
    notes: RouteData<NotebookPageEntries>,
}

/// 笔记本 id 参数：非数字为 `None`（渲染 404）。`data()` 与悬停预取共用。
fn notebook_id(raw: Option<&str>) -> Option<i32> {
    raw.and_then(|id| id.parse::<i32>().ok())
}

/// 笔记本目录页的笔记本列表；source 是笔记本 id，仅用于与 `notes` 共用刷新节奏。
fn notebook_books(
    _id: Option<i32>,
) -> impl Future<Output = PageJson<Vec<Notebook>>> + Send + 'static {
    fetch_notebooks()
}

/// 笔记本目录页的第一页条目。
#[leptos::lazy]
async fn notebook_notes(id: Option<i32>) -> PageJson<NotebookPageEntries> {
    PageJson::new(match id {
        Some(id) => load_notebook_entries(id, 1).await,
        None => Ok(NotebookPageEntries::default()),
    })
}

#[leptos::lazy]
async fn load_notebook_entries(id: i32, page: i32) -> Result<NotebookPageEntries, ApiError> {
    list_notebook_entries(id, page).await
}

#[lazy_route]
impl LazyRoute for NotebookRoute {
    fn data() -> Self {
        let params = use_params_map();
        let id = Memo::new(move |_| notebook_id(params.read().get("id").as_deref()));
        Self {
            id,
            books: route_data(move || id.get(), notebook_books),
            notes: route_data(move || id.get(), notebook_notes),
        }
    }

    fn view(this: Self) -> AnyView {
        let NotebookRoute { id, books, notes } = this;
        view! {
            <Suspense fallback=|| {
                view! {
                    <div class="notebook">
                        <DelayedSkeleton>
                            <NotebookSkeleton/>
                        </DelayedSkeleton>
                    </div>
                }
            }>
                {move || Suspend::new(async move {
                    let books = books.await;
                    let notes = notes.await;
                    match id.get_untracked() {
                        Some(id) => {
                            view! {
                                <div class="notebook">
                                    <NotebookPage id books notes/>
                                </div>
                            }
                                .into_any()
                        }
                        None => view! { <NotFound/> }.into_any(),
                    }
                })}
            </Suspense>
        }
        .into_any()
    }
}

impl NotebookRoute {
    /// 悬停预取：与 `data()` 相同的取数函数与 source；`id` 是路由参数原文。
    pub fn prefetch_data(id: &str) {
        let id = notebook_id(Some(id));
        prefetch_route_data(id, notebook_books);
        prefetch_route_data(id, notebook_notes);
    }
}

/// 笔记本页：目录请求失败时如实提示并可重试，不误报「笔记本不存在」。
/// 重试与加载更多都是事件处理里的后台请求，结果写进本组件的镜像信号。
#[component]
fn NotebookPage(
    id: i32,
    books: Result<Vec<Notebook>, ApiError>,
    notes: Result<NotebookPageEntries, ApiError>,
) -> impl IntoView {
    let books = RwSignal::new(books);
    let notes = RwSignal::new(notes);
    let books_retrying = RwSignal::new(false);
    let retry_books = move |_| {
        books_retrying.set(true);
        spawn_local(async move {
            let result = list_notebooks().await;
            let _ = books.try_set(result);
            let _ = books_retrying.try_set(false);
        });
    };

    move || match books.get() {
        Err(_) => view! {
            <Title text="笔记本暂时没能加载 · Yggdrasil"/>
            <NotebookBack/>
            <LoadError
                title="笔记本暂时没能加载"
                retrying=books_retrying
                on_retry=retry_books
            />
        }
        .into_any(),
        Ok(books) => match books.iter().find(|b| b.id == id).cloned() {
            None => view! {
                <Title text="笔记本不存在 · Yggdrasil"/>
                <NotebookBack/>
                <EmptyState
                    icon=IconName::BookOpen
                    title="笔记本不存在"
                    description="这个笔记本尚未公开、已归档，或已经被移除。"
                />
            }
            .into_any(),
            Some(book) => {
                let others: Vec<Notebook> = books.iter().filter(|b| b.id != id).cloned().collect();
                view! { <NotebookContent id book others notes/> }.into_any()
            }
        },
    }
}

#[component]
fn NotebookContent(
    id: i32,
    book: Notebook,
    others: Vec<Notebook>,
    notes: RwSignal<Result<NotebookPageEntries, ApiError>>,
) -> impl IntoView {
    let older = RwSignal::new(Vec::<NotebookNote>::new());
    let next_page = RwSignal::new(2_i32);
    let loading_more = RwSignal::new(false);
    let more_failed = RwSignal::new(false);
    let notes_retrying = RwSignal::new(false);

    let first_note = move || {
        notes.with(|notes| {
            notes
                .as_ref()
                .ok()
                .and_then(|page| page.notes.first())
                .map(|first| note_route(&first.slug, Some(id)).to_string())
        })
    };
    let on_more = move |_| {
        loading_more.set(true);
        more_failed.set(false);
        spawn_local(async move {
            match load_notebook_entries(id, next_page.get_untracked()).await {
                Ok(next) => {
                    let _ = older.try_update(|o| o.extend(next.notes));
                    let _ = next_page.try_update(|p| *p += 1);
                }
                Err(_) => {
                    let _ = more_failed.try_set(true);
                }
            }
            let _ = loading_more.try_set(false);
        });
    };
    let retry_notes = move |_| {
        notes_retrying.set(true);
        spawn_local(async move {
            let result = load_notebook_entries(id, 1).await;
            let _ = notes.try_set(result);
            let _ = notes_retrying.try_set(false);
        });
    };

    // 条目：首屏页加已追加的页；编号随位置，追加只会在末尾增加，键用 (序号, id)。
    let entries = Memo::new(move |_| {
        notes.with(|notes| match notes {
            Ok(page) => {
                let mut all = page.notes.clone();
                older.with(|extra| all.extend(extra.iter().cloned()));
                all.into_iter().enumerate().collect::<Vec<_>>()
            }
            Err(_) => Vec::new(),
        })
    });
    let has_more = move || {
        notes.with(|notes| {
            notes
                .as_ref()
                .is_ok_and(|page| (entries.with(|e| e.len()) as i64) < page.total)
        })
    };
    let state = Memo::new(move |_| {
        notes.with(|notes| match notes {
            Ok(page) if !page.notes.is_empty() => 1_u8,
            Ok(_) => 2,
            Err(_) => 0,
        })
    });

    let description = (!book.description.trim().is_empty())
        .then(|| view! { <p class="notebook-description">{book.description.clone()}</p> });
    let others_section = (!others.is_empty()).then(|| {
        view! {
            <section class="notebook-others" aria-labelledby="notebook-others-title">
                <h2 id="notebook-others-title" class="section-label">
                    "其他笔记本"
                </h2>
                <div class="notebook-others-grid">
                    {others
                        .into_iter()
                        .map(|other| {
                            view! {
                                <a
                                    class="notebook-other"
                                    href=Route::NotebookDetail { id: other.id }.to_string()
                                >
                                    <span class="notebook-other-title">{other.title}</span>
                                    <span class="notebook-other-count tabular-nums">
                                        {format!("{} 篇", other.note_count)}
                                    </span>
                                </a>
                            }
                        })
                        .collect_view()}
                </div>
            </section>
        }
    });

    view! {
        <Title text=format!("{} · 笔记本", book.title)/>
        <NotebookBack/>
        <header class="notebook-header page-enter">
            <p class="notebook-label">
                <Icon name=IconName::BookOpen size=14/>
                "笔记本"
            </p>
            <h1 class="notebook-title">{book.title.clone()}</h1>
            {description}
            <p class="notebook-meta tabular-nums">
                <span>{format!("{} 篇", book.note_count)}</span>
                <span>"按阅读顺序编排"</span>
                <span>{format!("更新于 {}", md(&book.updated_at, '.'))}</span>
            </p>
            {move || {
                first_note()
                    .map(|href| {
                        view! {
                            <a class="btn btn-primary btn-lg notebook-start" href=href>
                                "从第一篇读起"
                                <Icon name=IconName::ArrowRight size=16/>
                            </a>
                        }
                    })
            }}
        </header>
        {move || match state.get() {
            1 => {
                view! {
                    <ol class="notebook-entries page-enter" style="--enter-index: 1">
                        <For
                            each=move || entries.get()
                            key=|(index, note)| (*index, note.id)
                            children=move |(index, note)| {
                                view! {
                                    <li>
                                        <NotebookEntry note number=index + 1 book=id/>
                                    </li>
                                }
                            }
                        />
                    </ol>
                    <Show when=has_more>
                        <div class="notes-more">
                            <Button
                                variant=ButtonVariant::Secondary
                                loading=loading_more
                                onclick=on_more
                            >
                                "加载更多"
                            </Button>
                            <Show when=move || more_failed.get()>
                                <p class="notes-more-error" role="alert">
                                    "没能加载更多笔记，再试一次。"
                                </p>
                            </Show>
                        </div>
                    </Show>
                    <p class="notebook-note">"只列出已发布的笔记。"</p>
                }
                    .into_any()
            }
            2 => {
                view! {
                    <EmptyState
                        mascot=Mascot::Doze
                        title="这个笔记本还是空的"
                        description="发布的笔记加入后会按顺序列在这里。"
                    />
                }
                    .into_any()
            }
            _ => {
                view! {
                    <LoadError
                        title="目录暂时没能加载"
                        retrying=notes_retrying
                        on_retry=retry_notes
                    />
                }
                    .into_any()
            }
        }}
        {others_section}
    }
}

#[component]
fn NotebookBack() -> impl IntoView {
    view! {
        <a class="notes-back page-back" href=Route::Notes.to_string()>
            <Icon name=IconName::ArrowLeft size=14/>
            "全部笔记"
        </a>
    }
}

#[component]
fn NotebookEntry(note: NotebookNote, number: usize, book: i32) -> impl IntoView {
    let updated = md(&note.updated_at, '.');
    let meta = match note.kind {
        NoteKind::Topic if note.sections > 0 => {
            format!("主题笔记 · {} 节 · 更新于 {updated}", note.sections)
        }
        NoteKind::Topic => format!("主题笔记 · 更新于 {updated}"),
        NoteKind::Moment => format!("随记 · {updated}"),
    };
    let summary = (!note.summary.trim().is_empty() && !note.title.trim().is_empty())
        .then(|| view! { <span class="notebook-entry-summary">{note.summary.clone()}</span> });
    let title = display_title(note.kind, &note.title, &note.summary);
    view! {
        <a class="notebook-entry" href=note_route(&note.slug, Some(book)).to_string()>
            <span class="notebook-entry-number tabular-nums" aria-hidden="true">
                {format!("{number:02}")}
            </span>
            <span class="notebook-entry-main">
                <span class="notebook-entry-title">{title}</span>
                {summary} <span class="notebook-entry-meta tabular-nums">{meta}</span>
            </span>
            <span class="notebook-entry-arrow" aria-hidden="true">
                <Icon name=IconName::ArrowRight size=15/>
            </span>
        </a>
    }
}

// ======================= 阅读页 =======================

/// 笔记阅读路由，对应 `/notes/:slug`。`book` 来自 `?book=`，指明一条属于多个笔记本的
/// 笔记在哪本里读；无法解析时按未指明处理。
pub struct NoteRoute {
    note: RouteData<PublicNote>,
    context: RouteData<Option<NoteContext>>,
    viewer: RouteData<Option<i32>>,
}

#[leptos::lazy]
async fn fetch_note(slug: String) -> PageJson<PublicNote> {
    PageJson::with_hydration(get_note(slug).await, |note| PublicNote {
        id: note.id,
        slug: note.slug.clone(),
        version: note.version,
        kind: note.kind,
        title: note.title.clone(),
        summary: note.summary.clone(),
        content_html: hydration_skeleton(&note.content_html),
        // 移动端目录在水合后打开抽屉时才渲染，需要完整目录。
        toc_html: note.toc_html.clone(),
        tags: note.tags.clone(),
        created_at: note.created_at,
        updated_at: note.updated_at,
        sections: note.sections,
    })
}

#[leptos::lazy]
async fn fetch_note_context(slug: String, book: Option<i32>) -> PageJson<Option<NoteContext>> {
    PageJson::new(get_note_context(slug, book).await)
}

/// `?book=` 参数：非数字按没有处理。`data()` 与悬停预取共用。
fn book_param(raw: Option<&str>) -> Option<i32> {
    raw.and_then(|book| book.parse::<i32>().ok())
}

/// 笔记所在笔记本的上下文。
fn note_context(
    (slug, book): (String, Option<i32>),
) -> impl Future<Output = PageJson<Option<NoteContext>>> + Send + 'static {
    fetch_note_context(slug, book)
}

#[lazy_route]
impl LazyRoute for NoteRoute {
    fn data() -> Self {
        let params = use_params_map();
        let query = use_query_map();
        let slug = Memo::new(move |_| params.read().get("slug").unwrap_or_default());
        let book = Memo::new(move |_| book_param(query.read().get("book").as_deref()));
        Self {
            note: route_data(move || slug.get(), fetch_note),
            context: route_data(move || (slug.get(), book.get()), note_context),
            viewer: route_data(|| (), unit(fetch_viewer)),
        }
    }

    fn view(this: Self) -> AnyView {
        let NoteRoute {
            note,
            context,
            viewer,
        } = this;
        view! {
            <Suspense fallback=|| {
                view! {
                    <div class="notes">
                        <DelayedSkeleton>
                            <NoteReaderSkeleton/>
                        </DelayedSkeleton>
                    </div>
                }
            }>
                {move || Suspend::new(async move {
                    let note = note.await;
                    // 上下文只影响左栏，失败时按不在任何笔记本中处理。
                    let context = context.await.ok().flatten();
                    // 会话校验失败按访客处理：只是不显示编辑入口。
                    let viewer = viewer.await.ok().flatten();
                    match note {
                        Ok(note) => view! { <NoteReader note context viewer/> }.into_any(),
                        Err(err) if is_not_found(&err) => view! { <NotFound/> }.into_any(),
                        Err(_) => view! { <PageLoadFailed/> }.into_any(),
                    }
                })}
            </Suspense>
        }
        .into_any()
    }
}

impl NoteRoute {
    /// 悬停预取：与 `data()` 相同的取数函数与 source；`book` 是 `?book=` 原文。
    pub fn prefetch_data(slug: String, book: Option<&str>) {
        prefetch_route_data(slug.clone(), fetch_note);
        prefetch_route_data((slug, book_param(book)), note_context);
        prefetch_route_data((), unit(fetch_viewer));
    }
}

/// 阅读页上站长看到的状态：未公开，或工作稿有尚未发布的修改。读者看到的始终是公开版。
fn reader_status(note: &Note) -> Option<(&'static str, &'static str)> {
    match note.published_version {
        None => Some(("muted", "未公开 · 访客看不到")),
        Some(published) if note.version > published => Some(("clay", "有未发布的修改")),
        Some(_) => None,
    }
}

/// 发布后把笔记本目录、上一篇 / 下一篇里本篇的标题换成新标题。
fn retitle(context: &mut NoteContext, slug: &str, title: &str) {
    let links = context
        .siblings
        .iter_mut()
        .chain(context.prev.iter_mut())
        .chain(context.next.iter_mut());
    for link in links.filter(|link| link.slug == slug) {
        link.title = title.to_string();
    }
}

/// 阅读页：左栏加正文。站长（`viewer` 为其用户 id）可在原处编辑：点「编辑」后读取完整
/// 工作稿与编辑器分包（`pages::note_editor::inline`），编辑器挂好后才收起阅读视图；
/// 退出编辑时若公开版已更新，用返回的笔记原地重绘。阅读视图收起而不卸载，正文增强、
/// 目录与灯箱都不用重新初始化。
#[component]
fn NoteReader(
    note: PublicNote,
    context: Option<NoteContext>,
    viewer: Option<i32>,
) -> impl IntoView {
    let id = note.id;
    let shown = RwSignal::new(note);
    let context = RwSignal::new(context);
    // 站长视角：完整工作稿（版本状态）、正在打开、编辑会话与编辑器是否已挂好。
    let owned = RwSignal::new(None::<Note>);
    let opening = RwSignal::new(false);
    let session = RwSignal::new(None::<Note>);
    let mounted = RwSignal::new(false);
    let status = Memo::new(move |_| owned.with(|note| note.as_ref().and_then(reader_status)));
    let toast = use_toast();

    if viewer.is_some() {
        // 水合后读一次工作稿，显示未发布修改等状态；同时预热编辑分包。
        Effect::new(move |_| {
            spawn_local(async move {
                if let Ok(note) = load_owned_note(id).await {
                    let _ = owned.try_set(Some(note));
                }
            });
        });
    }

    let start_edit = move || {
        if opening.get_untracked() || session.with_untracked(Option::is_some) {
            return;
        }
        opening.set(true);
        warm_editor();
        spawn_local(async move {
            let result = load_owned_note(id).await;
            #[cfg(feature = "hydrate")]
            crate::pages::note_editor::inline::preload_inline_editor().await;
            if opening.try_set(false).is_some() {
                return;
            }
            match result {
                Ok(note) => {
                    owned.set(Some(note.clone()));
                    session.set(Some(note));
                }
                Err(error) => toast.error(failure_message("没能打开编辑器", &error)),
            }
        });
    };

    let on_close = Callback::new(move |note: Option<Note>| {
        let Some(note) = note else {
            mounted.set(false);
            session.set(None);
            return;
        };
        if note.deleted_at.is_some() {
            // 移入回收站：读者已看不到这一页，回到笔记列表。
            crate::navigation::replace(&Route::Notes.to_string());
            return;
        }
        if note.published_version == Some(note.version)
            && shown.with_untracked(|shown| shown.version != note.version)
        {
            let title = note.display_title();
            context.update(|context| {
                if let Some(context) = context {
                    retitle(context, &note.slug, &title);
                }
            });
            shown.set(PublicNote::from(note.clone()));
        }
        owned.set(Some(note));
        mounted.set(false);
        session.set(None);
    });

    let actions = move || {
        viewer.map(|_| {
            view! {
                <div class="note-document-actions">
                    {move || {
                        status
                            .get()
                            .map(|(tone, label)| {
                                view! { <StatusDot label=label tone=tone.to_string()/> }
                            })
                    }}
                    <Button
                        variant=ButtonVariant::Ghost
                        size=ButtonSize::Sm
                        icon=IconName::Pencil
                        loading=opening
                        onclick=Callback::new(move |_| start_edit())
                    >
                        "编辑"
                    </Button>
                </div>
            }
            .into_any()
        })
    };

    let editor = move || {
        let owner = viewer?;
        let note = session.get()?;
        let props = InlineEditorProps {
            variant: InlineVariant::Document,
            owner,
            note: Some(note),
            seed: None,
            on_mount: Callback::new(move |()| mounted.set(true)),
            on_close,
        };
        Some(view! {
            <Suspense fallback=|| ()>
                {Suspend::new(async move { inline_note_editor(props).await })}
            </Suspense>
        })
    };

    view! {
        {viewer.is_some().then(|| view! { <EditorStyles/> })}
        <div class="notes">
            <div class="notes-layout note-reader">
                <div class="note-reader-view" hidden=move || mounted.get()>
                    {move || {
                        let note = shown.get();
                        let context = context.get();
                        view! {
                            <NoteRail
                                slug=note.slug.clone()
                                toc_html=note.toc_html.clone()
                                context=context.clone()
                            />
                            <NoteDocument note context actions=actions()/>
                        }
                    }}
                </div>
                {editor}
            </div>
        </div>
    }
}

/// 阅读页左栏：所在笔记本的目录，当前篇浮起并展开本篇小节；不在公开笔记本中时
/// 只有返回链接与本篇小节。小节的当前位置由 yggdrasil-core 的目录 scroll-spy 标出。
#[component]
fn NoteRail(slug: String, toc_html: String, context: Option<NoteContext>) -> impl IntoView {
    let body = if let Some(context) = context {
        let description = (!context.notebook.description.trim().is_empty()).then(|| {
            view! { <p class="note-rail-book-description">{context.notebook.description.clone()}</p> }
        });
        view! {
            <div class="note-rail-book">
                <p class="notes-side-label">"笔记本"</p>
                <a
                    class="note-rail-book-title"
                    href=Route::NotebookDetail { id: context.notebook.id }.to_string()
                >
                    {context.notebook.title.clone()}
                </a>
                {description}
            </div>
            <NotebookDirectory
                context
                current=slug
                toc_html
                spy=true
            />
        }
        .into_any()
    } else if !toc_html.is_empty() {
        view! {
            <div class="note-rail-book">
                <p class="notes-side-label">"本篇"</p>
            </div>
            <NoteSections toc_html spy=true/>
        }
        .into_any()
    } else {
        ().into_any()
    };
    view! {
        <aside class="notes-side note-rail" aria-label="笔记本目录">
            <NotebookBack/>
            {body}
        </aside>
    }
}

/// 笔记本目录的编号列表；当前篇浮起，其下展开本篇小节。
#[component]
fn NotebookDirectory(
    context: NoteContext,
    current: String,
    toc_html: String,
    spy: bool,
) -> impl IntoView {
    let book = context.notebook.id;
    let items = context
        .siblings
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let is_current = item.slug == current;
            let sections = (is_current && !toc_html.is_empty())
                .then(|| view! { <NoteSections toc_html=toc_html.clone() spy/> });
            view! {
                <li>
                    <a
                        class="note-directory-item"
                        href=note_route(&item.slug, Some(book)).to_string()
                        aria-current=is_current.then_some("page")
                    >
                        <span class="note-directory-number tabular-nums" aria-hidden="true">
                            {format!("{:02}", index + 1)}
                        </span>
                        <span>{item.title.clone()}</span>
                    </a>
                    {sections}
                </li>
            }
        })
        .collect_view();
    view! { <ol class="note-directory">{items}</ol> }
}

/// 本篇小节（目录 HTML 的一级）。`spy` 为真时挂上 scroll-spy；抽屉里的副本不挂。
/// 选择器与 yggdrasil-core `toc-sidebar.ts` 的 `NOTE_RAIL` 一致：SSR 直达时增强脚本
/// 先接管，这里的调用遇到同一个 nav 直接返回。
#[component]
fn NoteSections(toc_html: String, spy: bool) -> impl IntoView {
    #[cfg(target_arch = "wasm32")]
    {
        Effect::new(move |_| {
            if spy {
                crate::bridges::globals::init_toc_sidebar(
                    Some("#note-rail-toc"),
                    Some("#note-content"),
                    None,
                );
            }
        });
        on_cleanup(move || {
            if spy {
                crate::bridges::globals::dispose_toc_sidebar(Some("#note-rail-toc"));
            }
        });
    }
    view! {
        // P5 §8.2：scroll-spy 增强在 yggdrasil-enhance.js，按需注入。
        {spy.then(|| view! { <crate::components::enhance_assets::EnhanceScript/> })}
        <nav id=spy.then_some("note-rail-toc") class="note-sections" aria-label="本篇小节">
            <div class="toc-sidebar-body" inner_html=toc_html></div>
        </nav>
    }
}

/// 笔记正文：类型与篇序、衬线标题、时间与标签、正文，以及笔记本内的上一篇 / 下一篇。
/// 后台编辑器的预览（`preview`）只显示正文部分。
///
/// 组件只运行一次：同一实例内 `note` 不会更新，换笔记须由调用方重建。
#[component]
pub fn NoteDocument(
    note: PublicNote,
    #[prop(optional)] preview: bool,
    #[prop(optional, into)] context: MaybeProp<NoteContext>,
    /// 类型行右侧的操作，只有站长有（状态与「编辑」）。
    #[prop(default = None)]
    actions: Option<AnyView>,
) -> impl IntoView {
    let context = context.get_untracked();
    let title = note.display_title();
    let created = ymd(&note.created_at, '.');
    let updated = md(&note.updated_at, '.');
    let book = context.as_ref().map(|c| c.notebook.id);
    let sheet_open = RwSignal::new(false);

    let page_title = (!preview).then(|| view! { <Title text=format!("{title} · 笔记")/> });
    let mobile_entry = (!preview)
        .then(|| {
            let aria_expanded = move || sheet_open.get().to_string();
            if let Some(context) = context.as_ref() {
                Some(
                    view! {
                        <button
                            id="note-directory-trigger"
                            class="note-mobile-entry"
                            type="button"
                            aria-haspopup="dialog"
                            aria-expanded=aria_expanded
                            aria-controls="note-directory-sheet"
                            on:click=move |_| sheet_open.set(true)
                        >
                            <Icon name=IconName::BookOpen size=15/>
                            <span class="tabular-nums">
                                {format!(
                                    "{} · 第 {} / {} 篇",
                                    context.notebook.title,
                                    context.position,
                                    context.total,
                                )}
                            </span>
                            <span class="note-mobile-entry-action">"目录"</span>
                        </button>
                    }
                    .into_any(),
                )
            } else if !note.toc_html.is_empty() {
                Some(
                    view! {
                        <button
                            id="note-directory-trigger"
                            class="note-mobile-entry"
                            type="button"
                            aria-haspopup="dialog"
                            aria-expanded=aria_expanded
                            aria-controls="note-directory-sheet"
                            on:click=move |_| sheet_open.set(true)
                        >
                            <Icon name=IconName::List size=15/>
                            <span>"本篇小节"</span>
                            <span class="note-mobile-entry-action">"目录"</span>
                        </button>
                    }
                    .into_any(),
                )
            } else {
                None
            }
        })
        .flatten();
    let position = context.as_ref().map(|context| {
        view! {
            <span class="tabular-nums">
                {format!("第 {} / {} 篇", context.position, context.total)}
            </span>
        }
    });
    let updated_meta = (note.updated_at.date_naive() != note.created_at.date_naive())
        .then(|| view! { <span>{format!("更新于 {updated}")}</span> });
    let sections_meta =
        (note.sections > 0).then(|| view! { <span>{format!("{} 节", note.sections)}</span> });
    let tags = (!note.tags.is_empty()).then(|| {
        view! {
            <p class="note-document-tags">
                {note
                    .tags
                    .iter()
                    .map(|tag| view! { <span>{format!("#{tag}")}</span> })
                    .collect_view()}
            </p>
        }
    });
    let continue_nav = context
        .as_ref()
        .filter(|c| c.prev.is_some() || c.next.is_some())
        .map(|context| {
            let prev = match context.prev.as_ref() {
                Some(prev) => view! {
                    <a
                        class="note-continue-link"
                        href=note_route(&prev.slug, book).to_string()
                    >
                        <span class="note-continue-dir tabular-nums">
                            {format!("← {:02}", context.position - 1)}
                        </span>
                        <span class="note-continue-title">{prev.title.clone()}</span>
                    </a>
                }
                .into_any(),
                None => view! { <span></span> }.into_any(),
            };
            let next = context.next.as_ref().map(|next| {
                view! {
                    <a
                        class="note-continue-link is-next"
                        href=note_route(&next.slug, book).to_string()
                    >
                        <span class="note-continue-dir tabular-nums">
                            {format!("{:02} →", context.position + 1)}
                        </span>
                        <span class="note-continue-title">{next.title.clone()}</span>
                    </a>
                }
            });
            view! {
                <footer class="note-continue">
                    <p class="note-continue-label">
                        {format!("在《{}》中继续", context.notebook.title)}
                    </p>
                    <nav class="note-continue-links" aria-label="同一笔记本的上一篇与下一篇">
                        {prev} {next}
                    </nav>
                </footer>
            }
        });
    let sheet = (!preview).then(|| {
        let context = context.clone();
        let current = note.slug.clone();
        let toc_html = note.toc_html.clone();
        view! {
            <BottomSheet
                open=sheet_open
                id="note-directory-sheet"
                trigger_id="note-directory-trigger"
                label="笔记本目录"
            >
                <NoteSheetBody
                    context=context.clone()
                    current=current.clone()
                    toc_html=toc_html.clone()
                />
            </BottomSheet>
        }
    });

    view! {
        {page_title}
        <article class="note-document">
            {mobile_entry} <div class="note-document-kicker">
                <span class="badge">{note.kind.label()}</span>
                {position}
                {actions}
            </div> <h1 class="note-document-title">{title.clone()}</h1>
            <p class="note-document-meta tabular-nums">
                <span>{format!("记录于 {created}")}</span>
                {updated_meta}
                {sections_meta}
            </p> {tags}
            <div id="note-content" class="note-document-body">
                <PostContent content_html=note.content_html/>
            </div> {continue_nav}
        </article>
        {sheet}
    }
}

/// 手机抽屉里的目录：选中一篇或一个小节后收起。锚点点击会被全局处理拦下，收不到
/// click，所以改听 pointerup 与 Enter。
#[component]
fn NoteSheetBody(context: Option<NoteContext>, current: String, toc_html: String) -> impl IntoView {
    let sheet = use_sheet_close();
    let body = match context {
        Some(context) => view! {
            <p class="note-sheet-title">{context.notebook.title.clone()}</p>
            <NotebookDirectory context current toc_html spy=false/>
        }
        .into_any(),
        None => view! {
            <p class="note-sheet-title">"本篇小节"</p>
            <NoteSections toc_html spy=false/>
        }
        .into_any(),
    };
    view! {
        <div
            class="note-sheet"
            on:pointerup=move |_| sheet.close()
            on:keydown=move |event| {
                if event.key() == "Enter" {
                    sheet.close();
                }
            }
        >
            {body}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn note(id: i32, day: u32, hour: u32) -> Note {
        let at = Utc.with_ymd_and_hms(2026, 10, day, hour, 0, 0).unwrap();
        Note {
            id,
            slug: format!("n{id}"),
            version: 1,
            kind: NoteKind::Moment,
            title: String::new(),
            content_md: String::new(),
            content_html: String::new(),
            toc_html: String::new(),
            summary: String::new(),
            tags: Vec::new(),
            created_at: at,
            updated_at: at,
            published_at: Some(at),
            published_version: None,
            knowledge_version: None,
            deleted_at: None,
            notebook_ids: Vec::new(),
            sections: 0,
        }
    }

    #[test]
    fn groups_adjacent_notes_by_day() {
        let groups = group_by_day(&[note(1, 15, 16), note(2, 15, 9), note(3, 12, 21)]);
        let shape: Vec<_> = groups
            .iter()
            .map(|g| (g.date.day(), g.notes.len()))
            .collect();
        assert_eq!(shape, [(15, 2), (12, 1)]);
    }

    #[test]
    fn appending_to_a_day_preserves_the_group_key() {
        let one = group_by_day(&[note(1, 15, 16)]);
        let two = group_by_day(&[note(1, 15, 16), note(2, 15, 9)]);
        assert_eq!(one[0].key(), two[0].key());
        assert_ne!(one[0].key(), group_by_day(&[note(2, 15, 9)])[0].key());
    }

    #[test]
    fn relative_day_names_recent_days_and_other_years() {
        let today = NaiveDate::from_ymd_opt(2026, 10, 15).unwrap();
        let day = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        assert_eq!(relative_day(day(2026, 10, 15), today), "今天");
        assert_eq!(relative_day(day(2026, 10, 14), today), "昨天");
        // 2026-10-11 是周日。
        assert_eq!(relative_day(day(2026, 10, 11), today), "周日");
        assert_eq!(relative_day(day(2026, 9, 1), today), "");
        assert_eq!(relative_day(day(2025, 12, 31), today), "2025");
    }

    #[test]
    fn note_routes_carry_the_notebook_only_when_known() {
        assert_eq!(note_route("a", Some(3)).to_string(), "/notes/a?book=3");
        // 查询值为空时整个 `?book=` 省略；阅读页把缺省视为「未指明笔记本」。
        assert_eq!(note_route("a", None).to_string(), "/notes/a");
    }

    #[test]
    fn reader_status_flags_private_notes_and_unpublished_work() {
        let mut current = note(1, 15, 9);
        current.version = 3;
        current.published_version = None;
        assert_eq!(
            reader_status(&current),
            Some(("muted", "未公开 · 访客看不到"))
        );
        current.published_version = Some(2);
        assert_eq!(reader_status(&current), Some(("clay", "有未发布的修改")));
        current.published_version = Some(3);
        assert_eq!(reader_status(&current), None);
    }

    #[test]
    fn retitle_renames_the_note_everywhere_in_its_notebook() {
        let link = |slug: &str, title: &str| NoteLink {
            slug: slug.into(),
            title: title.into(),
        };
        let mut context = NoteContext {
            notebook: Notebook {
                id: 1,
                title: "笔记本".into(),
                description: String::new(),
                is_public: true,
                archived_at: None,
                note_count: 3,
                updated_at: note(1, 15, 9).updated_at,
            },
            position: 2,
            total: 3,
            prev: Some(link("a", "甲")),
            next: Some(link("b", "乙")),
            siblings: vec![link("a", "甲"), link("me", "旧标题"), link("b", "乙")],
        };
        retitle(&mut context, "me", "新标题");
        assert_eq!(context.siblings[1].title, "新标题");
        retitle(&mut context, "b", "乙二");
        assert_eq!(
            context.next.as_ref().map(|n| n.title.as_str()),
            Some("乙二")
        );
        assert_eq!(context.siblings[2].title, "乙二");
        assert_eq!(context.prev.as_ref().map(|n| n.title.as_str()), Some("甲"));
    }

    #[test]
    fn reader_shows_edit_controls_only_to_the_owner() {
        let public = PublicNote::from(note(7, 15, 9));
        let render = |viewer: Option<i32>| {
            let public = public.clone();
            Owner::new().with(|| {
                leptos_meta::provide_meta_context();
                crate::components::ui::provide_toaster();
                view! { <NoteReader note=public context=None viewer/> }.to_html()
            })
        };
        let visitor = render(None);
        assert!(!visitor.contains("note-document-actions"));
        assert!(visitor.contains("note-reader-view"));
        let owner = render(Some(1));
        assert!(owner.contains("note-document-actions"));
        assert!(owner.contains("编辑"));
    }

    #[test]
    fn place_note_replaces_in_place_inserts_new_and_removes_retracted() {
        let item = |id: i32, version: i32, published: Option<i32>| {
            let mut n = note(id, 15, 9);
            n.version = version;
            n.published_version = published;
            n
        };
        let mut list = vec![item(1, 1, Some(1)), item(2, 1, Some(1))];
        // 原地替换并沿用列表里的时间：位置与分组不跳。
        let mut edited = item(2, 3, Some(3));
        edited.updated_at = note(2, 20, 9).updated_at;
        edited.content_html = "<p>新</p>".into();
        assert_eq!(place_note(&mut list, &edited, true), Placement::Replaced);
        assert_eq!((list[1].version, list.len()), (3, 2));
        assert_eq!(list[1].updated_at, note(2, 15, 9).updated_at);
        assert_eq!(list[1].content_html, "<p>新</p>");
        // 公开版仍是旧版本：读者看到的没变。
        assert_eq!(
            place_note(&mut list, &item(1, 2, Some(1)), true),
            Placement::Unchanged
        );
        // 新公开的笔记只在允许时插到最前。
        assert_eq!(
            place_note(&mut list, &item(3, 1, Some(1)), false),
            Placement::Unchanged
        );
        assert_eq!(
            place_note(&mut list, &item(3, 1, Some(1)), true),
            Placement::Inserted
        );
        assert_eq!(list[0].id, 3);
        // 撤回与移入回收站：移除。
        assert_eq!(
            place_note(&mut list, &item(1, 2, None), true),
            Placement::Removed
        );
        let mut trashed = item(3, 2, Some(2));
        trashed.deleted_at = Some(trashed.updated_at);
        assert_eq!(place_note(&mut list, &trashed, true), Placement::Removed);
        assert_eq!(list.iter().map(|n| n.id).collect::<Vec<_>>(), [2]);
        // 还没公开的新草稿不进列表。
        assert_eq!(
            place_note(&mut list, &item(4, 1, None), true),
            Placement::Unchanged
        );
    }

    #[test]
    fn only_locally_checkable_filters_accept_new_notes() {
        let mut moment = note(1, 15, 9);
        moment.tags = vec!["Rust".into()];
        let with = |filter: NoteFilter| fits_filter(&filter, &moment);
        assert!(with(first_filter()));
        assert!(with(NoteFilter {
            kind: Some(NoteKind::Moment),
            tag: "Rust".into(),
            ..first_filter()
        }));
        assert!(!with(NoteFilter {
            kind: Some(NoteKind::Topic),
            ..first_filter()
        }));
        assert!(!with(NoteFilter {
            tag: "Go".into(),
            ..first_filter()
        }));
        assert!(!with(NoteFilter {
            query: "rust".into(),
            ..first_filter()
        }));
    }

    #[test]
    fn moments_offer_editing_only_in_the_owner_stream() {
        let mut moment = note(5, 15, 9);
        moment.summary = "一句随记".into();
        let render = |owner: bool| {
            let moment = moment.clone();
            Owner::new().with(|| {
                leptos_meta::provide_meta_context();
                crate::components::ui::provide_toaster();
                if owner {
                    provide_context(StreamEditing {
                        owner: 1,
                        active: RwSignal::new(None),
                        fresh: RwSignal::new(None),
                        place: Callback::new(|_| {}),
                    });
                }
                view! { <MomentEntry note=moment active_tag="" on_tag=|_: String| {}/> }.to_html()
            })
        };
        let visitor = render(false);
        assert!(!visitor.contains("note-moment-edit"));
        assert!(visitor.contains("note-moment-view"));
        assert!(render(true).contains("note-moment-edit"));
    }

    #[test]
    fn first_filter_is_the_unfiltered_first_page() {
        let filter = first_filter();
        assert_eq!(filter.page, 1);
        assert!(filter.query.is_empty() && filter.tag.is_empty() && filter.kind.is_none());
    }

    #[test]
    fn topic_card_links_to_the_note_within_its_notebook() {
        let mut topic = note(4, 15, 9);
        topic.kind = NoteKind::Topic;
        topic.title = "主题".to_string();
        topic.summary = "摘要".to_string();
        topic.sections = 3;
        let html = Owner::new().with(|| {
            view! { <TopicCard note=topic book=Some((2, "笔记本".to_string()))/> }.to_html()
        });
        assert!(html.contains(r#"href="/notes/n4?book=2""#));
        assert!(html.contains("3 节 · 更新于 10.15"));
        assert!(html.contains("note-topic-book"));
    }

    #[test]
    fn notebook_entry_numbers_and_describes_each_kind() {
        let moment = NotebookNote {
            id: 5,
            slug: "n5".into(),
            kind: NoteKind::Moment,
            title: "标题".into(),
            summary: "摘要".into(),
            sections: 0,
            updated_at: note(5, 15, 9).updated_at,
        };
        let html =
            Owner::new().with(|| view! { <NotebookEntry note=moment number=3 book=9/> }.to_html());
        assert!(html.contains(r#"href="/notes/n5?book=9""#));
        assert!(html.contains("03"));
        assert!(html.contains("随记 · 10.15"));
        assert!(html.contains("notebook-entry-summary"));
    }
}

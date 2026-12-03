//! 公开页面与评论区加载占位。

use super::atoms::SkeletonBox;
use crate::pages::changelog::ChangelogHeader;
use crate::pages::friends::FriendsHeader;
use crate::pages::tags::TagIntro;
use crate::pages::writing_guide::WritingHeader;
use leptos::prelude::*;

/// 目录占位每行的宽度，错落排布更像真实标题。
const OUTLINE_WIDTHS: [&str; 6] = [
    "width: 70%",
    "width: 90%",
    "width: 60%",
    "width: 85%",
    "width: 75%",
    "width: 50%",
];
/// 索引每行标题的宽度。
const HOME_ROW_WIDTHS: [&str; 5] = [
    "width: 70%",
    "width: 55%",
    "width: 80%",
    "width: 62%",
    "width: 74%",
];

#[component]
pub fn HomeSkeleton(#[prop(default = 1)] current_page: i32) -> impl IntoView {
    if current_page > 1 {
        return view! {
            <div class="home home-paged" role="status" aria-label="正在加载文章">
                <header class="home-paged-header">
                    <SkeletonBox height="1rem" width="5rem"/>
                    <SkeletonBox width="10rem" class="home-skeleton-title"/>
                    <SkeletonBox height="1rem" width="4rem"/>
                </header>
                <HomePostsSkeleton current_page=current_page/>
            </div>
        }
        .into_any();
    }
    view! {
        <div class="home" role="status" aria-label="正在加载首页">
            <div class="home-hero">
                <SkeletonBox height="0.75rem" width="14rem" style="--skeleton-max-width: 100%"/>
                <SkeletonBox width="22rem" class="home-skeleton-title" style="--skeleton-margin-top: 1.5rem; --skeleton-max-width: 100%"/>
                <SkeletonBox width="17rem" class="home-skeleton-title" style="--skeleton-margin-top: 0.75rem; --skeleton-max-width: 100%"/>
                <SkeletonBox height="0.875rem" width="28rem" style="--skeleton-margin-top: 1.5rem; --skeleton-max-width: 100%"/>
                <SkeletonBox class="home-skeleton-composer" style="--skeleton-margin-top: 2.25rem"/>
            </div>
            <div class="home-section">
                <SkeletonBox height="0.75rem" width="4rem" style="--skeleton-margin-bottom: 1rem"/>
                <div class="home-latest">
                    <div class="home-latest-main">
                        <SkeletonBox height="0.75rem" width="10rem"/>
                        <SkeletonBox height="1.75rem" width="calc(4 / 5 * 100%)" style="--skeleton-margin-top: 1rem"/>
                        <SkeletonBox height="0.75rem" width="100%" style="--skeleton-margin-top: 1rem"/>
                        <SkeletonBox height="0.75rem" width="calc(3 / 4 * 100%)" style="--skeleton-margin-top: 0.625rem"/>
                    </div>
                    <div class="home-latest-outline">
                        <SkeletonBox height="0.75rem" width="4rem" style="--skeleton-margin-bottom: 0.75rem"/>
                        <div class="home-skeleton-lines">
                            {OUTLINE_WIDTHS
                                .iter()
                                .map(|width| view! { <SkeletonBox height="0.75rem" style=*width/> })
                                .collect_view()}
                        </div>
                    </div>
                </div>
            </div>
            <HomePostsSkeleton current_page=current_page/>
        </div>
    }
    .into_any()
}

/// 文章索引占位：月份分隔与五行条目。
#[component]
pub fn HomePostsSkeleton(current_page: i32) -> impl IntoView {
    view! {
        <div class="home-index" aria-hidden="true">
            {(current_page == 1)
                .then(|| {
                    view! {
                        <div class="home-index-heading">
                            <SkeletonBox height="1.25rem" width="7rem"/>
                            <SkeletonBox height="1rem" width="3rem"/>
                        </div>
                    }
                })}
            <div class="home-month">
                <SkeletonBox height="0.75rem" width="4rem" class="home-month-label"/>
                {HOME_ROW_WIDTHS
                    .iter()
                    .map(|width| {
                        view! {
                            <div class="home-row home-row-skeleton">
                                <SkeletonBox height="0.75rem" width="2.5rem"/>
                                <div>
                                    <SkeletonBox height="1rem" style=*width/>
                                    <SkeletonBox height="0.75rem" width="90%" style="--skeleton-margin-top: 0.5rem"/>
                                </div>
                                <SkeletonBox height="0.75rem" width="3.5rem" class="home-row-meta"/>
                            </div>
                        }
                    })
                    .collect_view()}
            </div>
        </div>
    }
}

/// 标签占位的宽度，错落排布更像真实标签。
const CHIP_WIDTHS: [&str; 10] = [
    "width: 4.5rem",
    "width: 3.5rem",
    "width: 5.5rem",
    "width: 4rem",
    "width: 6rem",
    "width: 3.75rem",
    "width: 5rem",
    "width: 4.25rem",
    "width: 3.25rem",
    "width: 5.25rem",
];
/// 文章行标题的宽度。
const ARCHIVE_ROW_WIDTHS: [&str; 5] = [
    "width: 72%",
    "width: 58%",
    "width: 80%",
    "width: 64%",
    "width: 50%",
];

/// 归档页整页占位：页标题之下的全部区块。
#[component]
pub fn ArchiveSkeleton() -> impl IntoView {
    view! {
        <div class="archive">
            <header class="archive-header">
                <h1 class="archive-title">"归档"</h1>
            </header>
            <ArchiveBodySkeleton/>
        </div>
    }
}

/// 标签详情整页占位：开场照常显示，只有数据区占位。
#[component]
pub fn TagDetailSkeleton(#[prop(into)] tag: String) -> impl IntoView {
    view! {
        <div class="archive">
            <TagIntro tag=tag/>
            <ArchiveBodySkeleton/>
        </div>
    }
}

/// 摘要行、标签区与两个年份分组的占位。
#[component]
pub fn ArchiveBodySkeleton() -> impl IntoView {
    view! {
        <div role="status" aria-label="正在加载文章">
            <div aria-hidden="true">
                <SkeletonBox height="1rem" width="15rem" class="archive-summary" style="--skeleton-max-width: 100%"/>
                <div class="archive-tags">
                    <div class="archive-tags-head">
                        <SkeletonBox height="0.75rem" width="3.5rem"/>
                    </div>
                    <div class="archive-tags-list">
                        {CHIP_WIDTHS
                            .iter()
                            .map(|width| view! { <SkeletonBox height="1.75rem" radius="9999px" style=*width/> })
                            .collect_view()}
                    </div>
                </div>
                <div class="archive-years">
                    {(0..2)
                        .map(|_| {
                            view! {
                                <div class="archive-year">
                                    <div class="archive-year-label">
                                        <SkeletonBox height="2rem" width="5rem"/>
                                        <SkeletonBox height="0.75rem" width="2.5rem" style="--skeleton-margin-top: 0.5rem"/>
                                    </div>
                                    <div class="archive-rows">
                                        {ARCHIVE_ROW_WIDTHS
                                            .iter()
                                            .map(|width| {
                                                view! {
                                                    <div class="archive-entry archive-entry-skeleton">
                                                        <SkeletonBox height="0.75rem" width="2.5rem"/>
                                                        <SkeletonBox height="1rem" style=*width/>
                                                    </div>
                                                }
                                            })
                                            .collect_view()}
                                    </div>
                                </div>
                            }
                        })
                        .collect_view()}
                </div>
            </div>
        </div>
    }
}

/// 正文段落占位的宽度，错落排布更像真实段落。
const PARAGRAPH_WIDTHS: [&str; 8] = [
    "width: 100%",
    "width: 96%",
    "width: 88%",
    "width: 100%",
    "width: 72%",
    "width: 94%",
    "width: 100%",
    "width: 60%",
];

/// 文章详情/预览页共享的正文骨架屏片段。供 [`PostDetailSkeleton`] 与
/// [`crate::components::skeletons::admin::PostPreviewSkeleton`]
/// 复用，两者视觉上唯一差异是预览页顶部多一段预览横幅。
#[component]
pub fn PostDetailBody() -> impl IntoView {
    view! {
        <div class="post-header">
            <SkeletonBox height="0.75rem" width="7rem"/>
            <SkeletonBox class="post-skeleton-title" style="--skeleton-margin-top: 1.25rem"/>
            <SkeletonBox width="calc(3 / 5 * 100%)" class="post-skeleton-title" style="--skeleton-margin-top: 0.625rem"/>
            <SkeletonBox height="0.75rem" width="18rem" style="--skeleton-margin-top: 1.5rem; --skeleton-max-width: 100%"/>
        </div>
        <div class="post-skeleton-body">
            {PARAGRAPH_WIDTHS
                .iter()
                .map(|width| view! { <SkeletonBox height="0.875rem" style=*width/> })
                .collect_view()}
            <SkeletonBox class="post-skeleton-block"/>
        </div>
    }
}

/// 文章详情页骨架屏组件。
#[component]
pub fn PostDetailSkeleton() -> impl IntoView {
    view! {
        <div class="post-layout">
            <article class="post-single" role="status" aria-label="正在加载文章">
                <PostDetailBody/>
            </article>
        </div>
    }
}

/// 评论列表骨架屏组件：两条顶层评论夹一条回复，复用评论列表的类名。
#[component]
pub fn CommentListSkeleton() -> impl IntoView {
    view! {
        <div class="comment-list" aria-hidden="true">
            <div class="comment">
                <SkeletonBox class="comment-avatar"/>
                <div class="comment-main comment-skeleton-lines">
                    <SkeletonBox height="0.875rem" width="6rem"/>
                    <SkeletonBox height="0.75rem" width="100%"/>
                    <SkeletonBox height="0.75rem" width="calc(2 / 3 * 100%)"/>
                </div>
            </div>
            <div class="comment is-child">
                <SkeletonBox class="comment-avatar"/>
                <div class="comment-main comment-skeleton-lines">
                    <SkeletonBox height="0.875rem" width="5rem"/>
                    <SkeletonBox height="0.75rem" width="calc(3 / 4 * 100%)"/>
                </div>
            </div>
            <div class="comment">
                <SkeletonBox class="comment-avatar"/>
                <div class="comment-main comment-skeleton-lines">
                    <SkeletonBox height="0.875rem" width="7rem"/>
                    <SkeletonBox height="0.75rem" width="100%"/>
                    <SkeletonBox height="0.75rem" width="calc(1 / 2 * 100%)"/>
                </div>
            </div>
        </div>
    }
}

/// 笔记流占位：日期标签、两条随记与一块卡片。
#[component]
pub fn NotesStreamSkeleton() -> impl IntoView {
    view! {
        <div class="notes-stream-skeleton" aria-hidden="true">
            <SkeletonBox height="0.75rem" width="6rem"/>
            {(0..2)
                .map(|_| {
                    view! {
                        <div class="note-moment">
                            <SkeletonBox height="0.75rem" width="2.5rem"/>
                            <div>
                                <SkeletonBox height="1rem" width="100%"/>
                                <SkeletonBox height="1rem" width="calc(3 / 4 * 100%)" style="--skeleton-margin-top: 0.5rem"/>
                            </div>
                        </div>
                    }
                })
                .collect_view()}
            <SkeletonBox height="9rem" width="100%" radius="10px" style="--skeleton-margin-top: 0.75rem"/>
        </div>
    }
}

/// 列表页整页占位：页头、左栏与笔记流，与真实布局对齐。
#[component]
pub fn NotesPageSkeleton() -> impl IntoView {
    view! {
        <div class="notes" role="status" aria-label="正在加载笔记">
            <div class="notes-header" aria-hidden="true">
                <div>
                    <h1 class="notes-title page-title">"笔记"</h1>
                    <SkeletonBox height="1rem" width="18rem" style="--skeleton-margin-top: 0.75rem; --skeleton-max-width: 100%"/>
                </div>
            </div>
            <div class="notes-layout" aria-hidden="true">
                <div class="notes-side">
                    <SkeletonBox height="34px" width="100%" radius="0.5rem"/>
                    <div class="notes-side-group">
                        {(0..3)
                            .map(|_| view! { <SkeletonBox height="2rem" width="100%" radius="0.5rem" style="--skeleton-margin-top: var(--spacing)"/> })
                            .collect_view()}
                    </div>
                </div>
                <div class="notes-stream">
                    <NotesStreamSkeleton/>
                </div>
            </div>
        </div>
    }
}

/// 笔记本页占位：标题、简介、开始阅读按钮与条目列表。
#[component]
pub fn NotebookSkeleton() -> impl IntoView {
    view! {
        <div role="status" aria-label="正在加载笔记本">
            <div aria-hidden="true">
                <SkeletonBox height="0.75rem" width="5rem"/>
                <SkeletonBox height="2.25rem" width="14rem" style="--skeleton-margin-top: 2rem"/>
                <SkeletonBox height="1rem" width="100%" style="--skeleton-margin-top: 1rem"/>
                <SkeletonBox height="2.5rem" width="9rem" radius="10px" style="--skeleton-margin-top: 1.5rem"/>
                <div class="notebook-entries">
                    {(0..4)
                        .map(|_| {
                            view! {
                                <div class="notebook-entry">
                                    <SkeletonBox height="1.25rem" width="1.75rem"/>
                                    <div>
                                        <SkeletonBox height="1.25rem" width="calc(3 / 5 * 100%)"/>
                                        <SkeletonBox height="0.75rem" width="100%" style="--skeleton-margin-top: 0.75rem"/>
                                    </div>
                                </div>
                            }
                        })
                        .collect_view()}
                </div>
            </div>
        </div>
    }
}

/// 阅读页占位：左栏目录与正文。
#[component]
pub fn NoteReaderSkeleton() -> impl IntoView {
    view! {
        <div class="notes-layout note-reader" role="status" aria-label="正在加载笔记">
            <div class="notes-side note-rail" aria-hidden="true">
                <SkeletonBox height="0.75rem" width="5rem"/>
                {(0..4)
                    .map(|_| view! { <SkeletonBox height="1.75rem" width="100%" radius="0.5rem" style="--skeleton-margin-top: 0.5rem"/> })
                    .collect_view()}
            </div>
            <div class="note-document" aria-hidden="true">
                <SkeletonBox height="1.25rem" width="6rem" radius="9999px"/>
                <SkeletonBox height="2.25rem" width="calc(4 / 5 * 100%)" style="--skeleton-margin-top: 1rem"/>
                <SkeletonBox height="0.75rem" width="12rem" style="--skeleton-margin-top: 1rem"/>
                <div class="note-body-skeleton-lines">
                    {(0..6)
                        .map(|_| view! { <SkeletonBox height="0.875rem" width="100%"/> })
                        .collect_view()}
                </div>
            </div>
        </div>
    }
}

/// 前台笔记路径的三种版式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NotesLayout {
    /// `/notes`：笔记列表。
    List,
    /// `/notes/book/:id`：笔记本。
    Notebook,
    /// `/notes/:slug`：单篇笔记。
    Note,
}

/// 按路径区分版式；忽略查询串、片段与结尾的 `/`。
/// 与路由表一致：`/notes/book/:id` 恰好两段才是笔记本，其余单段 `/notes/<x>` 都是笔记
/// （含 slug 恰为 `book` 的笔记）。
fn notes_layout(path: &str) -> NotesLayout {
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let mut segments = path
        .strip_prefix("/notes")
        .unwrap_or_default()
        .split('/')
        .filter(|segment| !segment.is_empty());
    match (segments.next(), segments.next(), segments.next()) {
        (Some("book"), Some(_), None) => NotesLayout::Notebook,
        (Some(_), None, _) => NotesLayout::Note,
        _ => NotesLayout::List,
    }
}

/// 路由切换时的整页占位：按目标路径选择（`path` 为 `pathname`，可带查询串）。
#[component]
pub fn NotesRouteSkeleton(#[prop(into)] path: String) -> impl IntoView {
    match notes_layout(&path) {
        NotesLayout::Note => view! {
            <div class="notes">
                <NoteReaderSkeleton/>
            </div>
        }
        .into_any(),
        NotesLayout::Notebook => view! {
            <div class="notebook">
                <NotebookSkeleton/>
            </div>
        }
        .into_any(),
        NotesLayout::List => view! { <NotesPageSkeleton/> }.into_any(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_layout_distinguishes_list_notebook_and_note() {
        assert_eq!(notes_layout("/notes"), NotesLayout::List);
        assert_eq!(notes_layout("/notes/"), NotesLayout::List);
        assert_eq!(notes_layout("/notes/book/3"), NotesLayout::Notebook);
        assert_eq!(notes_layout("/notes/hello"), NotesLayout::Note);
        assert_eq!(notes_layout("/notes/hello?book=3"), NotesLayout::Note);
        assert_eq!(notes_layout("/notes/book"), NotesLayout::Note);
        assert_eq!(notes_layout("/notes/book/3/x"), NotesLayout::List);
    }

    #[test]
    fn notes_route_skeleton_uses_the_matching_wrapper() {
        let html = |path: &str| {
            let path = path.to_string();
            Owner::new().with(|| view! { <NotesRouteSkeleton path=path/> }.to_html())
        };
        assert!(html("/notes/book/3").contains(r#"class="notebook""#));
        assert!(html("/notes/hello").contains("note-reader"));
        assert!(html("/notes").contains("notes-header"));
    }
}

#[component]
pub fn FriendsSkeleton() -> impl IntoView {
    view! {
        <FriendsHeader/>
        <div role="status" aria-label="正在加载友链">
            <div class="friends-grid" aria-hidden="true">
                {(0..4)
                    .map(|_| {
                        view! {
                            <div class="friend-card friend-card-skeleton">
                                <SkeletonBox height="2.75rem" width="2.75rem" radius="0.75rem" style="--skeleton-flex-shrink: 0"/>
                                <div class="friend-skeleton-copy">
                                    <SkeletonBox height="1rem" width="7rem"/>
                                    <SkeletonBox height="0.75rem" width="6rem" style="--skeleton-margin-top: 0.5rem"/>
                                    <SkeletonBox height="0.75rem" width="100%" style="--skeleton-margin-top: 0.75rem"/>
                                </div>
                            </div>
                        }
                    })
                    .collect_view()}
            </div>
        </div>
    }
}

/// 更新日志加载占位：镜像有界版本目录和小屏横向版本条。
#[component]
pub fn ChangelogSkeleton() -> impl IntoView {
    view! {
        <div class="changelog">
            <ChangelogHeader/>
            <div class="changelog-layout" role="status" aria-label="正在加载更新日志">
                <div class="changelog-nav" aria-hidden="true">
                    <div class="changelog-nav-panel">
                        <div class="changelog-nav-head">
                            <SkeletonBox height="0.75rem" width="2rem"/>
                        </div>
                        <div class="changelog-nav-scroll">
                            <div class="changelog-nav-items">
                                {(0..6)
                                    .map(|_| {
                                        view! {
                                            <div class="changelog-nav-link">
                                                <SkeletonBox height="0.75rem" width="3rem"/>
                                                <SkeletonBox height="0.75rem" width="2rem"/>
                                            </div>
                                        }
                                    })
                                    .collect_view()}
                            </div>
                        </div>
                    </div>
                </div>
                <div class="changelog-releases" aria-hidden="true">
                    {(0..2)
                        .map(|_| {
                            view! {
                                <div class="changelog-version">
                                    <SkeletonBox height="1.5rem" width="6rem"/>
                                    {(0..2)
                                        .map(|_| {
                                            view! {
                                                <div class="changelog-group">
                                                    <SkeletonBox height="1.25rem" width="3rem" radius="9999px"/>
                                                    <div class="changelog-card-skeleton-lines">
                                                        <SkeletonBox height="0.875rem" width="100%"/>
                                                        <SkeletonBox height="0.875rem" width="calc(5 / 6 * 100%)"/>
                                                        <SkeletonBox height="0.875rem" width="calc(3 / 4 * 100%)"/>
                                                    </div>
                                                </div>
                                            }
                                        })
                                        .collect_view()}
                                </div>
                            }
                        })
                        .collect_view()}
                </div>
            </div>
        </div>
    }
}

/// 写作指南页骨架屏组件。
#[component]
pub fn WritingGuideSkeleton() -> impl IntoView {
    view! {
        <article class="writing-page">
            <WritingHeader/>
            <div role="status" aria-label="正在加载写作指南">
                <div class="writing-steps" aria-hidden="true">
                    {(0..2)
                        .map(|_| {
                            view! {
                                <div class="writing-step">
                                    <div class="writing-step-rail">
                                        <SkeletonBox height="1.75rem" width="1.75rem" radius="9999px"/>
                                    </div>
                                    <div class="writing-step-body">
                                        <SkeletonBox height="1rem" width="7rem"/>
                                        <SkeletonBox height="0.75rem" width="100%" style="--skeleton-margin-top: 0.75rem"/>
                                        <SkeletonBox height="7rem" width="100%" radius="14px" style="--skeleton-margin-top: 1rem"/>
                                    </div>
                                </div>
                            }
                        })
                        .collect_view()}
                </div>
            </div>
        </article>
    }
}

/// 结果标题的宽度，错落排布更像真实结果。
const TITLE_WIDTHS: [&str; 4] = ["width: 62%", "width: 78%", "width: 54%", "width: 70%"];

#[component]
pub fn SearchSkeleton() -> impl IntoView {
    view! {
        <div class="search-skeleton" role="status" aria-label="正在搜索">
            <div aria-hidden="true">
                <SkeletonBox height="1rem" width="9rem" style="--skeleton-margin-bottom: 1rem"/>
                {TITLE_WIDTHS
                    .iter()
                    .map(|width| {
                        view! {
                            <div class="search-result search-result-skeleton">
                                <SkeletonBox height="1rem" style=*width/>
                                <SkeletonBox height="0.75rem" width="100%" style="--skeleton-margin-top: 0.75rem"/>
                                <SkeletonBox height="0.75rem" width="calc(4 / 5 * 100%)" style="--skeleton-margin-top: 0.5rem"/>
                                <SkeletonBox height="0.75rem" width="10rem" style="--skeleton-margin-top: 0.75rem"/>
                            </div>
                        }
                    })
                    .collect_view()}
            </div>
        </div>
    }
}

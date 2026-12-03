//! 后台页面加载占位。

use super::atoms::{AdminPageHeadSkeleton, SkeletonBox};
use super::public::PostDetailBody;
use leptos::prelude::*;

/// 仪表盘内容区骨架屏组件。
#[component]
pub fn AdminDashboardSkeleton() -> impl IntoView {
    view! {
        <div class="admin-dash" aria-hidden="true">
            <AdminPageHeadSkeleton title_width="11rem" subtitle_width="14rem"/>
            <div class="dash-tiles">
                {(0..4)
                    .map(|_| {
                        view! {
                            <div class="admin-panel dash-tile">
                                <SkeletonBox height="0.875rem" width="3rem" radius="0.25rem"/>
                                <SkeletonBox class="dash-tile-value-skeleton"/>
                                <SkeletonBox height="0.75rem" width="6rem" radius="0.25rem" style="--skeleton-margin-top: 0.5rem"/>
                            </div>
                        }
                    })
                    .collect_view()}
            </div>
            <div class="dash-cols">
                <div class="dash-col">
                    <div class="admin-panel dash-chart">
                        <SkeletonBox height="1rem" width="7rem" radius="0.25rem"/>
                        <SkeletonBox class="dash-chart-skeleton"/>
                    </div>
                    <div class="admin-panel dash-list">
                        <div class="dash-panel-head dash-panel-head-rule">
                            <SkeletonBox height="1rem" width="5rem" radius="0.25rem"/>
                        </div>
                        <div class="dash-list-body">
                            {(0..5)
                                .map(|_| view! { <SkeletonBox class="dash-row-skeleton"/> })
                                .collect_view()}
                        </div>
                    </div>
                </div>
                <div class="dash-col">
                    <div class="admin-panel dash-list">
                        <div class="dash-panel-head dash-panel-head-rule">
                            <SkeletonBox height="1rem" width="5rem" radius="0.25rem"/>
                        </div>
                        <div class="dash-list-body">
                            {(0..4)
                                .map(|_| view! { <SkeletonBox class="dash-comment-skeleton"/> })
                                .collect_view()}
                        </div>
                    </div>
                </div>
            </div>
        </div>
    }
}

#[component]
fn PostListSkeleton(
    table_class: &'static str,
    rows: usize,
    #[prop(into)] head: ViewFn,
    #[prop(into)] row: ViewFn,
) -> impl IntoView {
    view! {
        <div class="admin-panel admin-table-wrap" aria-hidden="true">
            <table class=format!("admin-table admin-post-table {table_class}")>
                <thead>{head.run()}</thead>
                <tbody>{(0..rows).map(|_| row.run()).collect_view()}</tbody>
            </table>
        </div>
    }
}

#[component]
fn PostSelectionSkeleton() -> impl IntoView {
    view! { <SkeletonBox height="1rem" width="1rem" radius="0.25rem"/> }
}

#[component]
fn PostTitleSkeleton() -> impl IntoView {
    view! {
        <SkeletonBox height="1rem" width="calc(3 / 4 * 100%)" radius="0.25rem"/>
        <SkeletonBox height="0.75rem" width="calc(1 / 3 * 100%)" radius="0.25rem" style="--skeleton-margin-top: 0.375rem"/>
    }
}

/// 文章表格骨架屏（列表加载中使用）。
#[component]
pub fn PostsTableSkeleton() -> impl IntoView {
    view! {
        <PostListSkeleton
            table_class="admin-posts-table"
            rows=8
            head=|| view! {
                <tr>
                    <th class="admin-table-check">
                        <PostSelectionSkeleton/>
                    </th>
                    <th>
                        <SkeletonBox height="0.75rem" width="2.5rem" radius="0.25rem"/>
                    </th>
                    <th>
                        <SkeletonBox height="0.75rem" width="2.5rem" radius="0.25rem"/>
                    </th>
                    <th class="admin-posts-tags">
                        <SkeletonBox height="0.75rem" width="2.5rem" radius="0.25rem"/>
                    </th>
                    <th class="admin-posts-words">
                        <SkeletonBox height="0.75rem" width="2rem" radius="0.25rem" style="--skeleton-margin-left: auto"/>
                    </th>
                    <th>
                        <SkeletonBox height="0.75rem" width="3.5rem" radius="0.25rem"/>
                    </th>
                    <th class="admin-table-actions"></th>
                </tr>
            }
            row=|| view! {
                <tr>
                    <td class="admin-table-check">
                        <PostSelectionSkeleton/>
                    </td>
                    <td class="admin-posts-title">
                        <PostTitleSkeleton/>
                    </td>
                    <td class="admin-posts-status">
                        <SkeletonBox height="0.875rem" width="3.5rem" radius="0.25rem"/>
                    </td>
                    <td class="admin-posts-tags">
                        <SkeletonBox height="0.875rem" width="5rem" radius="0.25rem"/>
                    </td>
                    <td class="admin-posts-words">
                        <SkeletonBox height="0.875rem" width="2.5rem" radius="0.25rem" style="--skeleton-margin-left: auto"/>
                    </td>
                    <td class="admin-posts-date">
                        <SkeletonBox height="0.875rem" width="7rem" radius="0.25rem"/>
                    </td>
                    <td class="admin-table-actions">
                        <SkeletonBox height="1.5rem" width="1.5rem" radius="0.375rem" style="--skeleton-margin-left: auto"/>
                    </td>
                </tr>
            }
        />
    }
}

/// 文章列表全页骨架屏（AdminLayout 路由级 fallback）。
#[component]
pub fn PostsSkeleton() -> impl IntoView {
    view! {
        <div class="admin-posts" aria-hidden="true">
            <AdminPageHeadSkeleton
                title_width="5rem"
                subtitle_width="11rem"
                actions=|| {
                    view! {
                        <SkeletonBox height="34px" width="34px" radius="0.5rem"/>
                        <SkeletonBox height="34px" width="7rem" radius="0.5rem"/>
                    }
                }
            />
            <div class="admin-toolbar">
                <SkeletonBox height="2rem" width="18rem" radius="9999px"/>
                <div class="admin-toolbar-filters">
                    <SkeletonBox height="30px" width="15rem" radius="0.5rem"/>
                    <SkeletonBox height="30px" width="7rem" radius="0.5rem"/>
                </div>
            </div>
            <PostsTableSkeleton/>
        </div>
    }
}

/// 回收站表格骨架屏（列表加载中使用）。
#[component]
pub fn PostsTrashTableSkeleton() -> impl IntoView {
    view! {
        <PostListSkeleton
            table_class="admin-trash-table"
            rows=6
            head=|| view! {
                <tr>
                    <th class="admin-table-check">
                        <PostSelectionSkeleton/>
                    </th>
                    <th>
                        <SkeletonBox height="0.75rem" width="2.5rem" radius="0.25rem"/>
                    </th>
                    <th>
                        <SkeletonBox height="0.75rem" width="3rem" radius="0.25rem"/>
                    </th>
                    <th class="admin-trash-deleted">
                        <SkeletonBox height="0.75rem" width="3rem" radius="0.25rem"/>
                    </th>
                    <th class="admin-trash-left">
                        <SkeletonBox height="0.75rem" width="3.5rem" radius="0.25rem"/>
                    </th>
                    <th class="admin-trash-actions"></th>
                </tr>
            }
            row=|| view! {
                <tr>
                    <td class="admin-table-check">
                        <PostSelectionSkeleton/>
                    </td>
                    <td class="admin-trash-title">
                        <PostTitleSkeleton/>
                    </td>
                    <td class="admin-trash-status">
                        <SkeletonBox height="0.875rem" width="3.5rem" radius="0.25rem"/>
                    </td>
                    <td class="admin-trash-deleted">
                        <SkeletonBox height="0.875rem" width="5rem" radius="0.25rem"/>
                    </td>
                    <td class="admin-trash-left">
                        <SkeletonBox height="var(--spacing)" width="100%" radius="9999px"/>
                    </td>
                    <td class="admin-trash-actions">
                        <SkeletonBox height="30px" width="5rem" radius="0.375rem" style="--skeleton-margin-left: auto"/>
                    </td>
                </tr>
            }
        />
    }
}

/// 回收站全页骨架屏（AdminLayout 路由级 fallback）。
#[component]
pub fn PostsTrashSkeleton() -> impl IntoView {
    view! {
        <div class="admin-trash" aria-hidden="true">
            <AdminPageHeadSkeleton
                title_width="5rem"
                subtitle_width="20rem"
                actions=|| view! { <SkeletonBox height="34px" width="6rem" radius="0.5rem"/> }
            />
            <PostsTrashTableSkeleton/>
        </div>
    }
}

/// 笔记行骨架（列表加载中使用）。
#[component]
pub fn NoteRowsSkeleton() -> impl IntoView {
    view! {
        <div class="admin-panel admin-notes-list" aria-hidden="true">
            <ul>
                {(0..6)
                    .map(|_| {
                        view! {
                            <li class="admin-notes-row">
                                <SkeletonBox height="30px" width="30px" radius="0.5rem"/>
                                <span class="admin-notes-main">
                                    <SkeletonBox height="1rem" width="calc(3 / 5 * 100%)" radius="0.25rem"/>
                                    <SkeletonBox height="0.75rem" width="calc(2 / 5 * 100%)" radius="0.25rem" style="--skeleton-margin-top: 0.5rem"/>
                                </span>
                                <SkeletonBox height="0.75rem" width="2.5rem" radius="0.25rem"/>
                            </li>
                        }
                    })
                    .collect_view()}
            </ul>
        </div>
    }
}

/// 笔记管理全页骨架屏（AdminLayout 路由级 fallback）。
#[component]
pub fn AdminNotesSkeleton() -> impl IntoView {
    view! {
        <div class="admin-notes" aria-hidden="true">
            <AdminPageHeadSkeleton
                title_width="5rem"
                subtitle_width="16rem"
                actions=|| {
                    view! {
                        <SkeletonBox height="34px" width="6rem" radius="0.5rem"/>
                        <SkeletonBox height="34px" width="6rem" radius="0.5rem"/>
                    }
                }
            />
            <SkeletonBox height="120px" width="100%" radius="20px"/>
            <div class="admin-toolbar admin-notes-toolbar">
                <SkeletonBox height="2rem" width="14rem" radius="9999px"/>
                <div class="admin-toolbar-filters">
                    <SkeletonBox height="30px" width="15rem" radius="0.5rem"/>
                    <SkeletonBox height="30px" width="6rem" radius="0.5rem"/>
                </div>
            </div>
            <NoteRowsSkeleton/>
        </div>
    }
}

/// 加载占位：左栏列表与右栏表单。
#[component]
pub fn NotebooksSkeleton() -> impl IntoView {
    view! {
        <div class="admin-notebooks-grid" aria-hidden="true">
            <div class="admin-panel admin-notebooks-list">
                <div class="admin-notebooks-tabs">
                    <SkeletonBox height="30px" width="100%" radius="0.5rem"/>
                </div>
                {(0..4)
                    .map(|_| {
                        view! {
                            <div class="note-row-skeleton-copy">
                                <SkeletonBox height="1rem" width="calc(3 / 4 * 100%)" radius="0.25rem"/>
                                <SkeletonBox height="0.75rem" width="calc(1 / 3 * 100%)" radius="0.25rem" style="--skeleton-margin-top: 0.375rem"/>
                            </div>
                        }
                    })
                    .collect_view()}
            </div>
            <div class="admin-panel admin-notebook-editor">
                <div class="admin-notebook-fields">
                    <SkeletonBox height="1.25rem" width="6rem" radius="0.25rem"/>
                    <SkeletonBox height="2.25rem" width="100%" radius="0.5rem"/>
                    <SkeletonBox height="4rem" width="100%" radius="0.5rem"/>
                </div>
            </div>
        </div>
    }
}

/// 笔记本管理全页骨架屏（AdminLayout 路由级 fallback）。
#[component]
pub fn AdminNotebooksSkeleton() -> impl IntoView {
    view! {
        <div class="admin-notebooks" aria-hidden="true">
            <AdminPageHeadSkeleton
                title_width="6rem"
                subtitle_width="16rem"
                actions=|| view! { <SkeletonBox height="34px" width="7rem" radius="0.5rem"/> }
            />
            <NotebooksSkeleton/>
        </div>
    }
}

/// 缩略图网格骨架（列表加载中使用）。
#[component]
pub fn AssetsGridSkeleton() -> impl IntoView {
    view! {
        <ul class="asset-grid" aria-hidden="true">
            {(0..12)
                .map(|_| {
                    view! {
                        <li class="asset-tile">
                            <span class="asset-tile-open">
                                <SkeletonBox width="100%" radius="0" style="--skeleton-aspect-ratio: 4/3"/>
                                <span class="asset-tile-text">
                                    <SkeletonBox height="0.875rem" width="calc(3 / 4 * 100%)" radius="0.25rem"/>
                                    <SkeletonBox height="0.75rem" width="calc(1 / 2 * 100%)" radius="0.25rem" style="--skeleton-margin-top: 0.375rem"/>
                                </span>
                            </span>
                        </li>
                    }
                })
                .collect_view()}
        </ul>
    }
}

/// 素材管理全页骨架屏（AdminLayout 路由级 fallback）。
#[component]
pub fn AssetsSkeleton() -> impl IntoView {
    view! {
        <div class="admin-assets" aria-hidden="true">
            <div class="admin-assets-main">
                <AdminPageHeadSkeleton
                    title_width="5rem"
                    subtitle_width="16rem"
                    actions=|| {
                        view! {
                            <SkeletonBox height="34px" width="34px" radius="0.5rem"/>
                            <SkeletonBox height="34px" width="5rem" radius="0.5rem"/>
                        }
                    }
                />
                <div class="admin-toolbar">
                    <SkeletonBox height="2rem" width="16rem" radius="9999px"/>
                    <div class="admin-toolbar-filters">
                        <SkeletonBox height="30px" width="15rem" radius="0.5rem"/>
                        <SkeletonBox height="30px" width="6rem" radius="0.5rem"/>
                    </div>
                </div>
                <AssetsGridSkeleton/>
            </div>
        </div>
    }
}

/// 评论流骨架（列表加载中使用）。
#[component]
pub fn AdminCommentsListSkeleton() -> impl IntoView {
    view! {
        <div class="admin-panel admin-comment-list" aria-hidden="true">
            {(0..5)
                .map(|_| {
                    view! {
                        <div class="admin-comment">
                            <SkeletonBox height="1rem" width="1rem" radius="0.25rem"/>
                            <SkeletonBox height="30px" width="30px" radius="9999px"/>
                            <div class="admin-comment-body">
                                <SkeletonBox height="0.875rem" width="10rem" radius="0.25rem"/>
                                <SkeletonBox height="1rem" width="calc(4 / 5 * 100%)" radius="0.25rem" style="--skeleton-margin-top: 0.625rem"/>
                                <SkeletonBox height="0.75rem" width="12rem" radius="0.25rem" style="--skeleton-margin-top: 0.75rem"/>
                            </div>
                        </div>
                    }
                })
                .collect_view()}
        </div>
    }
}

/// 评论管理全页骨架屏（AdminLayout 路由级 fallback）。
#[component]
pub fn AdminCommentsSkeleton() -> impl IntoView {
    view! {
        <div class="admin-comments" aria-hidden="true">
            <AdminPageHeadSkeleton title_width="5rem" subtitle_width="7rem"/>
            <div class="admin-toolbar">
                <SkeletonBox height="2rem" width="20rem" radius="9999px"/>
            </div>
            <AdminCommentsListSkeleton/>
        </div>
    }
}

/// 友链列表骨架（列表加载中使用）。
#[component]
pub fn FriendsAdminListSkeleton() -> impl IntoView {
    view! {
        <ol class="admin-panel admin-friends-list" aria-hidden="true">
            {(0..5)
                .map(|_| {
                    view! {
                        <li class="admin-friend">
                            <SkeletonBox height="1rem" width="0.75rem" radius="0.25rem"/>
                            <SkeletonBox height="34px" width="34px" radius="10px"/>
                            <div class="admin-friend-text">
                                <SkeletonBox height="1rem" width="8rem" radius="0.25rem"/>
                                <SkeletonBox height="0.75rem" width="10rem" radius="0.25rem" style="--skeleton-margin-top: 0.375rem"/>
                            </div>
                            <SkeletonBox height="0.75rem" width="1.5rem" radius="0.25rem"/>
                        </li>
                    }
                })
                .collect_view()}
        </ol>
    }
}

/// 友链管理全页骨架屏（AdminLayout 路由级 fallback）。
#[component]
pub fn FriendsAdminSkeleton() -> impl IntoView {
    view! {
        <div class="admin-friends" aria-hidden="true">
            <AdminPageHeadSkeleton
                title_width="4rem"
                subtitle_width="20rem"
                actions=|| view! { <SkeletonBox height="34px" width="7rem" radius="0.5rem"/> }
            />
            <div class="admin-friends-grid">
                <div class="admin-friends-list-col">
                    <FriendsAdminListSkeleton/>
                </div>
                <div class="admin-friend-form">
                    <SkeletonBox height="1.25rem" width="5rem" radius="0.25rem"/>
                    <SkeletonBox height="2.25rem" width="100%" radius="0.5rem"/>
                    <SkeletonBox height="2.25rem" width="100%" radius="0.5rem"/>
                    <SkeletonBox height="5rem" width="100%" radius="0.5rem"/>
                </div>
            </div>
        </div>
    }
}

/// 后台 MCP 接入骨架屏组件。
#[component]
pub fn McpSkeleton() -> impl IntoView {
    view! {
        <div class="admin-mcp" aria-hidden="true">
            <AdminPageHeadSkeleton
                title_width="7rem"
                subtitle_width="24rem"
                actions=|| view! { <SkeletonBox height="34px" width="7rem" radius="0.5rem"/> }
            />
            <div class="admin-panel mcp-oneline">
                <SkeletonBox height="1rem" width="6rem" radius="0.25rem"/>
                <SkeletonBox height="3rem" width="100%" radius="0.5rem" style="--skeleton-margin-top: 0.75rem"/>
                <SkeletonBox height="2rem" width="12rem" radius="0.5rem" style="--skeleton-margin-top: 0.75rem"/>
            </div>
            <div class="mcp-tokens">
                <SkeletonBox height="1rem" width="7rem" radius="0.25rem" style="--skeleton-margin-bottom: 0.75rem"/>
                <div class="admin-panel">
                    {(0..3)
                        .map(|_| {
                            view! {
                                <div class="mcp-skeleton-row">
                                    <SkeletonBox height="1rem" width="10rem" radius="0.25rem"/>
                                    <SkeletonBox height="1rem" width="4rem" radius="0.25rem"/>
                                    <SkeletonBox height="1rem" width="6rem" radius="0.25rem"/>
                                </div>
                            }
                        })
                        .collect_view()}
                </div>
            </div>
        </div>
    }
}

/// 后台设置骨架屏组件。
#[component]
pub fn SettingsAdminSkeleton() -> impl IntoView {
    view! {
        <div class="settings-page" aria-hidden="true">
            <div class="settings-layout">
                <div class="settings-nav">
                    {(0..9)
                        .map(|_| view! { <SkeletonBox height="30px" width="100%" radius="7px"/> })
                        .collect_view()}
                </div>
                <div class="settings-main">
                    <AdminPageHeadSkeleton title_width="4rem" subtitle_width="20rem"/>
                    {(0..3)
                        .map(|_| {
                            view! {
                                <div class="settings-slot">
                                    <div class="admin-panel settings-card">
                                        <div class="settings-card-head">
                                            <div>
                                                <SkeletonBox height="1rem" width="5rem" radius="0.25rem"/>
                                                <SkeletonBox height="0.75rem" width="16rem" radius="0.25rem" style="--skeleton-margin-top: 0.5rem"/>
                                            </div>
                                        </div>
                                        <div class="settings-rows">
                                            {(0..2)
                                                .map(|_| {
                                                    view! {
                                                        <div class="settings-row">
                                                            <SkeletonBox height="0.875rem" width="5rem" radius="0.25rem"/>
                                                            <SkeletonBox height="2.25rem" width="100%" radius="0.5rem"/>
                                                        </div>
                                                    }
                                                })
                                                .collect_view()}
                                        </div>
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

/// 后台系统骨架屏组件。
#[component]
pub fn SystemSkeleton() -> impl IntoView {
    view! {
        <div class="admin-system" aria-hidden="true">
            <AdminPageHeadSkeleton title_width="4rem" subtitle_width="20rem"/>
            <SkeletonBox height="2rem" width="24rem" radius="9999px" class="sys-tabs" style="--skeleton-max-width: 100%"/>
            <div class="sys-metrics">
                {(0..8)
                    .map(|_| {
                        view! {
                            <div class="admin-panel sys-metric">
                                <SkeletonBox height="0.75rem" width="4rem" radius="0.25rem"/>
                                <SkeletonBox height="1.5rem" width="6rem" radius="0.25rem" style="--skeleton-margin-top: 0.5rem"/>
                            </div>
                        }
                    })
                    .collect_view()}
            </div>
        </div>
    }
}

/// 后台代码运行器骨架屏组件。
#[component]
pub fn RunnerSkeleton() -> impl IntoView {
    view! {
        <div class="admin-runner" aria-hidden="true">
            <AdminPageHeadSkeleton title_width="7rem" subtitle_width="18rem"/>
            <div class="runner-admin-grid">
                <div>
                    <SkeletonBox height="2rem" width="20rem" radius="9999px" style="--skeleton-margin-bottom: 0.75rem"/>
                    <SkeletonBox height="18rem" width="100%" radius="0.75rem"/>
                </div>
                <div class="admin-panel runner-admin-side">
                    <SkeletonBox height="1rem" width="5rem" radius="0.25rem"/>
                    <SkeletonBox height="5rem" width="100%" radius="0.25rem"/>
                    <SkeletonBox height="6rem" width="100%" radius="0.5rem"/>
                </div>
            </div>
        </div>
    }
}

/// 后台运行日志页骨架屏组件。
#[component]
pub fn LogsSkeleton() -> impl IntoView {
    view! {
        <div class="logs-page" aria-hidden="true">
            <AdminPageHeadSkeleton
                title_width="7rem"
                subtitle_width="16rem"
                class="logs-head"
                actions=|| {
                    view! {
                        <SkeletonBox height="34px" width="6rem" radius="0.5rem"/>
                        <SkeletonBox height="34px" width="6rem" radius="0.5rem"/>
                    }
                }
            />
            <div class="logs-filters">
                <SkeletonBox height="30px" width="18rem" radius="0.5rem"/>
                <SkeletonBox height="30px" width="8rem" radius="0.5rem"/>
                <SkeletonBox height="30px" width="14rem" radius="0.5rem"/>
            </div>
            <div class="admin-panel logs-pane">
                <div class="logs-skeleton">
                    {(0..12)
                        .map(|_| view! { <SkeletonBox height="0.875rem" width="100%" radius="0.25rem"/> })
                        .collect_view()}
                </div>
            </div>
        </div>
    }
}

/// 后台个人资料骨架屏组件。
#[component]
pub fn ProfileSkeleton() -> impl IntoView {
    view! {
        <div class="admin-profile-skeleton" aria-hidden="true">
            {[4, 3]
                .into_iter()
                .map(|rows| {
                    view! {
                        <div class="admin-panel admin-profile-section">
                            <div class="admin-profile-section-head">
                                <SkeletonBox height="1rem" width="5rem" radius="0.25rem"/>
                                <SkeletonBox height="0.75rem" width="16rem" radius="0.25rem" style="--skeleton-margin-top: 0.5rem"/>
                            </div>
                            <div class="admin-profile-rows">
                                {(0..rows)
                                    .map(|_| {
                                        view! {
                                            <div class="admin-profile-row">
                                                <SkeletonBox height="0.875rem" width="4rem" radius="0.25rem"/>
                                                <SkeletonBox height="2.25rem" width="100%" radius="0.5rem"/>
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
    }
}

/// 写文章页骨架屏组件。
#[component]
pub fn WriteSkeleton() -> impl IntoView {
    view! {
        <div class="write-page" aria-hidden="true">
            <div class="write-head">
                <div class="write-head-left">
                    <SkeletonBox height="34px" width="34px" radius="0.5rem"/>
                    <SkeletonBox height="0.875rem" width="10rem" radius="0.25rem"/>
                </div>
                <div class="write-head-actions">
                    <SkeletonBox height="0.875rem" width="6rem" radius="0.25rem" style="--skeleton-margin-right: 0.5rem"/>
                    <SkeletonBox height="34px" width="4rem" radius="0.5rem"/>
                    <SkeletonBox height="34px" width="4rem" radius="0.5rem"/>
                </div>
            </div>
            <div class="write-body">
                <div class="write-main">
                    <div class="write-doc">
                        <SkeletonBox height="2.5rem" width="calc(4 / 5 * 100%)" radius="0.375rem"/>
                        <SkeletonBox height="0.875rem" width="16rem" radius="0.25rem" style="--skeleton-margin-top: 1rem"/>
                        <div class="write-rule"></div>
                        <div class="space-y-3">
                            <SkeletonBox height="1rem" width="100%" radius="0.25rem"/>
                            <SkeletonBox height="1rem" width="calc(11 / 12 * 100%)" radius="0.25rem"/>
                            <SkeletonBox height="1rem" width="calc(4 / 5 * 100%)" radius="0.25rem"/>
                            <SkeletonBox height="1rem" width="100%" radius="0.25rem" style="--skeleton-margin-top: 1.5rem"/>
                            <SkeletonBox height="1rem" width="calc(3 / 4 * 100%)" radius="0.25rem"/>
                        </div>
                    </div>
                </div>
                <div class="write-drawer-slot write-skeleton-drawer">
                    <div class="write-drawer">
                        <SkeletonBox height="1rem" width="5rem" radius="0.25rem"/>
                        {(0..3)
                            .map(|_| {
                                view! {
                                    <div>
                                        <SkeletonBox height="0.75rem" width="4rem" radius="0.25rem" style="--skeleton-margin-bottom: 0.5rem"/>
                                        <SkeletonBox height="2.25rem" width="100%" radius="0.5rem"/>
                                    </div>
                                }
                            })
                            .collect_view()}
                        <SkeletonBox width="100%" radius="10px" style="--skeleton-aspect-ratio: 21/9"/>
                    </div>
                </div>
            </div>
        </div>
    }
}

/// 草稿/文章预览页骨架屏组件。
///
/// 结构（与真实页面逐段对应）：预览横幅 + 与 [`PostDetailSkeleton`] 共享的正文
/// （面包屑/标题/摘要/元信息/封面图/正文(多段)/页脚占位，见 [`PostDetailBody`]）。
///
/// [`PostDetailSkeleton`]: crate::components::skeletons::public::PostDetailSkeleton
#[component]
pub fn PostPreviewSkeleton() -> impl IntoView {
    // 结构与 preview.rs 一致：post-preview > 预览条 + preview-frame(max-width 680) > article。
    // 之前骨架直接把 article 铺满后台主画布，比真实正文宽得多，加载完成时宽度突变。
    // 登录校验期的后台布局用 flex 包裹骨架。预览骨架显式占满可用宽度。
    view! {
        <div class="post-preview post-preview-skeleton">
            // 预览条占位：与 preview.rs 的浮起预览条同位置、同高度。
            <div class="preview-bar-slot">
                <SkeletonBox height="2.75rem" width="34rem" radius="0.75rem" style="--skeleton-max-width: 100%"/>
            </div>

            <div class="preview-frame">
                <article class="post-single">
                    <PostDetailBody/>
                </article>
            </div>
        </div>
    }
}

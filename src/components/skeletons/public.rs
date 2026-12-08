//! 公开页面与评论区加载占位。

use super::atoms::SkeletonBox;
use leptos::prelude::*;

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

/// 预览页的正文骨架屏。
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

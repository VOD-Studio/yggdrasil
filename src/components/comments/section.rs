//! 供组件图鉴使用的评论区和交互上下文。

use std::future::Future;
use std::pin::Pin;

use leptos::prelude::*;

use crate::components::comments::form::CommentForm;
use crate::components::comments::list::CommentList;
use crate::components::mascot::Mascot;
use crate::components::skeletons::delayed_skeleton::DelayedSkeleton;
use crate::components::skeletons::public::CommentListSkeleton;
use crate::models::comment::PublicComment;
use crate::models::user::PublicUser;
use crate::utils::comment_storage::PendingComment;

/// 评论上下文，供评论相关组件共享状态。
///
/// 字段：
/// - `active_reply`：当前正在回复的评论 ID
/// - `refresh_trigger`：刷新触发信号，切换时触发评论列表重新加载
/// - `pending_comments`：本地存储的待审核评论
/// - `current_user`：当前登录用户（`None` 为匿名访客）；登录后评论表单
///   显示身份行、免作者信息字段，评论直发免审核
#[derive(Clone, Copy)]
pub struct CommentContext {
    /// 当前正在回复的评论 ID。
    pub active_reply: RwSignal<Option<i64>>,
    /// 刷新触发信号，切换时触发评论列表重新加载。
    pub refresh_trigger: RwSignal<bool>,
    /// 本地存储的待审核评论。
    pub pending_comments: RwSignal<Vec<PendingComment>>,
    /// 当前登录用户；`None` 表示匿名（或尚未完成探测）。
    pub current_user: RwSignal<Option<PublicUser>>,
    /// 提交图鉴评论并返回对应提示。
    pub submit: Callback<CommentSubmission, CommentSubmitFuture>,
    /// 是否允许评论插图上传；关闭时隐藏上传按钮，编辑器不接管粘贴/拖放上传。
    pub image_upload: bool,
    /// DOM ID 前缀，区分同页多个评论区的表单。
    pub id_scope: &'static str,
}

/// 表单交给 `CommentContext::submit` 的评论内容。
pub struct CommentSubmission {
    pub post_id: i32,
    pub parent_id: Option<i64>,
    /// 匿名访客；登录用户的身份由服务端从会话推导。
    pub anonymous: bool,
    pub author_name: String,
    pub author_email: String,
    pub author_url: String,
    pub content_md: String,
    pub honeypot: String,
}

/// 评论提交结果：Ok 为成功提示，Err 为失败提示。
pub type CommentSubmitFuture = Pin<Box<dyn Future<Output = Result<String, String>>>>;

/// 列表区的展示状态（只在状态切换时重建对应分支）。
#[derive(Clone, Copy, PartialEq)]
enum ListState {
    /// 加载中：骨架屏。
    Loading,
    /// 加载失败：错误提示。
    Failed,
    /// 已加载但无任何评论。
    Empty,
    /// 已加载且有评论（含本地待审核）。
    List,
}

/// 图鉴的评论区展示；交互数据由预览提供。
#[component]
pub(crate) fn CommentSectionContent(
    post_id: i32,
    #[prop(into)] comments: Signal<Option<Vec<PublicComment>>>,
    #[prop(into)] approved_count: Signal<Option<i64>>,
    #[prop(into)] failed: Signal<bool>,
) -> impl IntoView {
    let ctx = expect_context::<CommentContext>();
    let pending = ctx.pending_comments;
    let total_count = move || {
        approved_count
            .get()
            .map(|count| count + pending.with(|list| list.len()) as i64)
    };

    let list_state =
        Memo::new(
            move |_| match comments.with(|list| list.as_ref().map(|list| list.is_empty())) {
                Some(true) if pending.with(|list| list.is_empty()) => ListState::Empty,
                Some(_) => ListState::List,
                None if failed.get() => ListState::Failed,
                None => ListState::Loading,
            },
        );
    let approved = Signal::derive(move || comments.get().unwrap_or_default());

    view! {
        <section class="comment-section" aria-labelledby="comments-title">
            <div class="comment-section-head">
                <h2 id="comments-title">
                    "评论"
                    {move || {
                        total_count()
                            .map(|count| {
                                view! { <span class="comment-count tabular-nums">{count}</span> }
                            })
                    }}
                </h2>
                <span class="comment-order">"按时间排序"</span>
            </div>

            // 真实的评论输入表单始终立即可见且可交互，避免 CLS
            <CommentForm post_id=post_id parent_id=None parent_indent=None/>

            // 根据数据状态渲染列表区、错误提示或骨架屏
            {move || match list_state.get() {
                ListState::Empty => {
                    view! {
                        <p class="comment-empty has-mascot">
                            {Mascot::Hearts.img("mascot comment-empty-mascot")}
                            "还没有评论，来写下第一条吧。"
                        </p>
                    }
                        .into_any()
                }
                ListState::List => {
                    view! { <CommentList comments=approved pending=pending post_id=post_id/> }
                        .into_any()
                }
                ListState::Failed => {
                    view! {
                        <p class="comment-empty is-error" role="alert">
                            "评论暂时没能加载，刷新页面再试一次。"
                        </p>
                    }
                        .into_any()
                }
                ListState::Loading => {
                    view! {
                        <DelayedSkeleton>
                            <CommentListSkeleton/>
                        </DelayedSkeleton>
                    }
                        .into_any()
                }
            }}
        </section>
    }
}

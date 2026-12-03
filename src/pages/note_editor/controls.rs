use super::state::SaveStatus;
use crate::components::ui::{button_class, ButtonSize, ButtonVariant, Icon, IconName};
use leptos::prelude::*;

pub(crate) const NOTE_RECOVERY_DESCRIPTION: &str =
    "恢复只修改工作稿，不会发布；若服务端已有新版本，请先核对内容。选择之前编辑器暂停输入。";

/// 文章与笔记编辑器共用的本地恢复提示。
#[component]
pub(crate) fn DraftRecoveryBanner<T: Clone + Send + Sync + 'static>(
    recovery: RwSignal<Option<T>>,
    description: &'static str,
    restore_label: &'static str,
    #[prop(into)] on_restore: Callback<T>,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    move || {
        recovery.get().map(|local| {
            view! {
                <div class="write-banner" role="alert">
                    <Icon name=IconName::RotateCcwClock size=18/>
                    <div>
                        <p class="write-banner-title">"这个标签页留有未保存的内容"</p>
                        <p>{description}</p>
                        <div class="write-banner-actions">
                            <button
                                class=button_class(ButtonVariant::Primary, ButtonSize::Sm)
                                type="button"
                                disabled=move || disabled.get()
                                on:click=move |_| {
                                    on_restore.run(local.clone());
                                    recovery.set(None);
                                }
                            >
                                {restore_label}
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
    }
}

/// 显示笔记保存状态，失败时提供原位重试。
#[component]
pub(crate) fn NoteSaveStatus(
    status: Memo<SaveStatus>,
    error: Memo<String>,
    #[prop(into)] retry: Callback<()>,
) -> impl IntoView {
    let failed = Memo::new(move |_| status.get() == SaveStatus::Failed);
    move || {
        if failed.get() {
            view! {
                <button
                    class="write-status"
                    type="button"
                    data-tone=move || status.get().tone()
                    data-state=move || status.get().key()
                    title=move || error.get()
                    on:click=move |_| retry.run(())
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
                    <span role="status" aria-live="polite">{move || status.get().label()}</span>
                </span>
            }
            .into_any()
        }
    }
}

use crate::components::ui::{button_class, ButtonSize, ButtonVariant, IconButton, IconName};
use leptos::prelude::*;

/// 已选条目计数、批量操作与取消选择。
#[component]
pub(super) fn AdminBatchBar(
    #[prop(into)] count: Signal<String>,
    #[prop(into)] on_clear: Callback<()>,
    children: Children,
) -> impl IntoView {
    view! {
        <div class="batch-bar" role="toolbar" aria-label="批量操作">
            <span class="batch-bar-count">{move || count.get()}</span>
            {children()}
            <span class="batch-bar-sep" aria-hidden="true"></span>
            <IconButton
                icon=IconName::X
                label="取消选择"
                size=ButtonSize::Sm
                onclick=move |_| on_clear.run(())
            />
        </div>
    }
}

#[component]
pub(super) fn BatchAction(
    label: &'static str,
    #[prop(into)] busy: Signal<bool>,
    #[prop(optional)] danger: bool,
    #[prop(into)] run: Callback<()>,
) -> impl IntoView {
    let base = button_class(ButtonVariant::Ghost, ButtonSize::Sm);
    let class = if danger {
        format!("{base} batch-bar-danger")
    } else {
        base.to_string()
    };
    view! {
        <button class=class type="button" disabled=move || busy.get() on:click=move |_| run.run(())>
            {label}
        </button>
    }
}

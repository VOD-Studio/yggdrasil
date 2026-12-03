use crate::components::ui::{Icon, IconName};
use crate::utils::time::sleep_ms;
use leptos::ev::KeyboardEvent;
use leptos::prelude::*;
use leptos::task::spawn_local;

const SEARCH_DEBOUNCE_MS: u32 = 300;

/// 后台筛选框：停顿后提交，回车立即提交，Escape 清空。
#[component]
pub(super) fn AdminSearchInput(
    input: RwSignal<String>,
    placeholder: &'static str,
    #[prop(into)] on_submit: Callback<()>,
    #[prop(optional)] render_initial_value: bool,
) -> impl IntoView {
    let generation = StoredValue::new(0_u64);
    let advance = move || generation.update_value(|value| *value = value.wrapping_add(1));
    let commit = move || {
        advance();
        on_submit.run(());
    };

    view! {
        <label class="field field-sm admin-filter-search">
            <Icon name=IconName::Search size=14/>
            <span class="sr-only">{placeholder}</span>
            <input
                type="search"
                placeholder=placeholder
                value=render_initial_value.then(|| input.get_untracked())
                prop:value=move || input.get()
                on:input=move |event| {
                    input.set(event_target_value(&event));
                    advance();
                    let ticket = generation.get_value();
                    spawn_local(async move {
                        sleep_ms(SEARCH_DEBOUNCE_MS).await;
                        if generation.try_get_value() == Some(ticket) {
                            on_submit.run(());
                        }
                    });
                }
                on:keydown=move |event: KeyboardEvent| {
                    let key = event.key();
                    if key == "Enter" && !event.is_composing() {
                        commit();
                    } else if key == "Escape" && input.with_untracked(|value| !value.is_empty()) {
                        event.prevent_default();
                        input.set(String::new());
                        commit();
                    }
                }
            />
        </label>
    }
}

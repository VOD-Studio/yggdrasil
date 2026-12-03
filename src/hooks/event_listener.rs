use leptos::{ev::EventDescriptor, prelude::*, wasm_bindgen::JsCast};

/// 在 `active` 为真时监听窗口事件。Effect 重新运行或组件卸载时移除监听。
pub fn use_window_listener<E>(
    event: E,
    active: impl Fn() -> bool + 'static,
    handler: impl Fn(E::EventType) + Copy + 'static,
) where
    E: EventDescriptor + Copy + 'static,
    E::EventType: JsCast,
{
    Effect::new(move |_| {
        if active() {
            let listener = window_event_listener(event, handler);
            on_cleanup(move || listener.remove());
        }
    });
}

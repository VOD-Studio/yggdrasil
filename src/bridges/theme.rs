//! CodeMirror 与 xterm 共用的主题同步。

use crate::theme::ResolvedTheme;
use leptos::prelude::*;

pub(crate) fn theme_name(theme: ResolvedTheme) -> &'static str {
    match theme {
        ResolvedTheme::Dark => "dark",
        ResolvedTheme::Light => "light",
    }
}

/// 运行器由 JS 事件在主题过渡的新快照之前同步换肤，期间跳过 Rust 侧的更新。
pub(crate) fn use_instance_theme<T: 'static>(
    resolved: Memo<ResolvedTheme>,
    slot: StoredValue<Option<T>, LocalStorage>,
    skip_during_transition: bool,
    set_theme: impl Fn(&T, &str) + 'static,
) {
    Effect::new(move |_| {
        let theme = theme_name(resolved.get());
        if !skip_during_transition || !crate::utils::js::is_theme_transitioning() {
            slot.with_value(|handle| {
                if let Some(handle) = handle {
                    set_theme(handle, theme);
                }
            });
        }
    });
}

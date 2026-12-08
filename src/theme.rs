//! 首屏主题脚本与分段控件的初始样式。

pub(crate) const THEME_PRELOAD_SCRIPT: &str = r#"
(function() {
    var theme = 'system';
    try {
        var saved = localStorage.getItem('yggdrasil-theme');
        if (saved === 'dark' || saved === 'light') theme = saved;
    } catch (e) {}
    document.documentElement.setAttribute('data-theme-mode', theme);
    document.documentElement.classList.toggle('dark',
        theme === 'dark' || (theme === 'system' && window.matchMedia('(prefers-color-scheme: dark)').matches));
})();
"#;

// 主题分段控件的首屏选中态是必需样式，随 SSR 输出：由预载脚本写入的
// data-theme-mode 决定，无需等待交互脚本，也不受外部 CSS 旧缓存影响。它不进 layer，
// 优先级高于 ui.css 里「未测量时当前项浮起」的兜底规则：先取消 SSR 默认选中项
// （System）的浮起，再按 data-theme-mode 浮起对应位置的按钮。
// 按钮顺序与模板中的三个按钮一致：1 浅色、2 深色、3 跟随系统。
pub(crate) const THEME_SEGMENT_STYLE: &str = r#"
.theme-seg .segmented:not([data-ready]) > .segmented-item[data-active] {
    background-color: transparent; box-shadow: none; color: var(--color-fg-2); font-weight: 400;
}
html[data-theme-mode="light"] .theme-seg .segmented:not([data-ready]) > button:nth-of-type(1),
html[data-theme-mode="dark"] .theme-seg .segmented:not([data-ready]) > button:nth-of-type(2),
html[data-theme-mode="system"] .theme-seg .segmented:not([data-ready]) > button:nth-of-type(3),
html:not([data-theme-mode]) .theme-seg .segmented:not([data-ready]) > button:nth-of-type(3) {
    background-color: var(--color-surface-2); color: var(--color-fg); font-weight: 500;
    box-shadow: 0 0 0 var(--hairline) var(--color-hairline), var(--shadow-sm);
}
html.dark[data-theme-mode="light"] .theme-seg .segmented:not([data-ready]) > button:nth-of-type(1),
html.dark[data-theme-mode="dark"] .theme-seg .segmented:not([data-ready]) > button:nth-of-type(2),
html.dark[data-theme-mode="system"] .theme-seg .segmented:not([data-ready]) > button:nth-of-type(3),
html.dark:not([data-theme-mode]) .theme-seg .segmented:not([data-ready]) > button:nth-of-type(3) {
    background-color: var(--color-surface-3);
}
"#;

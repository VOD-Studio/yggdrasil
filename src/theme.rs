//! 首屏主题脚本与分段控件的初始样式。

pub(crate) const THEME_PRELOAD_SCRIPT: &str = r#"(function(){var t='system';try{var s=localStorage.getItem('yggdrasil-theme');if(s==='dark'||s==='light')t=s;}catch(e){}var r=document.documentElement;r.setAttribute('data-theme-mode',t);r.classList.toggle('dark',t==='dark'||(t==='system'&&window.matchMedia('(prefers-color-scheme: dark)').matches));})();"#;

// 首屏按预载脚本恢复的偏好画选中底色，不等交互脚本。仅覆盖服务端默认项的
// 底色和阴影，图标沿用分段控件的明暗和字重，避免滑块接管时再闪一次。
pub(crate) const THEME_SEGMENT_STYLE: &str = r#"
.theme-seg .segmented:not([data-ready])>.segmented-item[data-active]{background-color:transparent;box-shadow:none}
html.dark .theme-seg{--theme-selected-bg:var(--color-surface-3)}
html[data-theme-mode="light"] .theme-seg .segmented:not([data-ready])>[data-theme-choice="light"],
html[data-theme-mode="dark"] .theme-seg .segmented:not([data-ready])>[data-theme-choice="dark"],
html[data-theme-mode="system"] .theme-seg .segmented:not([data-ready])>[data-theme-choice="system"],
html:not([data-theme-mode]) .theme-seg .segmented:not([data-ready])>[data-theme-choice="system"]{background-color:var(--theme-selected-bg,var(--color-surface-2));color:var(--color-fg);opacity:1;font-weight:500;box-shadow:0 0 0 var(--hairline) var(--color-hairline),var(--shadow-sm)}
"#;

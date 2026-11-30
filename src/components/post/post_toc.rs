//! 文章目录组件
//!
//! 同一个 `nav.toc-sidebar` 在两种宽度下换形态（CSS 媒体查询，断点 1100px）：
//! - 宽屏且位于 `.post-layout` 内：正文右侧吸顶目录，当前小节以 Clay 圆点标示，
//!   列表两端滚动渐隐，底部显示「已读 N%」与进度条。
//! - 窄屏或其他容器：底部悬浮条「目录 · 当前小节 · 百分比」，点开后目录浮起
//!   （767px 以下为底部抽屉），选中小节后收起。手机上页头下方另有 2px 阅读进度线。
//!
//! 两形态共用服务端生成的 `toc_html`（嵌套 `<ul><li><a href="#id">`），只保留一份
//! 列表，scroll-spy 只需维护一处激活态。交互全部由 yggdrasil-enhance 的
//! `__initTocSidebar` 接管：scroll-spy、当前小节名、阅读进度，以及悬浮条开合（根上的
//! `is-open`、悬浮条的 `aria-expanded`、焦点移入与归还）。本组件只输出静态结构，水合
//! 不改写这些属性，所以 SSR 直达时增强脚本在水合前就能接管，水合前后状态一致。
//! 锚点点击由 `initAnchorClick` 平滑滚动。

use leptos::prelude::*;

#[cfg(target_arch = "wasm32")]
use crate::bridges::globals;
use crate::components::enhance_assets::EnhanceScript;
use crate::components::ui::{Icon, IconName};

/// 正式页面目录的默认 id；图鉴预览传入各自的局部 id。
const DEFAULT_NAV_ID: &str = "post-toc";

/// 文章目录（Table of Contents）组件。
///
/// Props：
/// - `toc_html`：服务端生成的目录 HTML 字符串
/// - `title`：目录标题，默认「目录」
/// - `nav_id`、`content_id`、`scroll_id`：可选的图鉴局部作用域（省略即不传，
///   不要传 `Some(..)`）；正式文章使用默认的页面目录和窗口滚动。
///
/// 组件函数体只运行一次：切文章时由调用方按 slug 重建本组件。重建后 nav 是新节点，
/// `__initTocSidebar` 先 dispose 上一次的 observer、监听与激活态再重新接管；
/// 同一个 nav 的重复调用直接返回。
#[component]
pub fn PostToc(
    #[prop(into)] toc_html: String,
    #[prop(default = "目录")] title: &'static str,
    #[prop(optional)] nav_id: Option<&'static str>,
    #[prop(optional)] content_id: Option<&'static str>,
    #[prop(optional)] scroll_id: Option<&'static str>,
) -> impl IntoView {
    let id = nav_id.unwrap_or(DEFAULT_NAV_ID);
    let pill_id = format!("{id}-pill");

    // 挂载后接管目录（yggdrasil-enhance.js）。SSR 直达时增强脚本已先接管同一个 nav，
    // 这次调用直接返回；SPA 进入时由这里初始化。
    #[cfg(target_arch = "wasm32")]
    Effect::new(move |_| {
        if let (Some(nav_id), Some(content_id), Some(scroll_id)) = (nav_id, content_id, scroll_id) {
            globals::init_toc_sidebar(
                Some(&format!("#{nav_id}")),
                Some(&format!("#{content_id}")),
                Some(&format!("#{scroll_id}")),
            );
        } else {
            globals::init_toc_sidebar(None, None, None);
        }
    });
    #[cfg(not(target_arch = "wasm32"))]
    let _ = (content_id, scroll_id);

    #[cfg(target_arch = "wasm32")]
    on_cleanup(move || {
        globals::dispose_toc_sidebar(nav_id.map(|nav_id| format!("#{nav_id}")).as_deref());
    });

    // `class` 与 `aria-expanded` 只写静态初值：打开后由增强脚本改写，Leptos 不再接管。
    view! {
        // P5 §8.2：目录增强在 yggdrasil-enhance.js，按需注入。SSR 直达烤进 head 带 defer，
        // 先于 hydration；SPA 首跳由增强调用队列兜底。
        <EnhanceScript/>

        <div class="post-toc" data-toc-root="true">
            <div class="toc-progress-line" aria-hidden="true"></div>
            <button id=pill_id class="toc-pill" type="button" aria-expanded="false" aria-controls=id>
                <svg class="toc-pill-ring" viewBox="0 0 22 22" aria-hidden="true">
                    <circle cx="11" cy="11" r="8.5"></circle>
                    <circle class="toc-pill-ring-value" cx="11" cy="11" r="8.5" pathLength="100"></circle>
                </svg>
                <span class="toc-pill-label">
                    <span class="toc-pill-title">{title}</span>
                    <span class="toc-pill-current" data-toc-current="true"></span>
                </span>
                <span class="toc-pill-percent tabular-nums" data-toc-percent="true"></span>
            </button>
            <div class="toc-scrim" aria-hidden="true"></div>
            <nav id=id class="toc-sidebar" aria-label=title tabindex="-1">
                <div class="toc-sidebar-head">
                    <span class="toc-sidebar-title">{title}</span>
                    <button
                        class="toc-sidebar-close btn btn-xs btn-icon btn-ghost"
                        type="button"
                        aria-label="关闭目录"
                    >
                        <Icon name=IconName::X size=16/>
                    </button>
                </div>
                <div class="toc-sidebar-body scroll-fade-y" inner_html=toc_html></div>
                <div class="toc-sidebar-progress">
                    <div class="toc-sidebar-progress-text">
                        <span>"已读"</span>
                        <span class="tabular-nums" data-toc-percent="true"></span>
                    </div>
                    <div class="toc-sidebar-progress-track" aria-hidden="true">
                        <div class="toc-sidebar-progress-bar"></div>
                    </div>
                </div>
            </nav>
        </div>
    }
}

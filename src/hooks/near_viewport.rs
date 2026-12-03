//! 元素接近视口的单向可见性激活。

use leptos::prelude::*;

/// 观察指定 id 的元素是否进入「视口 + 提前量」范围；一旦相交就把返回的信号置为
/// `true` 并停止观察（单向激活，滚出视口不回退——调用方负责激活后的资源生命周期）。
///
/// - 服务端永远返回 `false`：服务端不装观察器，水合首帧与 SSR 输出一致，
///   可见性判断只在水合之后的 `Effect` 里生效。
/// - 浏览器不支持 IntersectionObserver 时保持 `false`：调用方必须提供交互式激活
///   兜底（点击/按钮），不能让目标永远无法激活。
/// - 提前量由 `root_margin` 控制，默认约一个视口高度；调用方按移动端体验调整。
///
/// 卸载安全：观察器与回调存放在 `StoredValue::new_local` 里，`on_cleanup` 断开连接；
/// 回调触发的信号写入经 `try_set`，组件卸载后的迟到回调不会写已释放的信号。
///
/// 约束：观察器只在首次 `Effect` 运行时按 `target_id` 查找元素并挂接，`target_id`
/// 变化不会重连。调用方必须保证 id 在组件实例存续期内稳定，且目标元素在水合完成时
/// 已在 DOM 中（当前 CodeRunner/post 容器均以确定性索引派生 id 且内容变化经
/// keyed 重建实例）。
pub fn use_near_viewport(target_id: String, root_margin: &'static str) -> ReadSignal<bool> {
    let visible = RwSignal::new(false);
    #[cfg(target_arch = "wasm32")]
    observe_visibility(visible, root_margin, false, move || {
        web_sys::window()?.document()?.get_element_by_id(&target_id)
    });
    #[cfg(not(target_arch = "wasm32"))]
    let _ = (target_id, root_margin);
    visible.read_only()
}

/// 目标可用后挂接一次观察器；交互提前激活或卸载时断开观察。
#[cfg(target_arch = "wasm32")]
pub(crate) fn observe_visibility(
    visible: RwSignal<bool>,
    root_margin: &'static str,
    activate_if_unsupported: bool,
    target: impl Fn() -> Option<web_sys::Element> + 'static,
) {
    use wasm_bindgen::{closure::Closure, JsCast};

    type Watch = (
        web_sys::IntersectionObserver,
        Closure<dyn FnMut(js_sys::Array, web_sys::IntersectionObserver)>,
    );
    let watcher = StoredValue::new_local(None::<Watch>);
    let disconnect = move || {
        if let Some(Some((observer, _callback))) = watcher.try_update_value(Option::take) {
            observer.disconnect();
        }
    };
    on_cleanup(disconnect);
    Effect::new(move |_| {
        if visible.get() {
            disconnect();
            return;
        }
        if watcher.with_value(Option::is_some) {
            return;
        }
        let Some(target) = target() else {
            return;
        };
        let callback = Closure::new(
            move |entries: js_sys::Array, observer: web_sys::IntersectionObserver| {
                if entries.iter().any(|entry| {
                    entry
                        .dyn_into::<web_sys::IntersectionObserverEntry>()
                        .is_ok_and(|entry| entry.is_intersecting())
                }) {
                    observer.disconnect();
                    let _ = visible.try_set(true);
                }
            },
        );
        let init = web_sys::IntersectionObserverInit::new();
        init.set_root_margin(root_margin);
        match web_sys::IntersectionObserver::new_with_options(
            callback.as_ref().unchecked_ref(),
            &init,
        ) {
            Ok(observer) => {
                observer.observe(&target);
                watcher.set_value(Some((observer, callback)));
            }
            Err(_) if activate_if_unsupported => {
                visible.set(true);
            }
            Err(_) => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use leptos::reactive::owner::Owner;

    #[test]
    fn server_side_never_activates() {
        Owner::new().with(|| {
            let visible = use_near_viewport("target".to_string(), "0px 0px 100% 0px");
            assert!(!visible.get_untracked());
        });
    }
}

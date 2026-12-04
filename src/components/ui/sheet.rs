//! 抽屉：手机上的导航与目录面板。底部抽屉是原生 popover，样式见 shell.css 的 `.sheet`，
//! 浏览器端行为见 yggdrasil-core 的 `sheet.ts`；左侧抽屉（后台导航）见 admin.css 的
//! `.side-sheet`。
use leptos::{context::Provider, prelude::*};

/// 关闭动画时长（ms），与 shell.css 的抽屉关闭过渡、admin.css 的 `side-sheet-out` 一致。
const SHEET_EXIT_MS: u32 = 200;
/// 拖拽死区：手指移动超过 4px 才开始跟手，避免轻点误拖。
const DRAG_DEAD_ZONE: f64 = 4.0;

/// 左侧抽屉向左拖过该距离松手即关闭。
const SIDE_CLOSE_DISTANCE: f64 = 80.0;

/// 抽屉内容用来关闭抽屉（带退出动画、焦点还给触发按钮）。
#[derive(Clone, Copy)]
pub struct SheetClose(Callback<()>);

impl SheetClose {
    pub fn close(&self) {
        self.0.run(());
    }
}

/// 在 [`BottomSheet`] / [`SideSheet`] 的子组件里取得关闭句柄。
pub fn use_sheet_close() -> SheetClose {
    expect_context::<SheetClose>()
}

/// 左侧抽屉的开合生命周期，返回 `(closing, close)`：
///
/// - `open` 翻转时锁定 / 解除页面滚动，打开时按 `focus_targets` 顺序聚焦第一个匹配项；
/// - 卸载时解除滚动锁（例如抽屉打开时跳到别的页面）；
/// - `close`：播放退出动画（[`SHEET_EXIT_MS`]）后真正关闭，焦点立即还给 `trigger_id`；
///   `on_close_start` 在动画开始前调用（清掉进行中的拖拽），`on_closed` 在关闭后调用（复位位移）；
/// - 通过 context 提供 [`SheetClose`] 给抽屉内容。
fn use_sheet_lifecycle(
    open: RwSignal<bool>,
    trigger_id: String,
    focus_targets: Vec<String>,
    on_close_start: impl Fn() + Send + Sync + 'static,
    on_closed: impl Fn() + Send + Sync + 'static,
) -> (RwSignal<bool>, Callback<()>) {
    let closing = RwSignal::new(false);
    let was_open = RwSignal::new(false);

    Effect::new(move |_| {
        let is_open = open.get();
        if is_open == was_open.get_untracked() {
            return;
        }
        was_open.set(is_open);
        lock_page_scroll(is_open);
        if is_open {
            focus_selectors(&focus_targets);
        }
    });
    // 卸载时（例如抽屉打开时跳到别的页面）解除滚动锁。
    on_cleanup(move || lock_page_scroll(false));

    let on_closed = std::sync::Arc::new(on_closed);
    let close = Callback::new(move |()| {
        if !open.get_untracked() || closing.get_untracked() {
            return;
        }
        closing.set(true);
        on_close_start();
        focus_selectors(&[format!("#{trigger_id}")]);
        let on_closed = on_closed.clone();
        leptos::task::spawn_local(async move {
            crate::utils::time::sleep_ms(SHEET_EXIT_MS).await;
            let _ = open.try_set(false);
            let _ = closing.try_set(false);
            on_closed();
        });
    });
    provide_context(SheetClose(close));
    (closing, close)
}

/// 底部抽屉（原生 popover）。
///
/// 抽屉随 SSR 输出、默认隐藏；触发按钮写 `popovertarget=<id>`，水合前点按也能打开。
/// 开合状态只在 DOM 上（`:popover-open`），Leptos 不接管：点遮罩与 Esc 由浏览器关闭，
/// 关闭后焦点由浏览器还给触发按钮；打开时聚焦当前项（没有时第一个链接或按钮）、点按或
/// 向下拖过 80px 把手关闭、选中抽屉里的链接后收起，由 yggdrasil-core 的 `sheet.ts` 负责；
/// heavy 弹簧进场、200ms 滑出与页面滚动锁写在 shell.css。子组件用 [`use_sheet_close`] 关闭。
///
/// Props：
/// - `id` / `label`：面板 id 与无障碍名称
/// - `open`（可选）：开合状态的镜像，给要在代码里开合或按开合渲染内容的调用方。打开时
///   立即为真，关闭后等滑出动画结束才置回假；写入会同步到抽屉。
/// - `children`：抽屉内容，随抽屉一起渲染，关闭时保留。只该在打开期间存在的内容
///   （含固定 id、挂载即取数的面板）由调用方按 `open` 切换。
#[component]
pub fn BottomSheet(
    #[prop(into)] id: String,
    #[prop(into)] label: String,
    #[prop(optional)] open: Option<RwSignal<bool>>,
    children: Children,
) -> impl IntoView {
    let panel = NodeRef::<leptos::html::Div>::new();
    // 关闭句柄只通过 Provider 传给抽屉内容，避免同级面板误取。
    let close = SheetClose(Callback::new(move |()| {
        #[cfg(target_arch = "wasm32")]
        if let Some(el) = panel.try_get_untracked().flatten() {
            set_popover_open(&el, false);
        }
    }));

    // 镜像的写入同步到抽屉。首次以 DOM 为准：水合前可能已被 popovertarget 打开。
    #[cfg(target_arch = "wasm32")]
    if let Some(open) = open {
        let adopted = StoredValue::new(false);
        Effect::new(move |_| {
            let want = open.get();
            let Some(el) = panel.get() else { return };
            let shown = popover_open(&el);
            if !adopted.get_value() {
                adopted.set_value(true);
                if shown != want {
                    open.set(shown);
                    return;
                }
            }
            set_popover_open(&el, want);
        });
    }

    // 抽屉的开合同步回镜像；关闭等滑出动画结束再置回，内容不会在动画中途消失。
    // toggle 事件与延时都可能晚于组件卸载（例如关上设置后立刻退出编辑），一律用 try_*。
    let on_toggle = move |_| {
        #[cfg(target_arch = "wasm32")]
        if let (Some(open), Some(el)) = (open, panel.try_get_untracked().flatten()) {
            if popover_open(&el) {
                let _ = open.try_set(true);
            } else {
                leptos::task::spawn_local(async move {
                    crate::utils::time::sleep_ms(SHEET_EXIT_MS).await;
                    let closed = panel
                        .try_get_untracked()
                        .flatten()
                        .is_some_and(|el| !popover_open(&el));
                    if closed {
                        let _ = open.try_set(false);
                    }
                });
            }
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    let _ = open;

    view! {
        <div
            node_ref=panel
            id=id
            class="sheet"
            popover="auto"
            role="dialog"
            aria-modal="true"
            aria-label=label
            on:toggle=on_toggle
        >
            <button class="sheet-handle" type="button" aria-label="向下拖动或点按关闭"></button>
            <div class="sheet-body">
                <Provider value=close>{children()}</Provider>
            </div>
        </div>
    }
}

/// 抽屉当前是否打开。
#[cfg(target_arch = "wasm32")]
fn popover_open(el: &web_sys::HtmlElement) -> bool {
    el.matches(":popover-open").unwrap_or(false)
}

/// 打开或关闭抽屉；已在目标状态时不动（不支持 popover 的浏览器调用失败，忽略）。
#[cfg(target_arch = "wasm32")]
fn set_popover_open(el: &web_sys::HtmlElement, open: bool) {
    if popover_open(el) != open {
        let _ = if open {
            el.show_popover()
        } else {
            el.hide_popover()
        };
    }
}

/// 左侧抽屉的拖拽位移（≤ 0）：只认向左、且水平位移大于竖直位移的拖动（竖直方向留给
/// 抽屉内滚动），并减去 4px 死区。返回 `None` 表示这次按下还不算拖拽。
fn side_drag_offset(start: (f64, f64), current: (f64, f64)) -> Option<f64> {
    let dx = current.0 - start.0;
    let dy = current.1 - start.1;
    if dx >= -DRAG_DEAD_ZONE || dx.abs() <= dy.abs() {
        return None;
    }
    Some(dx + DRAG_DEAD_ZONE)
}

/// 打开期间锁住页面滚动（与底部抽屉共用 `html.sheet-open`）。
#[cfg_attr(not(target_arch = "wasm32"), allow(unused_variables))]
fn lock_page_scroll(locked: bool) {
    #[cfg(target_arch = "wasm32")]
    if let Some(html) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.document_element())
    {
        let _ = html.class_list().toggle_with_force("sheet-open", locked);
    }
}

/// 聚焦第一个能匹配到的选择器（仅 wasm）。
#[cfg_attr(not(target_arch = "wasm32"), allow(unused_variables))]
fn focus_selectors(selectors: &[String]) {
    #[cfg(target_arch = "wasm32")]
    {
        use wasm_bindgen::JsCast;
        let Some(document) = web_sys::window().and_then(|w| w.document()) else {
            return;
        };
        if let Some(el) = selectors
            .iter()
            .find_map(|selector| document.query_selector(selector).ok().flatten())
            .and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok())
        {
            let _ = el.focus();
        }
    }
}

/// 左侧抽屉。
///
/// 从左侧以 heavy 弹簧滑出；点遮罩、按 Esc 或向左拖过 80px 关闭（4px 死区，竖直拖动
/// 留给内容滚动）。打开时聚焦 `aria-current="page"` 的项，没有时聚焦第一个链接或按钮；
/// 关闭后焦点回到 `trigger_id`。打开期间锁住页面滚动。子组件用 [`use_sheet_close`] 关闭。
///
/// Props 同 [`BottomSheet`]。
#[component]
pub fn SideSheet(
    open: RwSignal<bool>,
    #[prop(into)] id: String,
    #[prop(into)] trigger_id: String,
    #[prop(into)] label: String,
    children: ChildrenFn,
) -> impl IntoView {
    let press = RwSignal::new(None::<(f64, f64)>);
    let drag_dx = RwSignal::new(None::<f64>);

    let (closing, close) = use_sheet_lifecycle(
        open,
        trigger_id,
        vec![
            format!("#{id} [aria-current='page']"),
            format!("#{id} :is(a[href], button)"),
        ],
        move || press.set(None),
        move || {
            let _ = drag_dx.try_set(None);
        },
    );

    move || {
        open.get().then(|| {
            let id = id.clone();
            #[cfg_attr(not(target_arch = "wasm32"), allow(unused_variables))]
            let panel_id = id.clone();
            view! {
                <div
                    class="sheet-scrim"
                    data-closing=move || closing.get().then_some("true")
                    on:click=move |_| close.run(())
                ></div>
                <div
                    id=id
                    class="side-sheet"
                    role="dialog"
                    aria-modal="true"
                    aria-label=label.clone()
                    data-closing=move || closing.get().then_some("true")
                    data-dragging=move || drag_dx.get().is_some().then_some("true")
                    style=move || {
                        drag_dx
                            .get()
                            .map(|dx| format!("transform: translateX({dx}px);"))
                            .unwrap_or_default()
                    }
                    on:keydown=move |e| {
                        if e.key() == "Escape" {
                            e.prevent_default();
                            close.run(());
                        }
                    }
                    on:pointerdown=move |e| {
                        press.set(Some((e.client_x() as f64, e.client_y() as f64)));
                    }
                    on:pointermove=move |e| {
                        let Some(start) = press.get_untracked() else {
                            return;
                        };
                        let point = (e.client_x() as f64, e.client_y() as f64);
                        if let Some(offset) = side_drag_offset(start, point) {
                            // 开始跟手后捕获指针：手指移出抽屉仍能收到抬起事件。
                            #[cfg(target_arch = "wasm32")]
                            if drag_dx.get_untracked().is_none() {
                                if let Some(el) = web_sys::window()
                                    .and_then(|w| w.document())
                                    .and_then(|d| d.get_element_by_id(&panel_id))
                                {
                                    let _ = el.set_pointer_capture(e.pointer_id());
                                }
                            }
                            drag_dx.set(Some(offset));
                        } else if drag_dx.get_untracked().is_some() {
                            drag_dx.set(Some(0.0));
                        }
                    }
                    on:pointerup=move |_| {
                        press.set(None);
                        if drag_dx.get_untracked().is_some_and(|dx| -dx > SIDE_CLOSE_DISTANCE) {
                            close.run(());
                        } else {
                            drag_dx.set(None);
                        }
                    }
                    on:pointercancel=move |_| {
                        press.set(None);
                        drag_dx.set(None);
                    }
                >
                    {children()}
                </div>
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::side_drag_offset;

    #[test]
    fn side_drag_offset_only_tracks_leftward_horizontal_drags() {
        assert_eq!(side_drag_offset((100.0, 100.0), (97.0, 100.0)), None); // 死区内
        assert_eq!(side_drag_offset((100.0, 100.0), (140.0, 100.0)), None); // 向右
        assert_eq!(side_drag_offset((100.0, 100.0), (80.0, 160.0)), None); // 竖直为主
        assert_eq!(side_drag_offset((100.0, 100.0), (50.0, 110.0)), Some(-46.0));
    }
}

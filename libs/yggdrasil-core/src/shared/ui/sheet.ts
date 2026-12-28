declare global {
  interface Window {
    __skipViewTransition?: () => void;
  }
}

/**
 * 底部抽屉（`.sheet[popover]`）的浏览器端行为。
 *
 * 抽屉是原生 popover：结构随 SSR 输出，触发按钮用 `popovertarget` 打开，点遮罩与 Esc
 * 由浏览器关闭，关闭后焦点由浏览器还给打开它的按钮；进出场动画与页面滚动锁写在
 * shell.css，脚本加载前就能开合。下面通过 document 上的委托补充焦点和手势行为。
 * - 打开时把焦点移进抽屉：当前项（`aria-current="page"`）优先，没有时第一个链接或按钮；
 * - 点按把手关闭；下拖跟手（4px 死区），拖过 80px 松手关闭，不到则弹回；
 * - 选中抽屉里的链接后收起：在 `window` 捕获阶段监听 `click`（`anchor-click` 只调用
 *   `stopPropagation`，同一目标上的监听仍会执行）。不能提前在 `pointerup` 收起——触摸屏在
 *   `touchend` 后才重新命中测试并合成 `click`，提前 `hidePopover()` 会让抽屉立即退出命中
 *   测试，导致点击穿透到页面下层元素。
 */

const SHEET = '.sheet[popover]';
const DRAG_DEAD_ZONE = 4;
const DRAG_CLOSE_DISTANCE = 80;

/** 拖拽位移：死区内为 0，向上拖不跟手（抽屉已贴底）。 */
export function dragOffset(startY: number, currentY: number): number {
  const dy = currentY - startY;
  return dy <= DRAG_DEAD_ZONE ? 0 : dy - DRAG_DEAD_ZONE;
}

/** 左侧抽屉向右贴边、向左拖动超过阈值时收起。 */
export function bindHorizontalSwipeDismiss(
  panel: HTMLElement,
  onDismiss: () => void,
  signal?: AbortSignal,
): void {
  let start: { x: number; y: number; offset: number } | undefined;
  const finish = (allowDismiss: boolean) => {
    const close = allowDismiss && (start?.offset ?? 0) < -DRAG_CLOSE_DISTANCE;
    start = undefined;
    delete panel.dataset.dragging;
    if (close) onDismiss();
    else panel.style.removeProperty('transform');
  };
  const opts = signal ? { signal } : undefined;
  panel.addEventListener(
    'pointerdown',
    (event) => {
      if (event.button === 0) start = { x: event.clientX, y: event.clientY, offset: 0 };
    },
    opts,
  );
  panel.addEventListener(
    'pointermove',
    (event) => {
      if (!start) return;
      const dx = event.clientX - start.x;
      const dy = event.clientY - start.y;
      if (dx < -DRAG_DEAD_ZONE && -dx > Math.abs(dy)) {
        if (!panel.hasPointerCapture(event.pointerId)) panel.setPointerCapture(event.pointerId);
        if (panel.dataset.dragging !== 'true') panel.dataset.dragging = 'true';
        const nextOffset = dx + DRAG_DEAD_ZONE;
        if (nextOffset !== start.offset) {
          start.offset = nextOffset;
          panel.style.transform = `translateX(${nextOffset}px)`;
        }
      } else if (panel.dataset.dragging && start.offset !== 0) {
        start.offset = 0;
        panel.style.transform = 'translateX(0px)';
      }
    },
    opts,
  );
  panel.addEventListener('pointerup', () => finish(true), opts);
  panel.addEventListener('pointercancel', () => finish(false), opts);
}

interface Drag {
  sheet: HTMLElement;
  handle: HTMLElement;
  pointerId: number;
  startY: number;
  offset: number;
}

let drag: Drag | null = null;
/** 拖动过把手后吞掉随后的 click：弹回不算点按关闭，已拖过阈值的也不再关一次。 */
let swallowClick = false;
let installed = false;

const closest = <T extends Element>(target: EventTarget | null, selector: string): T | null =>
  target instanceof Element ? target.closest<T>(selector) : null;

function hide(sheet: HTMLElement): void {
  if (sheet.matches(':popover-open')) sheet.hidePopover();
}

function focusInto(sheet: HTMLElement): void {
  const target =
    sheet.querySelector<HTMLElement>('.sheet-body [aria-current="page"]') ??
    sheet.querySelector<HTMLElement>('.sheet-body :is(a[href], button)');
  target?.focus();
}

/** 结束拖动：先恢复过渡再清掉跟手位移，关闭时从当前位置滑出，否则弹回原位。 */
function endDrag(close: boolean): void {
  if (!drag) return;
  const { sheet, handle, pointerId } = drag;
  drag = null;
  if (handle.hasPointerCapture(pointerId)) handle.releasePointerCapture(pointerId);
  delete sheet.dataset.dragging;
  sheet.style.removeProperty('transform');
  if (close) hide(sheet);
}

/** 抽屉内容里的链接会收起抽屉，叠在抽屉上的模态框独立处理自己的链接。 */
function sheetOfLink(target: EventTarget | null): HTMLElement | null {
  const link = closest<HTMLElement>(target, '.sheet-body a[href]');
  return link?.closest('dialog[open]') ? null : (link?.closest<HTMLElement>(SHEET) ?? null);
}

export function initSheets(): void {
  if (installed) return;
  installed = true;

  // 过渡快照画在顶层之上，会盖住刚打开的抽屉。beforetoggle / toggle 不冒泡，在捕获阶段接。
  document.addEventListener(
    'beforetoggle',
    (event) => {
      const sheet = event.target;
      if (sheet instanceof HTMLElement && sheet.matches(SHEET)) {
        if ((event as ToggleEvent).newState === 'open') window.__skipViewTransition?.();
      }
    },
    true,
  );
  document.addEventListener(
    'toggle',
    (event) => {
      const sheet = event.target;
      if (!(sheet instanceof HTMLElement) || !sheet.matches(SHEET)) return;
      if ((event as ToggleEvent).newState === 'open') focusInto(sheet);
      else if (drag?.sheet === sheet) endDrag(false);
    },
    true,
  );

  document.addEventListener('pointerdown', (event) => {
    swallowClick = false;
    const handle = closest<HTMLElement>(event.target, '.sheet-handle');
    const sheet = handle?.closest<HTMLElement>(SHEET);
    if (!handle || !sheet || event.button !== 0) return;
    // 捕获指针：手指移出把手后仍能收到移动与抬起。
    handle.setPointerCapture(event.pointerId);
    drag = { sheet, handle, pointerId: event.pointerId, startY: event.clientY, offset: 0 };
  });
  document.addEventListener('pointermove', (event) => {
    if (drag?.pointerId !== event.pointerId) return;
    const nextOffset = dragOffset(drag.startY, event.clientY);
    if (nextOffset === drag.offset) return;
    drag.offset = nextOffset;
    if (nextOffset > 0) {
      if (drag.sheet.dataset.dragging !== 'true') drag.sheet.dataset.dragging = 'true';
      drag.sheet.style.transform = `translateY(${nextOffset}px)`;
    }
  });
  document.addEventListener('pointerup', (event) => {
    if (drag?.pointerId !== event.pointerId) return;
    const moved = drag.offset;
    // 没拖动是点按，交给随后的 click 关闭。
    if (moved > 0) swallowClick = true;
    endDrag(moved > DRAG_CLOSE_DISTANCE);
  });
  document.addEventListener('pointercancel', (event) => {
    if (drag?.pointerId === event.pointerId) endDrag(false);
  });
  window.addEventListener(
    'click',
    (event) => {
      if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
        return;
      }
      const sheet = sheetOfLink(event.target);
      if (sheet) hide(sheet);
    },
    true,
  );
  document.addEventListener('click', (event) => {
    const handle = closest<HTMLElement>(event.target, '.sheet-handle');
    const sheet = handle?.closest<HTMLElement>(SHEET);
    if (!sheet) return;
    if (swallowClick) {
      swallowClick = false;
      return;
    }
    hide(sheet);
  });
}

import { prefersReducedMotion } from '@yggdrasil/shared';
import { resumeFriendWrite } from '../../shared/friends/friend-write-recovery';
import { skipActiveAnimation } from '../../shared/navigation/view-transition-lifecycle';
import { bindThemeChoices } from '../../shared/theme/theme-choices';
import { ensureStyle, importModuleWithRetry } from '../../shared/ui/runtime-assets';
import { bindHorizontalSwipeDismiss } from '../../shared/ui/sheet';
import type { openAdminPalette } from './admin-palette';

const shell = document.querySelector<HTMLElement>('.admin-shell')!;
const sideSlot = shell.querySelector<HTMLElement>('.admin-side-slot')!;
const side = sideSlot.querySelector<HTMLElement>('.admin-side')!;
const canvas = shell.querySelector<HTMLElement>('.admin-canvas')!;
const topbarActions = shell.querySelector<HTMLElement>('.admin-topbar-actions');
const resize = document.querySelector<HTMLElement>('#admin-resize')!;
const toggle = shell.querySelector<HTMLButtonElement>('[data-admin-action="toggle-sidebar"]')!;
const toggleTooltip = toggle.nextElementSibling as HTMLElement;
const drawer = document.querySelector<HTMLElement>('#admin-nav-drawer')!;
const scrim = document.querySelector<HTMLElement>('[data-admin-drawer-scrim]')!;
const trigger = document.querySelector<HTMLElement>('#admin-nav-drawer-trigger')!;
const scroll = shell.querySelector<HTMLElement>('.admin-scroll')!;
const theme = bindThemeChoices();
const widthKey = 'yggdrasil-admin-sidebar-width';
const collapseKey = 'yggdrasil-admin-sidebar-collapsed';
const initialWidth = 232;
const minWidth = 200;
const maxWidth = 320;
const rail = 56;
const collapseAt = 152;
const restrict = (width: number, min: number) => Math.max(min, Math.min(maxWidth, width));
let width = initialWidth;
let collapsed = false;
let lastCollapsed: boolean | undefined;
let lastShown = -1;
let dragFrame = 0;
let dragging: { x: number; shown: number; current: number } | undefined;
let drawerCloseTimer = 0;
let palette: Promise<typeof openAdminPalette> | undefined;
let logoutPending = false;
let sideVeil: HTMLElement | undefined;
let activeSidebarAnims: Animation[] = [];
let sidebarAnimGen = 0;
let cachedSpring: { duration: number; easing: string } | undefined;

try {
  const saved = Number(localStorage.getItem(widthKey));
  if (saved >= minWidth && saved <= maxWidth) width = saved;
  collapsed = localStorage.getItem(collapseKey) === 'true';
} catch {
  // 存储不可用时按默认状态绘制。
}

/** 仅向 .admin-side-slot 写入宽度，避免在 .admin-shell 根上修改继承变量导致全后台样式重算。 */
function applySidebarWidth(shown: number) {
  const rounded = Math.round(shown);
  if (rounded === lastShown) return;
  lastShown = rounded;
  sideSlot.style.width = `${rounded}px`;
  resize.setAttribute('aria-valuenow', String(rounded));
}

function renderSidebar(shown = collapsed ? rail : width) {
  applySidebarWidth(shown);
  if (collapsed === lastCollapsed) return;
  lastCollapsed = collapsed;
  shell.dataset.sidebar = collapsed ? 'collapsed' : 'expanded';
  const label = collapsed ? '展开侧栏' : '收起侧栏';
  toggle.setAttribute('aria-label', label);
  toggle.setAttribute('aria-pressed', String(collapsed));
  toggleTooltip.textContent = label;
  toggleTooltip.dataset.align = collapsed ? 'start' : 'end';
}

function readHeavySpring(): { duration: number; easing: string } {
  if (cachedSpring) return cachedSpring;
  const style = getComputedStyle(document.documentElement);
  const rawDuration = style.getPropertyValue('--spring-heavy-duration').trim();
  const duration = Number.parseFloat(rawDuration) || 350;
  const easing = style.getPropertyValue('--ease-spring-heavy').trim() || 'ease-out';
  cachedSpring = { duration, easing };
  return cachedSpring;
}

function cancelSidebarAnimation() {
  sidebarAnimGen++;
  for (const anim of activeSidebarAnims) anim.cancel();
  activeSidebarAnims = [];
  if (sideVeil) sideVeil.hidden = true;
}

/**
 * 折叠/展开与吸附回弹用 GPU 合成位移替代逐帧 width 过渡：布局只在起点执行一次，
 * 350ms 弹簧全程在合成器线程运行，避免反复重排重绘整张后台表格。
 */
function animateSidebarTransition(fromW: number, toW: number) {
  cancelSidebarAnimation();
  if (fromW <= 0 || fromW === toW || prefersReducedMotion()) return;
  if (typeof canvas.animate !== 'function') return;
  const delta = fromW - toW;
  const maxW = Math.max(fromW, toW);
  if (!sideVeil) {
    sideVeil = document.createElement('div');
    sideVeil.className = 'admin-side-veil';
    sideVeil.setAttribute('aria-hidden', 'true');
    sideVeil.hidden = true;
    sideSlot.after(sideVeil);
  }
  sideVeil.style.width = `${maxW}px`;
  sideVeil.hidden = false;

  const { duration, easing } = readHeavySpring();
  const timing: KeyframeAnimationOptions = { duration, easing };
  const gen = ++sidebarAnimGen;
  const anims: Animation[] = [];

  if (delta > 0) {
    // 收起：背板右缘从 fromW 滑回 toW，画布左缘同步跟进，顶栏右侧操作反向抵消保持贴边不动。
    anims.push(
      sideVeil.animate(
        [{ transform: 'translateX(0px)' }, { transform: `translateX(${-delta}px)` }],
        timing,
      ),
    );
    anims.push(
      canvas.animate(
        [{ transform: `translateX(${delta}px)` }, { transform: 'translateX(0px)' }],
        timing,
      ),
    );
    if (topbarActions) {
      anims.push(
        topbarActions.animate(
          [{ transform: `translateX(${-delta}px)` }, { transform: 'translateX(0px)' }],
          timing,
        ),
      );
    }
  } else {
    // 展开：背板与侧栏裁切从 fromW 展开到 toW，画布同步右移。
    anims.push(
      sideVeil.animate(
        [{ transform: `translateX(${delta}px)` }, { transform: 'translateX(0px)' }],
        timing,
      ),
    );
    anims.push(
      side.animate(
        [{ clipPath: `inset(0 ${-delta}px 0 0)` }, { clipPath: 'inset(0 0 0 0)' }],
        timing,
      ),
    );
    anims.push(
      canvas.animate(
        [{ transform: `translateX(${delta}px)` }, { transform: 'translateX(0px)' }],
        timing,
      ),
    );
  }

  activeSidebarAnims = anims;
  const cleanup = () => {
    if (sidebarAnimGen !== gen) return;
    activeSidebarAnims = [];
    if (sideVeil) sideVeil.hidden = true;
  };
  const primary = anims[0];
  if (primary) {
    primary.onfinish = cleanup;
    primary.oncancel = cleanup;
  }
}

function commitSidebar(animate = true) {
  const prevShown = lastShown;
  const nextShown = collapsed ? rail : width;
  renderSidebar(nextShown);
  if (animate) animateSidebarTransition(prevShown, nextShown);
  try {
    localStorage.setItem(widthKey, String(Math.round(width)));
    localStorage.setItem(collapseKey, String(collapsed));
  } catch {
    // 本页的侧栏状态仍可交互。
  }
}

function flushDragWidth() {
  dragFrame = 0;
  if (!dragging) return;
  applySidebarWidth(restrict(dragging.shown + dragging.current - dragging.x, rail));
}

resize.addEventListener('pointerdown', (event) => {
  if (event.button !== 0) return;
  event.preventDefault();
  cancelSidebarAnimation();
  dragging = { x: event.clientX, current: event.clientX, shown: collapsed ? rail : width };
  shell.dataset.resizing = 'true';
  resize.setPointerCapture(event.pointerId);
});
resize.addEventListener('pointermove', (event) => {
  if (!dragging) return;
  dragging.current = event.clientX;
  if (!dragFrame) dragFrame = requestAnimationFrame(flushDragWidth);
});
resize.addEventListener('pointerup', () => {
  if (!dragging) return;
  if (dragFrame) {
    cancelAnimationFrame(dragFrame);
    dragFrame = 0;
  }
  const { x, current, shown } = dragging;
  dragging = undefined;
  delete shell.dataset.resizing;
  const dx = current - x;
  if (Math.abs(dx) < 4) {
    renderSidebar();
    return;
  }
  const next = restrict(shown + dx, rail);
  collapsed = next < collapseAt;
  if (!collapsed) width = restrict(next, minWidth);
  commitSidebar();
});
resize.addEventListener('pointercancel', () => {
  if (dragFrame) {
    cancelAnimationFrame(dragFrame);
    dragFrame = 0;
  }
  dragging = undefined;
  delete shell.dataset.resizing;
  renderSidebar();
});
resize.addEventListener('dblclick', () => {
  width = initialWidth;
  collapsed = false;
  commitSidebar();
});
resize.addEventListener('keydown', (event) => {
  switch (event.key) {
    case 'Enter':
      collapsed = !collapsed;
      break;
    case 'ArrowRight':
      if (collapsed) collapsed = false;
      else width = restrict(width + 16, minWidth);
      break;
    case 'ArrowLeft':
      if (width <= minWidth) collapsed = true;
      else if (!collapsed) width = restrict(width - 16, minWidth);
      break;
    default:
      return;
  }
  event.preventDefault();
  commitSidebar();
});

function openDrawer() {
  skipActiveAnimation();
  clearTimeout(drawerCloseTimer);
  delete drawer.dataset.closing;
  delete scrim.dataset.closing;
  drawer.hidden = false;
  scrim.hidden = false;
  drawer.inert = false;
  shell.inert = true;
  trigger.setAttribute('aria-expanded', 'true');
  document.documentElement.classList.add('sheet-open');
  (
    drawer.querySelector<HTMLElement>('[aria-current="page"]') ??
    drawer.querySelector<HTMLElement>('a[href]')
  )?.focus({ preventScroll: true });
}

function closeDrawer(restoreFocus = true) {
  if (drawer.hidden || drawer.inert) return;
  drawer.dataset.closing = 'true';
  scrim.dataset.closing = 'true';
  drawer.inert = true;
  shell.inert = false;
  trigger.setAttribute('aria-expanded', 'false');
  document.documentElement.classList.remove('sheet-open');
  if (restoreFocus) trigger.focus({ preventScroll: true });
  drawerCloseTimer = window.setTimeout(() => {
    drawer.hidden = true;
    scrim.hidden = true;
    drawer.style.removeProperty('transform');
  }, 200);
}

bindHorizontalSwipeDismiss(drawer, () => closeDrawer());
scrim.addEventListener('click', () => closeDrawer());

async function logout() {
  if (logoutPending) return;
  logoutPending = true;
  try {
    await fetch('/api/logout', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: '{}',
    });
  } finally {
    try {
      sessionStorage.setItem('yggAdminLogout', crypto.randomUUID());
    } catch {
      // 浏览器一般会在会话 Cookie 变化时丢弃旧后台文档。
    }
    location.assign('/login');
  }
}

async function showPalette() {
  skipActiveAnimation();
  closeDrawer();
  try {
    palette ??= Promise.all([
      ensureStyle('/palette.css', true),
      importModuleWithRetry<{ openAdminPalette: typeof openAdminPalette }>(
        shell.dataset.adminPalette!,
      ),
    ]).then(([, module]) => module.openAdminPalette);
    (await palette)(theme, logout);
  } catch {
    palette = undefined;
  }
}

document.addEventListener('click', (event) => {
  if (!(event.target instanceof Element)) return;
  const button = event.target.closest<HTMLButtonElement>('button');
  switch (button?.dataset.adminAction) {
    case 'toggle-sidebar':
      collapsed = !collapsed;
      commitSidebar();
      break;
    case 'open-drawer':
      openDrawer();
      break;
    case 'close-drawer':
      closeDrawer();
      break;
    case 'palette':
      void showPalette();
      break;
    case 'logout':
      void logout();
      break;
    default:
      if (event.target.closest('#admin-nav-drawer a[href]')) closeDrawer(false);
      else if (!shell.querySelector('.admin-user-name') && button?.hasAttribute('data-retry'))
        location.reload();
  }
});
document.addEventListener('keydown', (event) => {
  if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k') {
    event.preventDefault();
    void showPalette();
  } else if (event.key === 'Escape' && !event.isComposing && !drawer.hidden) {
    event.preventDefault();
    closeDrawer();
  }
});

function fallback(image: HTMLImageElement) {
  if (!image.matches('[data-admin-avatar]')) return;
  image.hidden = true;
  (image.nextElementSibling as HTMLElement).hidden = false;
}

document.addEventListener(
  'error',
  (event) => {
    if (event.target instanceof HTMLImageElement) fallback(event.target);
  },
  true,
);
for (const image of document.querySelectorAll<HTMLImageElement>('[data-admin-avatar]')) {
  if (image.complete && !image.naturalWidth) fallback(image);
}

function logoutTime() {
  try {
    return sessionStorage.getItem('yggAdminLogout');
  } catch {
    return null;
  }
}
const openedAt = logoutTime();
window.addEventListener('pageshow', (event) => {
  if (event.persisted && openedAt !== logoutTime()) location.reload();
  const top = history.state?.yggAdminScroll;
  if (typeof top === 'number') scroll.scrollTop = top;
});
scroll.addEventListener(
  'scroll',
  () => {
    clearTimeout(stashTimer);
    stashTimer = window.setTimeout(saveScroll, 120);
  },
  { passive: true },
);
let stashTimer = 0;
function saveScroll() {
  try {
    history.replaceState({ ...history.state, yggAdminScroll: scroll.scrollTop }, '');
  } catch {
    // 浏览器会先尝试恢复文档本身的位置。
  }
}
window.addEventListener('pagehide', () => {
  clearTimeout(stashTimer);
  saveScroll();
});
renderSidebar();
resumeFriendWrite();
document.documentElement.dataset.pageReady = 'true';

import { resumeFriendWrite } from '../../shared/friends/friend-write-recovery';
import { skipActiveAnimation } from '../../shared/navigation/view-transition-lifecycle';
import { bindThemeChoices } from '../../shared/theme/theme-choices';
import type { openAdminPalette } from './admin-palette';

const shell = document.querySelector<HTMLElement>('.admin-shell')!;
const resize = document.querySelector<HTMLElement>('#admin-resize')!;
const toggle = shell.querySelector<HTMLButtonElement>('[data-admin-action="toggle-sidebar"]')!;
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
let dragging: { x: number; shown: number; current: number } | undefined;
let drawerStart: { x: number; y: number; offset: number } | undefined;
let drawerCloseTimer = 0;
let palette: Promise<typeof openAdminPalette> | undefined;
let logoutPending = false;

try {
  const saved = Number(localStorage.getItem(widthKey));
  if (saved >= minWidth && saved <= maxWidth) width = saved;
  collapsed = localStorage.getItem(collapseKey) === 'true';
} catch {
  // 存储不可用时按默认状态绘制。
}

function renderSidebar(shown = collapsed ? rail : width) {
  shell.dataset.sidebar = collapsed ? 'collapsed' : 'expanded';
  shell.style.setProperty('--admin-sidebar-w', `${width}px`);
  shell.style.setProperty('--admin-sidebar-shown', `${shown}px`);
  resize.setAttribute('aria-valuenow', String(Math.round(shown)));
  const label = collapsed ? '展开侧栏' : '收起侧栏';
  toggle.setAttribute('aria-label', label);
  toggle.setAttribute('aria-pressed', String(collapsed));
  const tooltip = toggle.nextElementSibling as HTMLElement;
  tooltip.textContent = label;
  tooltip.dataset.align = collapsed ? 'start' : 'end';
}

function commitSidebar() {
  renderSidebar();
  try {
    localStorage.setItem(widthKey, String(Math.round(width)));
    localStorage.setItem(collapseKey, String(collapsed));
  } catch {
    // 本页的侧栏状态仍可交互。
  }
}

resize.addEventListener('pointerdown', (event) => {
  if (event.button !== 0) return;
  event.preventDefault();
  dragging = { x: event.clientX, current: event.clientX, shown: collapsed ? rail : width };
  shell.dataset.resizing = 'true';
  resize.setPointerCapture(event.pointerId);
});
resize.addEventListener('pointermove', (event) => {
  if (!dragging) return;
  dragging.current = event.clientX;
  renderSidebar(restrict(dragging.shown + dragging.current - dragging.x, rail));
});
resize.addEventListener('pointerup', () => {
  if (!dragging) return;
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

drawer.addEventListener('pointerdown', (event) => {
  if (event.button === 0) drawerStart = { x: event.clientX, y: event.clientY, offset: 0 };
});
drawer.addEventListener('pointermove', (event) => {
  if (!drawerStart) return;
  const dx = event.clientX - drawerStart.x;
  const dy = event.clientY - drawerStart.y;
  if (dx < -4 && -dx > Math.abs(dy)) {
    if (!drawer.hasPointerCapture(event.pointerId)) drawer.setPointerCapture(event.pointerId);
    drawer.dataset.dragging = 'true';
    drawerStart.offset = dx + 4;
    drawer.style.transform = `translateX(${drawerStart.offset}px)`;
  } else if (drawer.dataset.dragging) {
    drawerStart.offset = 0;
    drawer.style.transform = 'translateX(0px)';
  }
});
drawer.addEventListener('pointerup', () => {
  const close = (drawerStart?.offset ?? 0) < -80;
  drawerStart = undefined;
  delete drawer.dataset.dragging;
  if (close) closeDrawer();
  else drawer.style.removeProperty('transform');
});
drawer.addEventListener('pointercancel', () => {
  drawerStart = undefined;
  delete drawer.dataset.dragging;
  drawer.style.removeProperty('transform');
});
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
    palette ??= import(/* @vite-ignore */ shell.dataset.adminPalette!).then(
      (module: { openAdminPalette: typeof openAdminPalette }) => module.openAdminPalette,
    );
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

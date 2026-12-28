function positionMenu(trigger: HTMLButtonElement, panel: HTMLElement, itemCount: number): boolean {
  const rect = trigger.getBoundingClientRect();
  const height = Math.min(288, itemCount * 36 + 8);
  const viewport = document.documentElement;
  const below = viewport.clientHeight - rect.bottom;
  const above = below < height + 14 && rect.top > below;
  panel.dataset.placement = above ? 'top' : 'bottom';
  panel.style.top = above ? '' : `${rect.bottom + 6}px`;
  panel.style.bottom = above ? `${viewport.clientHeight - rect.top + 6}px` : '';
  panel.style.right = `${viewport.clientWidth - rect.right}px`;
  return above;
}

function handleMenuKeydown(
  event: KeyboardEvent,
  enabled: HTMLButtonElement[],
  onFocus: (index: number) => void,
  onClose: (restore: boolean) => void,
  restoreOnTab: boolean,
): void {
  if (event.key === 'Escape' || event.key === 'Tab') {
    if (event.key === 'Escape') event.preventDefault();
    onClose(event.key === 'Escape' ? true : restoreOnTab);
    return;
  }
  if (!enabled.length) return;
  const current = enabled.indexOf(document.activeElement as HTMLButtonElement);
  const next =
    event.key === 'Home'
      ? 0
      : event.key === 'End'
        ? enabled.length - 1
        : event.key === 'ArrowDown'
          ? (current + 1) % enabled.length
          : event.key === 'ArrowUp'
            ? (current + enabled.length - 1) % enabled.length
            : -1;
  if (next < 0) return;
  event.preventDefault();
  onFocus(next);
}

/** 打开表格里的定位菜单，返回关闭函数。菜单可越过表格的裁剪边界。 */
export function openFloatingMenu(
  trigger: HTMLButtonElement,
  panel: HTMLElement,
  onClose: () => void,
  last = false,
) {
  const wrapper = trigger.closest('.menu-wrap')!;
  const tooltip = wrapper.querySelector<HTMLElement>('.tooltip')!;
  const scrim = document.createElement('div');
  scrim.className = 'floating-scrim';
  const buttons = [...panel.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')];
  const enabled = buttons.filter((item) => item.getAttribute('aria-disabled') !== 'true');
  const above = positionMenu(trigger, panel, buttons.length);
  panel.setAttribute('aria-label', trigger.getAttribute('aria-label') ?? '');
  trigger.setAttribute('aria-expanded', 'true');
  tooltip.dataset.placement = above ? 'bottom' : 'top';
  wrapper.append(scrim, panel);

  function focus(index: number) {
    for (const [i, item] of enabled.entries()) item.tabIndex = i === index ? 0 : -1;
    enabled[index]?.focus({ preventScroll: true });
  }
  function close(restore = false) {
    trigger.removeEventListener('keydown', closeEmpty);
    trigger.setAttribute('aria-expanded', 'false');
    tooltip.dataset.placement = 'top';
    panel.remove();
    scrim.remove();
    onClose();
    if (restore) trigger.focus({ preventScroll: true });
  }
  function closeEmpty(event: KeyboardEvent) {
    if (event.key !== 'Escape') return;
    event.preventDefault();
    close(true);
  }

  focus(last ? enabled.length - 1 : 0);
  scrim.addEventListener('click', () => close());
  scrim.addEventListener('wheel', () => close());
  panel.addEventListener('keydown', (event) =>
    handleMenuKeydown(event, enabled, focus, close, true),
  );
  for (const [index, item] of enabled.entries())
    item.addEventListener('mouseenter', () => focus(index));
  // 没有可选择项时焦点仍在触发器，Escape 也要能收起。
  if (!enabled.length) trigger.addEventListener('keydown', closeEmpty);
  return close;
}

/** 绑定页面内常驻（以 hidden 显隐）的浮层菜单，返回关闭函数。 */
export function bindStaticFloatingMenu(
  trigger: HTMLButtonElement,
  menu: HTMLElement,
  scrim: HTMLElement,
  signal: AbortSignal,
) {
  const items = () => [...menu.querySelectorAll<HTMLButtonElement>('button:not([hidden])')];
  function close(focus: boolean) {
    menu.hidden = true;
    scrim.hidden = true;
    trigger.setAttribute('aria-expanded', 'false');
    trigger.removeAttribute('aria-controls');
    if (focus) trigger.focus();
  }
  function open(first: boolean) {
    const options = items();
    positionMenu(trigger, menu, options.length);
    menu.hidden = false;
    scrim.hidden = false;
    trigger.setAttribute('aria-expanded', 'true');
    trigger.setAttribute('aria-controls', menu.id);
    (first ? options[0] : options[options.length - 1])?.focus();
  }

  trigger.addEventListener('click', () => (menu.hidden ? open(true) : close(false)), { signal });
  trigger.addEventListener(
    'keydown',
    (event) => {
      if (menu.hidden && (event.key === 'ArrowDown' || event.key === 'ArrowUp')) {
        event.preventDefault();
        open(event.key === 'ArrowDown');
      }
    },
    { signal },
  );
  menu.addEventListener(
    'keydown',
    (event) => {
      const options = items();
      handleMenuKeydown(event, options, (index) => options[index]?.focus(), close, false);
    },
    { signal },
  );
  scrim.addEventListener('click', () => close(false), { signal });
  scrim.addEventListener('wheel', () => close(false), { signal });
  return close;
}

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
  const rect = trigger.getBoundingClientRect();
  const height = Math.min(288, buttons.length * 36 + 8);
  const viewport = document.documentElement;
  const below = innerHeight - rect.bottom;
  const above = below < height + 14 && rect.top > below;
  panel.dataset.placement = above ? 'top' : 'bottom';
  if (above) panel.style.bottom = `${viewport.clientHeight - rect.top + 6}px`;
  else panel.style.top = `${rect.bottom + 6}px`;
  panel.style.right = `${viewport.clientWidth - rect.right}px`;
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
  panel.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') {
      event.preventDefault();
      close(true);
    } else if (event.key === 'Tab') close(true);
    else {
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
      focus(next);
    }
  });
  for (const [index, item] of enabled.entries())
    item.addEventListener('mouseenter', () => focus(index));
  // 没有可选择项时焦点仍在触发器，Escape 也要能收起。
  if (!enabled.length) trigger.addEventListener('keydown', closeEmpty);
  return close;
}

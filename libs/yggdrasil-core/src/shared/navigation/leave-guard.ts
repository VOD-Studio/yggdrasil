export interface LeaveGuardOptions {
  /** 额外需要触发离开确认的点击目标选择器。 */
  extraSelector?: string;
  /** 允许离开时的回调（例如短时抑制同一次跳转的 beforeunload 提示）。 */
  onAllow?: () => void;
}

export function bindLeaveGuard(
  signal: AbortSignal,
  canLeave: () => boolean,
  options: LeaveGuardOptions = {},
): void {
  const { extraSelector, onAllow } = options;
  document.addEventListener(
    'click',
    (event) => {
      if (
        event.defaultPrevented ||
        event.button !== 0 ||
        event.ctrlKey ||
        event.metaKey ||
        event.altKey ||
        event.shiftKey
      )
        return;
      const target = event.target;
      if (!(target instanceof Element)) return;
      const matchedExtra = extraSelector ? Boolean(target.closest(extraSelector)) : false;
      const link = target.closest<HTMLAnchorElement>('a[href]');
      const sameOriginNav =
        link &&
        !link.download &&
        (!link.target || link.target === '_self') &&
        (() => {
          try {
            const url = new URL(link.href);
            return (
              url.origin === location.origin &&
              (url.pathname !== location.pathname || url.search !== location.search)
            );
          } catch {
            return false;
          }
        })();
      if (!matchedExtra && !sameOriginNav) return;
      if (!canLeave()) {
        event.preventDefault();
        event.stopImmediatePropagation();
        return;
      }
      onAllow?.();
    },
    { capture: true, signal },
  );
}

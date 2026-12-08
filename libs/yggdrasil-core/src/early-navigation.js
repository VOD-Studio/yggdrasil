(() => {
  if (window.__yggNavigationEvents) return;
  const events = {};
  window.__yggNavigationEvents = events;
  window.addEventListener('popstate', (event) => events.pop?.(event), true);
  document.addEventListener('click', (event) => events.click?.(event));
  // 重定向或历史恢复可能跳过跨文档过渡，导航本身仍会完成。
  const observeTransition = (event) => {
    const transition = event.viewTransition;
    if (!transition) return;
    void transition.ready.catch(() => {});
    void transition.finished.catch(() => {});
    void transition.updateCallbackDone.catch(() => {});
  };
  window.addEventListener('pageswap', observeTransition);
  window.addEventListener('pagereveal', (event) => {
    observeTransition(event);
    if (!event.viewTransition || window.matchMedia?.('(prefers-reduced-motion: reduce)').matches)
      return;
    const wrapper = document.querySelector('[data-vt-route]') ?? document.documentElement;
    wrapper.setAttribute('data-vt-enter-handled', 'true');
  });
})();

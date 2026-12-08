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
  const section = (path) => {
    if (/^\/page\/\d+$/.test(path)) return 0;
    if (/^\/notes(?:\/|$)/.test(path)) return 1;
    if (/^\/tags(?:\/|$)/.test(path)) return 2;
    return ['/', '/notes', '/archives', '/friends', '/about', '/search'].indexOf(path);
  };
  const isFrontend = (path) => !/^\/(?:admin(?:\/|$)|login$|register$)/.test(path);
  let sectionTransition;
  const applySectionTransition = (transition, activation) => {
    const from = activation?.from?.url;
    const to = activation?.entry?.url;
    if (
      !transition ||
      !from ||
      !to ||
      window.matchMedia('(prefers-reduced-motion: reduce)').matches ||
      !document.querySelector('[data-vt-shell="frontend-header"]')
    )
      return;
    const fromPath = new URL(from).pathname;
    const toPath = new URL(to).pathname;
    if (!isFrontend(fromPath) || !isFrontend(toPath)) return;
    const source = section(fromPath);
    const destination = section(toPath);
    const root = document.documentElement;
    sectionTransition = transition;
    root.dataset.vtSection =
      source < 0 || destination < 0 || source === destination
        ? 'fade'
        : source < destination
          ? 'forward'
          : 'backward';
    root.dataset.vtDocumentSection = '';
    const clear = () => {
      if (sectionTransition !== transition) return;
      sectionTransition = undefined;
      delete root.dataset.vtDocumentSection;
      delete root.dataset.vtSection;
    };
    void transition.finished.then(clear, clear);
  };
  window.addEventListener('pageswap', (event) => {
    observeTransition(event);
    applySectionTransition(event.viewTransition, event.activation);
  });
  window.addEventListener('pagereveal', (event) => {
    observeTransition(event);
    if (!event.viewTransition || window.matchMedia?.('(prefers-reduced-motion: reduce)').matches)
      return;
    const wrapper = document.querySelector('[data-vt-route]') ?? document.documentElement;
    wrapper.setAttribute('data-vt-enter-handled', 'true');
    applySectionTransition(event.viewTransition, window.navigation?.activation);
  });
})();

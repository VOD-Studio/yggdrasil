(() => {
  if (window.__yggDocumentNavigation) return;
  window.__yggDocumentNavigation = true;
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
  const isPostIndex = (path) =>
    path === '/' ||
    path === '/archives' ||
    path === '/search' ||
    /^\/(?:tags\/[^/]+|page\/[+-]?\d+)$/.test(path);
  const isPost = (path) => /^\/post\/[^/]+$/.test(path);
  // main 从页头下沿开始，滚出多少就裁掉多少；未滚动时不加 clip-path，避免额外遮罩层。
  const clipSection = (incoming) => {
    const main = document.querySelector('main');
    if (!main) return;
    const update = () => {
      if (window.scrollY > 0) {
        main.dataset.vtClipped = '';
        main.style.setProperty('--vt-section-scroll', `${window.scrollY}px`);
      } else {
        delete main.dataset.vtClipped;
        main.style.removeProperty('--vt-section-scroll');
      }
    };
    update();
    if (incoming) window.addEventListener('scroll', update);
    return () => {
      if (incoming) window.removeEventListener('scroll', update);
      delete main.dataset.vtClipped;
      main.style.removeProperty('--vt-section-scroll');
    };
  };
  let clearTransition;
  const applyTransition = (transition, activation, incoming) => {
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
    const root = document.documentElement;
    const localPath = incoming ? toPath : fromPath;
    const otherPath = incoming ? fromPath : toPath;
    clearTransition?.();
    let title;
    let oldName;
    let clearClip;
    if (
      (isPost(localPath) && isPostIndex(otherPath)) ||
      (isPostIndex(localPath) && isPost(otherPath))
    ) {
      // 列表行与文章标题共用名称，浏览器在两个文档的快照之间延续同一个标题。
      if (isPost(localPath)) {
        title = document.querySelector('[data-vt-detail] [data-vt-role="title"]');
      } else {
        const link = [...document.querySelectorAll('[data-vt-post-link]')].find(
          (anchor) => anchor.pathname === otherPath,
        );
        title = link?.querySelector('[data-vt-role="title"]');
      }
      if (title) {
        oldName = title.style.viewTransitionName;
        title.style.viewTransitionName = 'vt-post-title';
        root.classList.add('vt-shared-title');
      }
      root.dataset.vtDocumentPost = '';
    } else {
      const source = section(fromPath);
      const destination = section(toPath);
      clearClip = clipSection(incoming);
      root.dataset.vtSection =
        source < 0 || destination < 0 || source === destination
          ? 'fade'
          : source < destination
            ? 'forward'
            : 'backward';
      root.dataset.vtDocumentSection = incoming ? 'incoming' : 'outgoing';
    }
    const clear = () => {
      if (clearTransition !== clear) return;
      clearTransition = undefined;
      clearClip?.();
      if (title?.style.viewTransitionName === 'vt-post-title')
        title.style.viewTransitionName = oldName;
      root.classList.remove('vt-shared-title');
      delete root.dataset.vtDocumentPost;
      delete root.dataset.vtDocumentSection;
      delete root.dataset.vtSection;
    };
    clearTransition = clear;
    void transition.finished.then(clear, clear);
  };
  let activeTransition;
  const trackIncoming = (transition) => {
    activeTransition = transition;
    const done = () => {
      if (activeTransition === transition) activeTransition = undefined;
    };
    void transition.finished.then(done, done);
  };
  const skipForLink = (target) => {
    if (!activeTransition || typeof target?.closest !== 'function') return;
    const link = target.closest('a[href]');
    if (!link || link.target === '_blank' || link.hasAttribute('download')) return;
    const href = link.getAttribute('href');
    if (!href || href.startsWith('#')) return;
    try {
      activeTransition.skipTransition();
    } catch {
      // 已结束的原生转场不影响后续导航。
    }
  };
  document.addEventListener(
    'pointerdown',
    (event) => {
      if (
        event.button === 0 &&
        !event.metaKey &&
        !event.ctrlKey &&
        !event.shiftKey &&
        !event.altKey
      ) {
        skipForLink(event.target);
      }
    },
    true,
  );
  document.addEventListener(
    'keydown',
    (event) => {
      if (
        event.key === 'Enter' &&
        !event.metaKey &&
        !event.ctrlKey &&
        !event.shiftKey &&
        !event.altKey
      ) {
        skipForLink(event.target);
      }
    },
    true,
  );
  window.addEventListener('pageswap', (event) => {
    observeTransition(event);
    applyTransition(event.viewTransition, event.activation, false);
  });
  window.addEventListener('pagereveal', (event) => {
    observeTransition(event);
    if (!event.viewTransition || window.matchMedia?.('(prefers-reduced-motion: reduce)').matches)
      return;
    trackIncoming(event.viewTransition);
    const wrapper = document.querySelector('[data-vt-route]') ?? document.documentElement;
    wrapper.setAttribute('data-vt-enter-handled', 'true');
    applyTransition(event.viewTransition, window.navigation?.activation, true);
  });
})();

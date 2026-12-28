/**
 * 文章目录的浏览器端行为：scroll-spy、阅读进度与窄屏悬浮条的开合。
 *
 * scroll-spy 用 IntersectionObserver「探测带」追踪当前阅读节。阅读进度写在目录根
 * （`[data-toc-root]`，没有时为 nav）的 `--toc-progress`（0–1）上，百分比与当前小节名
 * 写进根内的 `[data-toc-percent]` / `[data-toc-current]`；这两类元素在 Rust 端不渲染
 * 子节点，由这里独占文本。悬浮条开合的状态只放在 DOM 上（根的 `is-open`、悬浮条的
 * `aria-expanded`），模板输出初值。
 *
 * 增强脚本加载后初始化目录。同一 nav 重复初始化时保留激活项、进度与浮层。
 * 预览和笔记局部替换目录时，先释放原节点的观察器、监听器和激活态，再扫描新目录。
 */

const BAND_ROOT_MARGIN = '-80px 0px -70% 0px'; // 带：视口顶 80px（避开 64px sticky header）~ 30vh

const DEFAULT_NAV = 'nav.toc-sidebar:not([id^="showcase-"])';
const instances = new Map<string, { nav: HTMLElement; dispose: () => void }>();

export function disposeTocSidebar(navSelector = DEFAULT_NAV): void {
  const instance = instances.get(navSelector);
  instances.delete(navSelector);
  instance?.dispose();
}

/** 笔记阅读页左栏的「本篇小节」与对应的正文。 */
const NOTE_RAIL: [nav: string, content: string] = ['#note-rail-toc', '#note-content'];

/** 初始化直达文档中的文章目录或笔记左栏小节。 */
export function initPageTocs(): void {
  initTocSidebar();
  initTocSidebar(...NOTE_RAIL);
}

export function initTocSidebar(
  navSelector = DEFAULT_NAV,
  contentSelector?: string,
  scrollSelector?: string,
): void {
  const nav = document.querySelector<HTMLElement>(navSelector);
  if (nav && instances.get(navSelector)?.nav === nav) return;
  disposeTocSidebar(navSelector);

  if (!nav) return;
  const body = nav.querySelector<HTMLElement>('.toc-sidebar-body');
  if (!body) return;
  const content = contentSelector ? document.querySelector<HTMLElement>(contentSelector) : null;
  const scrollRoot = scrollSelector ? document.querySelector<HTMLElement>(scrollSelector) : null;
  const root = nav.closest<HTMLElement>('[data-toc-root]') ?? nav;
  const cleanups: Array<() => void> = [];
  instances.set(navSelector, {
    nav,
    dispose: () => {
      for (const cleanup of cleanups) cleanup();
    },
  });
  cleanups.push(
    bindToggle(root, nav),
    bindScrollFade(body),
    trackProgress(
      root,
      content ?? document.querySelector<HTMLElement>('.post-content'),
      scrollRoot,
    ),
  );

  // 局部目录只在指定正文中匹配标题，重复 ID 取文档序中的第一个。
  const headings = new Map<string, HTMLElement>();
  for (const heading of content?.querySelectorAll<HTMLElement>('[id]') ?? []) {
    if (!headings.has(heading.id)) headings.set(heading.id, heading);
  }
  const items: Array<{ el: HTMLElement; link: HTMLAnchorElement }> = [];
  for (const link of body.querySelectorAll<HTMLAnchorElement>('a[href^="#"]')) {
    const raw = link.getAttribute('href')!.slice(1);
    if (!raw) continue;
    let id = raw;
    try {
      id = decodeURIComponent(raw);
    } catch {
      // 畸形百分号编码退回原始 ID，避免打断整张目录初始化。
    }
    const el = content
      ? headings.get(id)
      : (document.getElementById(id) ?? document.getElementById(raw));
    if (el) items.push({ el, link });
  }
  if (items.length === 0) return;

  const autoScroll = createAutoScroll(nav, body);
  cleanups.push(autoScroll.dispose);

  let activeLink: HTMLAnchorElement | null = null;
  const currentLabels = Array.from(root.querySelectorAll<HTMLElement>('[data-toc-current]'));

  const setActive = (link: HTMLAnchorElement | null): void => {
    if (link === activeLink) return;
    activeLink?.classList.remove('active');
    activeLink?.removeAttribute('aria-current');
    activeLink = link;
    const text = link?.textContent?.trim() ?? '';
    for (const label of currentLabels) {
      if (label.textContent !== text) label.textContent = text;
    }
    if (link) {
      link.classList.add('active');
      link.setAttribute('aria-current', 'true');
      autoScroll.follow(link);
    } else {
      autoScroll.stop();
    }
  };

  // 初始激活：同步扫一遍，取「顶线（80px）之上最后一个标题」；全文在顶线之下则为 null。
  const pickAboveLine = (): HTMLAnchorElement | null => {
    const lineTop = scrollRoot ? scrollRoot.getBoundingClientRect().top + 20 : 80;
    let last: HTMLAnchorElement | null = null;
    for (const it of items) {
      if (it.el.getBoundingClientRect().top <= lineTop) last = it.link;
      else break; // 文档序单调，越过即停
    }
    return last;
  };
  setActive(pickAboveLine());
  cleanups.push(() => setActive(null));

  if (typeof IntersectionObserver === 'undefined') return; // 旧环境：只留初始态

  const visible = new Set<string>();
  const io = new IntersectionObserver(
    (entries) => {
      for (const e of entries) {
        const id = (e.target as HTMLElement).id;
        if (e.isIntersecting) visible.add(id);
        else visible.delete(id);
      }
      if (visible.size > 0) {
        // 带内可能有多个标题：取文档序最靠上的（items 即文档序）。
        const hit = items.find((it) => visible.has(it.el.id));
        setActive(hit ? hit.link : null);
      } else {
        // 带内无标题（处于长节中部）：保持/回退到顶线之上最后一个。
        setActive(pickAboveLine());
      }
    },
    {
      root: scrollRoot,
      rootMargin: scrollRoot ? '-20px 0px -70% 0px' : BAND_ROOT_MARGIN,
      threshold: 0,
    },
  );
  for (const it of items) io.observe(it.el);
  cleanups.push(() => io.disconnect());
}

/**
 * 同步 `.scroll-fade-y` 的上下溢出标记（`data-overflow-start` / `data-overflow-end`），
 * 让 CSS 仅在还能继续滚动的一侧显示边缘渐隐，避免使用触发回滚 Bug 的 `animation-timeline: scroll()`。
 */
function bindScrollFade(body: HTMLElement): () => void {
  const setAttr = (name: string, active: boolean): void => {
    if (body.hasAttribute(name) !== active) body.toggleAttribute(name, active);
  };
  const update = (): void => {
    setAttr('data-overflow-start', body.scrollTop > 2);
    setAttr('data-overflow-end', body.scrollTop + body.clientHeight < body.scrollHeight - 2);
  };
  update();
  body.addEventListener('scroll', update, { passive: true });
  let resize: ResizeObserver | null = null;
  if (typeof ResizeObserver !== 'undefined') {
    resize = new ResizeObserver(update);
    resize.observe(body);
    if (body.firstElementChild) resize.observe(body.firstElementChild);
  }
  return () => {
    body.removeEventListener('scroll', update);
    resize?.disconnect();
    body.removeAttribute('data-overflow-start');
    body.removeAttribute('data-overflow-end');
  };
}

/**
 * 目录列表自动跟随激活项：
 * - 激活项已在安全可视区内时不动，减少细碎晃动；
 * - 改用单 rAF 指数逼近 `scrollTop` 替代连续重启 `scrollTo({ behavior: 'smooth' })`，
 *   高频切换激活项时单调追赶最新目标、不顿挫也不严重滞后；
 * - 用户悬停、滚轮/指针/触摸接管或清理时立即停止。
 */
function createAutoScroll(
  nav: HTMLElement,
  body: HTMLElement,
): { follow: (link: HTMLAnchorElement) => void; stop: () => void; dispose: () => void } {
  let targetTop: number | null = null;
  let frame = 0;
  let lastTime = 0;

  const stop = (): void => {
    if (frame) {
      cancelAnimationFrame(frame);
      frame = 0;
    }
    targetTop = null;
  };

  const tick = (now: number): void => {
    frame = 0;
    if (targetTop === null || nav.matches(':hover')) {
      targetTop = null;
      return;
    }
    const current = Number.isFinite(now) ? now : performance.now();
    const dt = Math.min(64, Math.max(0, current - lastTime));
    lastTime = current;
    const diff = targetTop - body.scrollTop;
    if (Math.abs(diff) <= 1) {
      body.scrollTop = targetTop;
      targetTop = null;
      return;
    }
    const step =
      Math.sign(diff) *
      Math.min(Math.abs(diff), Math.max(1, Math.abs(diff) * (1 - Math.exp(-dt / 80))));
    const before = body.scrollTop;
    body.scrollTop = before + step;
    if (body.scrollTop === before) {
      targetTop = null;
      return;
    }
    frame = requestAnimationFrame(tick);
  };

  const follow = (link: HTMLAnchorElement): void => {
    if (nav.matches(':hover') || body.scrollHeight <= body.clientHeight) {
      stop();
      return;
    }
    const bodyRect = body.getBoundingClientRect();
    const linkRect = link.getBoundingClientRect();
    const linkTop = linkRect.top - bodyRect.top + body.scrollTop;
    const maxScroll = body.scrollHeight - body.clientHeight;
    const refTop = targetTop ?? body.scrollTop;
    const pad = Math.min(32, body.clientHeight * 0.2);
    if (linkTop >= refTop + pad && linkTop + linkRect.height <= refTop + body.clientHeight - pad) {
      return;
    }
    const nextTop = Math.max(
      0,
      Math.min(maxScroll, linkTop + linkRect.height / 2 - body.clientHeight / 2),
    );
    if (window.matchMedia?.('(prefers-reduced-motion: reduce)')?.matches) {
      stop();
      body.scrollTop = nextTop;
      return;
    }
    targetTop = nextTop;
    if (frame === 0) {
      lastTime = performance.now();
      frame = requestAnimationFrame(tick);
    }
  };

  body.addEventListener('wheel', stop, { passive: true });
  body.addEventListener('pointerdown', stop, { passive: true });
  body.addEventListener('touchstart', stop, { passive: true });

  return {
    follow,
    stop,
    dispose: () => {
      stop();
      body.removeEventListener('wheel', stop);
      body.removeEventListener('pointerdown', stop);
      body.removeEventListener('touchstart', stop);
    },
  };
}

/**
 * 窄屏悬浮条的开合：悬浮条打开浮层并把焦点移进目录；Esc、遮罩与关闭键收起浮层并把
 * 焦点还给悬浮条；选中小节后直接收起。没有悬浮条的目录（如笔记的小节导航）不绑定。
 * 返回清理函数，清理时一并收起浮层。
 */
function bindToggle(root: HTMLElement, nav: HTMLElement): () => void {
  const pill = root.querySelector<HTMLElement>('.toc-pill');
  if (!pill) return () => {};
  let frame = 0;
  const setOpen = (open: boolean, focus: HTMLElement | null): void => {
    if (root.classList.contains('is-open') === open) return;
    root.classList.toggle('is-open', open);
    pill.setAttribute('aria-expanded', String(open));
    if (!focus) return;
    // 等一帧再聚焦：浮层的 visibility 切换生效后才能获得焦点。
    cancelAnimationFrame(frame);
    frame = requestAnimationFrame(() => {
      frame = 0;
      focus.focus({ preventScroll: true });
    });
  };
  // 锚点点击在 window 捕获阶段被 anchor-click 拦截并 stopPropagation（不阻止同一目标的
  // 其他监听），所以在 window 捕获阶段监听 click 来收起目录；避免在 pointerup 提前收起，
  // 否则触摸屏合成 click 时浮层可能已经滑走导致点击偏移或穿透。
  const isTocLink = (target: EventTarget | null): boolean =>
    target instanceof Element && target.closest('.toc-sidebar-body a[href]') !== null;
  const onClick = (event: MouseEvent): void => {
    const target = event.target instanceof Element ? event.target : null;
    if (!target) return;
    if (pill.contains(target)) setOpen(true, nav);
    else if (target.closest('.toc-scrim, .toc-sidebar-close')) setOpen(false, pill);
  };
  const onLinkClick = (event: MouseEvent): void => {
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
      return;
    }
    const target = event.target;
    if (target instanceof Node && root.contains(target) && isTocLink(target)) {
      setOpen(false, null);
    }
  };
  const onKeyDown = (event: KeyboardEvent): void => {
    if (!root.classList.contains('is-open')) return;
    if (event.key === 'Escape') {
      event.preventDefault();
      setOpen(false, pill);
    }
  };
  root.addEventListener('click', onClick);
  window.addEventListener('click', onLinkClick, true);
  root.addEventListener('keydown', onKeyDown);
  return () => {
    cancelAnimationFrame(frame);
    root.removeEventListener('click', onClick);
    window.removeEventListener('click', onLinkClick, true);
    root.removeEventListener('keydown', onKeyDown);
    setOpen(false, null);
  };
}

/** 阅读进度：正文顶部到达视口顶线记 0，正文底部进入视口底部记 1。 */
export function readingProgress(
  contentTop: number,
  contentHeight: number,
  viewportHeight: number,
  lineTop = 80,
): number {
  const range = contentHeight - (viewportHeight - lineTop);
  if (range <= 0) return contentTop <= lineTop ? 1 : 0;
  return Math.min(1, Math.max(0, (lineTop - contentTop) / range));
}

/** 最近的可滚动祖先（overflow-y 为 auto/scroll/overlay）；没有时为 null，表示窗口滚动。 */
function findScrollParent(el: HTMLElement | null): HTMLElement | null {
  for (let node = el?.parentElement ?? null; node; node = node.parentElement) {
    if (node === document.body || node === document.documentElement) return null;
    if (/^(auto|scroll|overlay)$/.test(getComputedStyle(node).overflowY)) return node;
  }
  return null;
}

/**
 * 跟随滚动更新进度；没有正文元素时按整页计算。返回清理函数。
 * 未指定滚动容器时取正文最近的可滚动祖先：后台预览在 `.admin-scroll` 内滚动，
 * 只听窗口会让进度停在初始值。
 */
function trackProgress(
  root: HTMLElement,
  content: HTMLElement | null,
  explicitScrollRoot: HTMLElement | null,
): () => void {
  const scrollRoot = explicitScrollRoot ?? findScrollParent(content);
  const target: EventTarget = scrollRoot ?? window;
  const bars = Array.from(
    root.querySelectorAll<HTMLElement>('.toc-sidebar-progress-bar, .toc-progress-line'),
  );
  const rings = Array.from(root.querySelectorAll<SVGCircleElement>('.toc-pill-ring-value'));
  const percentLabels = Array.from(root.querySelectorAll<HTMLElement>('[data-toc-percent]'));
  const desktopMq = window.matchMedia?.('(min-width: 1100px)');
  let frame = 0;
  let lastFormatted = '';
  let lastPercent = '';
  let lastRingPct = -1;
  const update = (): void => {
    frame = 0;
    const viewportTop = scrollRoot ? scrollRoot.getBoundingClientRect().top : 0;
    const viewportHeight = scrollRoot ? scrollRoot.clientHeight : window.innerHeight;
    const rect = (content ?? document.documentElement).getBoundingClientRect();
    const value = readingProgress(rect.top - viewportTop, rect.height, viewportHeight);
    const formatted = value.toFixed(4);
    if (formatted !== lastFormatted) {
      lastFormatted = formatted;
      root.style.setProperty('--toc-progress', formatted);
      const scale = `scaleX(${formatted})`;
      for (const bar of bars) bar.style.transform = scale;
    }
    const pctNum = Math.round(value * 100);
    // 22px 进度环周长约 53px，按整数百分比（0.53px 步长）更新视觉完全连续，
    // 同时大幅削减非合成 SVG stroke-dasharray 重绘；桌面吸顶模式隐藏悬浮条时直接跳过。
    if (rings.length && !desktopMq?.matches && pctNum !== lastRingPct) {
      lastRingPct = pctNum;
      const dash = `${pctNum} 100`;
      for (const ring of rings) ring.style.strokeDasharray = dash;
    }
    const percent = `${pctNum}%`;
    if (percent !== lastPercent) {
      lastPercent = percent;
      for (const label of percentLabels) {
        if (label.textContent !== percent) label.textContent = percent;
      }
    }
  };
  const schedule = (): void => {
    if (!frame) frame = requestAnimationFrame(update);
  };
  update();
  target.addEventListener('scroll', schedule, { passive: true });
  window.addEventListener('resize', schedule, { passive: true });
  desktopMq?.addEventListener?.('change', schedule);
  return () => {
    if (frame) cancelAnimationFrame(frame);
    target.removeEventListener('scroll', schedule);
    window.removeEventListener('resize', schedule);
    desktopMq?.removeEventListener?.('change', schedule);
  };
}

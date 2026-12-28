import { STICKY_HEADER_SELECTOR } from '../../shared/navigation/scroll-to-heading';

let disposeActive: (() => void) | undefined;

export function disposeChangelogNav(): void {
  disposeActive?.();
  disposeActive = undefined;
}

/** Follow the reading position without taking over a directory being browsed. */
export function initChangelogNav(): void {
  disposeChangelogNav();
  const nav = document.querySelector<HTMLElement>('.changelog-nav');
  const scroller = nav?.querySelector<HTMLElement>('.changelog-nav-scroll');
  const panel = nav?.querySelector<HTMLElement>('.changelog-nav-panel');
  if (!nav || !scroller || !panel) return;

  const items = [...nav.querySelectorAll<HTMLAnchorElement>('.changelog-nav-link')]
    .map((link) => ({ link, card: document.getElementById(link.hash.slice(1)) }))
    .filter((item): item is { link: HTMLAnchorElement; card: HTMLElement } => !!item.card);
  if (!items.length) return;

  const position = nav.querySelector<HTMLElement>('[data-nav-position]');
  const indicator = nav.querySelector<HTMLElement>('.changelog-nav-indicator');
  const header = document.querySelector<HTMLElement>(STICKY_HEADER_SELECTOR);
  const reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)');
  const horizontalMq = window.matchMedia('(max-width: 1023px)');
  let active = -1;
  let frame = 0;
  let lastScrollHeight = -1;
  let lastIndX = Number.NaN;
  let lastIndY = Number.NaN;
  let lastIndW = Number.NaN;
  let geometryDirty = true;
  let followPending = true;

  function setEdgeAttr(name: string, on: boolean): void {
    if (scroller!.hasAttribute(name) !== on) scroller!.toggleAttribute(name, on);
  }

  function updateEdges(): void {
    const horizontal = horizontalMq.matches;
    const offset = horizontal ? scroller!.scrollLeft : scroller!.scrollTop;
    const size = horizontal ? scroller!.clientWidth : scroller!.clientHeight;
    const extent = horizontal ? scroller!.scrollWidth : scroller!.scrollHeight;
    setEdgeAttr('data-overflow-start', offset > 2);
    setEdgeAttr('data-overflow-end', offset + size < extent - 2);
  }

  function follow(link: HTMLAnchorElement, horizontal: boolean): void {
    // A focused link or pointer over the directory means the user is choosing a version.
    const keyboardBrowsing =
      nav!.contains(document.activeElement) && document.activeElement?.matches(':focus-visible');
    if (nav!.matches(':hover') || keyboardBrowsing) {
      followPending = true;
      return;
    }
    const viewport = scroller!.getBoundingClientRect();
    const rect = link.getBoundingClientRect();
    const start = horizontal ? rect.left - viewport.left : rect.top - viewport.top;
    const size = horizontal ? rect.width : rect.height;
    const available = horizontal ? scroller!.clientWidth : scroller!.clientHeight;
    if (start >= 16 && start + size <= available - 16) {
      followPending = false;
      return;
    }
    const offset = start - (available - size) / 2;
    scroller!.scrollTo({
      ...(horizontal
        ? { left: scroller!.scrollLeft + offset }
        : { top: scroller!.scrollTop + offset }),
      behavior: reducedMotion.matches ? 'instant' : 'smooth',
    });
  }

  /** 二分查找最后一个顶部进入阅读线的版本卡片，将每帧 getBoundingClientRect 从 O(N) 降到 O(log N)。 */
  function findActiveIndex(line: number): number {
    if (window.scrollY + window.innerHeight >= document.documentElement.scrollHeight - 4) {
      return items.length - 1;
    }
    const threshold = line + 1;
    if (items[0].card.getBoundingClientRect().top > threshold) return 0;
    let lo = 0;
    let hi = items.length - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (items[mid].card.getBoundingClientRect().top <= threshold) lo = mid;
      else hi = mid - 1;
    }
    return lo;
  }

  function update(): void {
    frame = 0;
    // ---- 阶段 1：纯读取，避免读写交错触发强制同步布局 ----
    const horizontal = horizontalMq.matches;
    const navRect = nav!.getBoundingClientRect();
    const nextScrollHeight = Math.round(
      Math.max(40, window.innerHeight - Math.max(80, navRect.top) - 124),
    );
    const directoryHeight = horizontal ? navRect.height + 8 : 0;
    const line = (header?.getBoundingClientRect().height ?? 64) + directoryHeight + 24;
    const index = findActiveIndex(line);
    const link = items[index].link;
    const activeChanged = active !== index;

    let indX = lastIndX;
    let indY = lastIndY;
    let indW = lastIndW;
    if (activeChanged || geometryDirty) {
      indX = link.offsetLeft - 8;
      indY = link.offsetTop - 8;
      indW = link.offsetWidth;
      geometryDirty = false;
    }

    // ---- 阶段 2：按需写入，仅在值变化时触碰 DOM ----
    const heightChanged = nextScrollHeight !== lastScrollHeight;
    if (heightChanged) {
      lastScrollHeight = nextScrollHeight;
      panel!.style.setProperty('--nav-scroll-height', `${nextScrollHeight}px`);
    }

    if (activeChanged) {
      if (active >= 0) items[active].link.removeAttribute('aria-current');
      else for (const item of items) item.link.removeAttribute('aria-current');
      link.setAttribute('aria-current', 'location');
      active = index;
      followPending = true;
      if (position) {
        position.textContent = `${String(index + 1).padStart(2, '0')} / ${String(items.length).padStart(2, '0')}`;
      }
      panel!.style.setProperty('--nav-progress', String((index + 1) / items.length));
    }

    if (indX !== lastIndX || indY !== lastIndY || indW !== lastIndW) {
      lastIndX = indX;
      lastIndY = indY;
      lastIndW = indW;
      if (indicator) {
        indicator.style.transform = `translate3d(${indX}px, ${indY}px, 0)`;
        if (horizontal) indicator.style.width = `${indW}px`;
        else indicator.style.removeProperty('width');
      } else {
        panel!.style.setProperty('--nav-active-x', `${indX}px`);
        panel!.style.setProperty('--nav-active-y', `${indY}px`);
        panel!.style.setProperty('--nav-active-width', `${indW}px`);
      }
    }

    if (!nav!.hasAttribute('data-ready')) nav!.setAttribute('data-ready', '');
    if (activeChanged || followPending) follow(link, horizontal);
    if (activeChanged || heightChanged) updateEdges();
  }

  function schedule(): void {
    if (!frame) frame = requestAnimationFrame(update);
  }

  function scheduleResize(): void {
    geometryDirty = true;
    followPending = true;
    schedule();
  }

  function scheduleFollow(): void {
    followPending = true;
    schedule();
  }

  update();
  updateEdges();
  const resize = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(scheduleResize);
  resize?.observe(scroller);
  for (const { card } of items) resize?.observe(card);
  window.addEventListener('scroll', schedule, { passive: true });
  window.addEventListener('resize', scheduleResize, { passive: true });
  scroller.addEventListener('scroll', updateEdges, { passive: true });
  nav.addEventListener('pointerleave', scheduleFollow);
  nav.addEventListener('focusout', scheduleFollow);
  disposeActive = () => {
    cancelAnimationFrame(frame);
    resize?.disconnect();
    window.removeEventListener('scroll', schedule);
    window.removeEventListener('resize', scheduleResize);
    scroller.removeEventListener('scroll', updateEdges);
    nav.removeEventListener('pointerleave', scheduleFollow);
    nav.removeEventListener('focusout', scheduleFollow);
  };
}

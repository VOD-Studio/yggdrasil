let disposeActive: (() => void) | undefined;

/**
 * Keep catalog order while packing cards to their natural heights.
 * `MASONRY_PRELOAD_SCRIPT` in `src/pages/components_showcase.rs` applies the same breakpoint and
 * span formula while the document streams in; keep them in sync so the takeover moves nothing.
 */
export function initShowcaseMasonry(): void {
  disposeActive?.();
  const element = document.querySelector<HTMLElement>('.showcase-grid');
  if (!element || typeof ResizeObserver === 'undefined') return;
  const grid = element;

  let frame = 0;
  let lastGridWidth = 0;
  const wideMq = window.matchMedia('(min-width: 901px)');
  const lastSpans = new WeakMap<HTMLElement, number>();
  const observedChildren = new WeakSet<Element>();
  const cvSkip = new Set(['bottom-sheet', 'asset-picker-modal']);
  const cards = () => [...grid.querySelectorAll<HTMLElement>(':scope > .showcase-card')];
  const resize = new ResizeObserver(schedule);
  const mutations = new MutationObserver(() => {
    observeCards();
    schedule();
  });

  function layout(): void {
    frame = 0;
    const items = cards();
    const masonry = items.length > 0 && wideMq.matches;
    if (grid.classList.contains('is-masonry') !== masonry) {
      grid.classList.toggle('is-masonry', masonry);
    }
    if (!masonry) {
      lastGridWidth = 0;
      for (const card of items) {
        if (lastSpans.has(card) || card.style.gridRowEnd) {
          card.style.gridRowEnd = '';
          lastSpans.delete(card);
        }
        if (card.dataset.cvReady) {
          delete card.dataset.cvReady;
          card.style.containIntrinsicBlockSize = '';
        }
      }
      return;
    }

    const gridWidth = Math.round(grid.clientWidth);
    const widthChanged = gridWidth > 0 && gridWidth !== lastGridWidth;
    if (widthChanged) {
      lastGridWidth = gridWidth;
      // 列宽变化时暂时关闭屏外裁剪，确保重测每张卡片的新自然高度。
      for (const card of items) {
        if (card.dataset.cvReady) delete card.dataset.cvReady;
      }
    }

    const row = parseFloat(getComputedStyle(grid).gridAutoRows) || 4;
    const gap = parseFloat(getComputedStyle(items[0]).marginBottom) || 0;
    const heights = items.map((card) => card.getBoundingClientRect().height);
    items.forEach((card, index) => {
      const height = heights[index];
      const span = Math.ceil((height + gap) / row);
      if (lastSpans.get(card) !== span) {
        lastSpans.set(card, span);
        card.style.gridRowEnd = `span ${span}`;
      }
      const slug = card.dataset.showcaseCard;
      if (height > 0 && (!slug || !cvSkip.has(slug))) {
        const rounded = `${Math.ceil(height)}px`;
        if (card.style.containIntrinsicBlockSize !== rounded) {
          card.style.containIntrinsicBlockSize = rounded;
        }
        if (card.dataset.cvReady !== 'true') card.dataset.cvReady = 'true';
      }
    });
  }

  function schedule(): void {
    if (!frame) frame = requestAnimationFrame(layout);
  }

  function observeCards(): void {
    for (const card of cards()) {
      for (const child of card.children) {
        if (!observedChildren.has(child)) {
          observedChildren.add(child);
          resize.observe(child);
        }
      }
    }
  }

  layout();
  observeCards();
  mutations.observe(grid, { childList: true });
  window.addEventListener('resize', schedule, { passive: true });
  disposeActive = () => {
    cancelAnimationFrame(frame);
    resize.disconnect();
    mutations.disconnect();
    window.removeEventListener('resize', schedule);
    grid.classList.remove('is-masonry');
    for (const card of cards()) {
      card.style.gridRowEnd = '';
      card.style.containIntrinsicBlockSize = '';
      delete card.dataset.cvReady;
    }
    disposeActive = undefined;
  };
}

export function disposeShowcaseMasonry(): void {
  disposeActive?.();
}

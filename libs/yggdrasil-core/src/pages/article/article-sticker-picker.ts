import { assetUrl } from '@yggdrasil/shared';
import { bindSegmented } from '../../shared/ui/segmented';

interface StickerPack {
  id: string;
  name: string;
  count: number;
}

const catalogPath = '/images/stickers/manifest.json';
let catalogRequest: Promise<StickerPack[]> | undefined;

function loadCatalog() {
  catalogRequest ??= fetch(assetUrl(catalogPath))
    .then(async (response) => {
      if (!response.ok) throw new Error('表情清单加载失败');
      const packs = (await response.json()) as StickerPack[];
      if (
        !Array.isArray(packs) ||
        !packs.length ||
        !packs.every(
          (pack) =>
            pack &&
            typeof pack.id === 'string' &&
            /^[a-z0-9-]+$/.test(pack.id) &&
            typeof pack.name === 'string' &&
            pack.name &&
            Number.isInteger(pack.count) &&
            pack.count > 0 &&
            pack.count < 1000,
        )
      ) {
        throw new Error('表情清单格式错误');
      }
      return packs;
    })
    .catch((error: unknown) => {
      catalogRequest = undefined;
      throw error;
    });
  return catalogRequest;
}

export function mountStickerPicker(
  root: HTMLElement,
  signal: AbortSignal,
  rememberSelection: () => void,
  insert: (src: string, alt: string) => Promise<boolean>,
) {
  const trigger = root.querySelector<HTMLButtonElement>('[data-comment-sticker-trigger]')!;
  const panel = root.querySelector<HTMLElement>('[data-comment-sticker-picker]')!;
  if (typeof panel.showPopover !== 'function') return trigger;
  const packs = panel.querySelector<HTMLElement>('[data-comment-sticker-packs]')!;
  const scroll = panel.querySelector<HTMLElement>('[data-comment-sticker-scroll]')!;
  const grid = panel.querySelector<HTMLElement>('[data-comment-sticker-grid]')!;
  const error = panel.querySelector<HTMLElement>('[data-comment-sticker-error]')!;
  const mobile = matchMedia('(max-width: 767px)');
  const isOpen = () => panel.matches(':popover-open');
  const remember = () => {
    if (!isOpen()) rememberSelection();
  };
  trigger.addEventListener('pointerdown', remember, { signal });
  trigger.addEventListener(
    'click',
    (event) => {
      if (event.detail === 0) remember();
    },
    { signal },
  );

  scroll.id = `${panel.id}-contents`;
  let ready = false;
  let loading = false;
  let choosing = false;
  let positionFrame = 0;
  let opened: AbortController | undefined;

  const thumbnails = new IntersectionObserver(
    (entries) => {
      if (!isOpen()) return;
      for (const { target, isIntersecting } of entries) {
        if (!isIntersecting || !grid.contains(target)) continue;
        thumbnails.unobserve(target);
        const image = target as HTMLImageElement;
        const src = image.dataset.src;
        if (src && !image.hasAttribute('src')) image.src = src;
      }
    },
    { root: scroll, rootMargin: '0px 0px 56px' },
  );

  function observeThumbnails() {
    thumbnails.disconnect();
    if (isOpen()) {
      for (const image of grid.querySelectorAll('img[data-src]:not([src])')) {
        thumbnails.observe(image);
      }
    }
  }

  function position() {
    positionFrame = 0;
    if (mobile.matches || !isOpen()) return;
    // 先集中读取布局几何，再写入自定义属性，消除滚动期间读写交错引发的强制回流。
    const anchor = trigger.getBoundingClientRect();
    const viewportHeight = document.documentElement.clientHeight;
    const viewportWidth = innerWidth;
    const panelWidth = panel.offsetWidth;
    const panelHeight = panel.offsetHeight;
    const edge = 12;
    const gap = 8;
    const below = viewportHeight - anchor.bottom - gap - edge;
    const above = anchor.top - gap - edge;
    const placeAbove = below < 296 && above > below;
    const room = placeAbove ? above : below;
    const gridLimit = Math.max(48, room - 68);
    const estimatedHeight = Math.min(panelHeight, gridLimit + 68);
    const left = Math.max(edge, Math.min(anchor.left, viewportWidth - panelWidth - edge));
    const top = placeAbove ? anchor.top - gap - estimatedHeight : anchor.bottom + gap;
    panel.style.setProperty('--sticker-grid-limit', `${gridLimit}px`);
    panel.style.setProperty('--sticker-left', `${left}px`);
    panel.style.setProperty('--sticker-top', `${Math.max(edge, top)}px`);
    panel.dataset.side = placeAbove ? 'above' : 'below';
    panel.dataset.positioned = '';
  }

  function schedulePosition() {
    if (!positionFrame && !mobile.matches) positionFrame = requestAnimationFrame(position);
  }

  function syncLayout() {
    panel.classList.toggle('sheet', mobile.matches);
    position();
  }

  function renderPack(pack: StickerPack) {
    const tab = packs.querySelector<HTMLElement>('[aria-selected="true"]')!;
    scroll.setAttribute('aria-labelledby', tab.id);
    const items = document.createDocumentFragment();
    for (let index = 1; index <= pack.count; index++) {
      const number = String(index).padStart(3, '0');
      const src = `/images/stickers/${pack.id}/${number}.webp`;
      const label = `${pack.name} ${number}`;
      const cell = document.createElement('button');
      cell.type = 'button';
      cell.className = 'comment-sticker-cell';
      cell.tabIndex = index === 1 ? 0 : -1;
      cell.setAttribute('aria-label', label);
      const image = document.createElement('img');
      image.alt = '';
      image.width = 40;
      image.height = 40;
      image.decoding = 'async';
      image.dataset.src = src;
      image.addEventListener('load', () => (cell.dataset.ready = ''), { once: true });
      image.addEventListener(
        'error',
        () => {
          cell.dataset.failed = number;
          cell.setAttribute('aria-disabled', 'true');
        },
        { once: true },
      );
      cell.append(image);
      items.append(cell);
    }
    grid.replaceChildren(items);
    scroll.scrollTop = 0;
    observeThumbnails();
  }

  async function prepare() {
    if (ready || loading) return;
    loading = true;
    if (error.contains(document.activeElement)) panel.focus({ preventScroll: true });
    error.hidden = true;
    scroll.setAttribute('aria-busy', 'true');
    const skeleton = window.setTimeout(() => {
      if (!isOpen()) return;
      for (let i = 0; i < 24; i++) {
        const tile = document.createElement('div');
        tile.className = 'skeleton';
        tile.setAttribute('aria-hidden', 'true');
        grid.append(tile);
      }
    }, 200);
    try {
      const catalog = await loadCatalog();
      if (signal.aborted) return;
      for (const [index, pack] of catalog.entries()) {
        const tab = document.createElement('button');
        tab.className = 'segmented-item';
        tab.type = 'button';
        tab.id = `${panel.id}-pack-${index}`;
        tab.dataset.segmentedValue = pack.id;
        tab.setAttribute('role', 'tab');
        tab.setAttribute('aria-controls', scroll.id);
        tab.setAttribute('aria-selected', String(index === 0));
        tab.tabIndex = index === 0 ? 0 : -1;
        if (index === 0) tab.dataset.active = '';
        tab.textContent = pack.name;
        packs.append(tab);
      }
      packs.hidden = false;
      bindSegmented(packs, signal, (id) => {
        const next = catalog.find((pack) => pack.id === id);
        if (next) renderPack(next);
      });
      ready = true;
      renderPack(catalog[0]);
      if (isOpen() && document.activeElement === panel) focusPack();
    } catch {
      if (!signal.aborted) {
        grid.replaceChildren();
        error.hidden = false;
      }
    } finally {
      clearTimeout(skeleton);
      scroll.removeAttribute('aria-busy');
      loading = false;
    }
  }

  function focusPack() {
    const active = packs.querySelector<HTMLElement>('[aria-selected="true"]');
    (active ?? panel).focus({ preventScroll: true });
  }

  const cellFrom = (target: EventTarget | null) =>
    target instanceof Element ? target.closest<HTMLButtonElement>('.comment-sticker-cell') : null;

  grid.addEventListener(
    'focusin',
    (event) => {
      const cell = cellFrom(event.target);
      if (!cell) return;
      grid.querySelector<HTMLButtonElement>('button[tabindex="0"]')?.setAttribute('tabindex', '-1');
      cell.tabIndex = 0;
    },
    { signal },
  );

  grid.addEventListener(
    'keydown',
    (event) => {
      const cell = cellFrom(event.target);
      if (!cell || event.isComposing || event.keyCode === 229) return;
      const cells = [...grid.querySelectorAll<HTMLButtonElement>('button')];
      const columns = Number(getComputedStyle(grid).getPropertyValue('--sticker-columns'));
      const index = cells.indexOf(cell);
      const next = {
        ArrowLeft: index - 1,
        ArrowRight: index + 1,
        ArrowUp: index - columns,
        ArrowDown: index + columns,
        Home: 0,
        End: cells.length - 1,
      }[event.key];
      if (next === undefined) return;
      event.preventDefault();
      cells[Math.min(cells.length - 1, Math.max(0, next))]?.focus();
    },
    { signal },
  );

  grid.addEventListener(
    'click',
    async (event) => {
      const cell = cellFrom(event.target);
      const src = cell?.querySelector('img')?.dataset.src;
      const alt = cell?.getAttribute('aria-label');
      if (!src || !alt || cell?.dataset.failed || choosing) return;
      choosing = true;
      // 先收起顶层面板，再让编辑器取回焦点。
      panel.hidePopover();
      try {
        if (!(await insert(src, alt)) && !signal.aborted) trigger.focus({ preventScroll: true });
      } finally {
        choosing = false;
      }
    },
    { signal },
  );

  panel.addEventListener(
    'beforetoggle',
    (event) => {
      const opening = (event as ToggleEvent).newState === 'open';
      trigger.setAttribute('aria-expanded', String(opening));
      if (opening) {
        syncLayout();
      } else {
        thumbnails.disconnect();
        opened?.abort();
      }
    },
    { signal },
  );
  panel.addEventListener(
    'toggle',
    () => {
      if (!isOpen()) return;
      opened?.abort();
      opened = new AbortController();
      window.addEventListener('resize', schedulePosition, { signal: opened.signal });
      window.addEventListener('scroll', schedulePosition, { signal: opened.signal, passive: true });
      position();
      focusPack();
      observeThumbnails();
      void prepare();
    },
    { signal },
  );
  error.querySelector('button')!.addEventListener('click', () => void prepare(), { signal });
  mobile.addEventListener('change', syncLayout, { signal });
  syncLayout();
  signal.addEventListener(
    'abort',
    () => {
      cancelAnimationFrame(positionFrame);
      opened?.abort();
      thumbnails.disconnect();
      if (isOpen()) panel.hidePopover();
    },
    { once: true },
  );
  return trigger;
}

import { disposeShowcaseMasonry, initShowcaseMasonry } from './showcase-masonry';
import { bindShowcasePreview } from './showcase-preview';

const lifetime = new AbortController();
const { signal } = lifetime;
const gallery = document.querySelector<HTMLElement>('.showcase-gallery');
const detail = document.querySelector<HTMLElement>('[data-showcase-detail]');
const stateKey = 'yggdrasil.showcase-gallery';
const backKey = 'yggdrasil.showcase-return';

interface GalleryState {
  group: string;
  search: string;
  selected: string;
  scroll: number;
}

function readGallery(): GalleryState | undefined {
  try {
    const value = sessionStorage.getItem(stateKey);
    return value ? JSON.parse(value) : undefined;
  } catch {
    return undefined;
  }
}

function store(key: string, value: string) {
  try {
    sessionStorage.setItem(key, value);
  } catch {
    // 禁用浏览器存储时，图鉴仍可筛选与浏览。
  }
}

function consumeReturn() {
  try {
    const slug = sessionStorage.getItem(backKey);
    sessionStorage.removeItem(backKey);
    return slug;
  } catch {
    return null;
  }
}

function bindGallery(page: HTMLElement) {
  const grid = page.querySelector<HTMLElement>('.showcase-grid')!;
  const search = page.querySelector<HTMLInputElement>('.showcase-search input')!;
  const categories = [...page.querySelectorAll<HTMLButtonElement>('[data-showcase-group]')];
  const catalogue = [...grid.querySelectorAll<HTMLElement>('[data-showcase-card]')].map((card) => ({
    card,
    slug: card.dataset.showcaseCard!,
    group: card.dataset.group!,
    search: card.dataset.search!,
    preview: card.querySelector<HTMLElement>('.showcase-card-preview')!,
    initial: card.querySelector<HTMLElement>('.showcase-card-preview')!.innerHTML,
    lifetime: undefined as AbortController | undefined,
  }));
  const templates = new Map(
    [...page.querySelectorAll<HTMLTemplateElement>('[data-inspector]')].map((template) => [
      template.dataset.inspector!,
      template,
    ]),
  );
  const empty = page
    .querySelector<HTMLTemplateElement>('[data-showcase-empty]')!
    .content.firstElementChild!.cloneNode(true) as HTMLElement;
  const cameBack = consumeReturn();
  const prior = cameBack ? readGallery() : undefined;
  const navigation = performance.getEntriesByType('navigation')[0] as
    | PerformanceNavigationTiming
    | undefined;
  const historyState =
    navigation?.type === 'back_forward'
      ? (history.state?.showcase as GalleryState | undefined)
      : undefined;
  const restored = historyState ?? prior;
  let group = restored?.group ?? 'all';
  let selected = cameBack ?? restored?.selected ?? '';
  let shown = '';
  search.value = restored?.search ?? '';

  function savePosition() {
    const state = { group, search: search.value, selected, scroll: scrollY };
    store(stateKey, JSON.stringify(state));
    history.replaceState({ ...history.state, showcase: state }, '');
  }

  function update() {
    const query = search.value.trim().toLowerCase();
    const visible = catalogue.filter(
      (item) =>
        (group === 'all' || group === item.group) && (!query || item.search.includes(query)),
    );
    const set = new Set(visible);
    for (const item of catalogue) {
      if (set.has(item) || !item.card.isConnected) continue;
      item.lifetime?.abort();
      item.lifetime = undefined;
      item.card.remove();
      item.preview.innerHTML = item.initial;
    }
    if (visible.length) empty.remove();
    else if (!empty.isConnected) grid.append(empty);
    for (const [index, item] of visible.entries()) {
      const current = grid.children[index] ?? null;
      if (item.card !== current) grid.insertBefore(item.card, current);
      if (!item.lifetime) {
        item.lifetime = new AbortController();
        bindShowcasePreview(item.preview, item.slug, false, item.lifetime.signal);
      }
    }
    if (!visible.some((item) => item.slug === selected)) selected = visible[0]?.slug ?? '';
    for (const item of visible) item.card.classList.toggle('is-selected', selected === item.slug);
    for (const button of categories) {
      const active = button.dataset.showcaseGroup === group;
      button.classList.toggle('is-active', active);
      button.setAttribute('aria-pressed', String(active));
    }
    if (shown === selected) return;
    const aside = page.querySelector('.showcase-inspector');
    const template = templates.get(selected);
    if (!template) aside?.remove();
    else if (aside) aside.replaceWith(template.content.cloneNode(true));
    else grid.after(template.content.cloneNode(true));
    shown = selected;
  }

  page.addEventListener(
    'click',
    (event) => {
      if (event.defaultPrevented) return;
      const target = event.target as HTMLElement;
      const category = target.closest<HTMLButtonElement>('[data-showcase-group]');
      if (category) {
        group = category.dataset.showcaseGroup!;
        update();
        return;
      }
      const card = target.closest<HTMLElement>('[data-showcase-card]');
      if (
        !card ||
        target.closest(
          'a,button,input,select,textarea,label,summary,[contenteditable],[role=button],[role=tab],.cm-editor,.xterm,[data-lightbox-scope] img',
        )
      )
        return;
      if (matchMedia('(min-width:1101px)').matches) {
        selected = card.dataset.showcaseCard!;
        update();
      } else card.querySelector<HTMLAnchorElement>('.showcase-card-title a')!.click();
    },
    { signal },
  );
  search.addEventListener('input', update, { signal });
  window.addEventListener('pagehide', savePosition, { signal });
  signal.addEventListener(
    'abort',
    () => {
      for (const item of catalogue) item.lifetime?.abort();
      disposeShowcaseMasonry();
    },
    { once: true },
  );
  update();
  initShowcaseMasonry();
  if (restored)
    requestAnimationFrame(() => scrollTo({ top: restored.scroll, behavior: 'instant' }));
  else if (cameBack)
    requestAnimationFrame(() => document.getElementById(`showcase-${cameBack}`)?.scrollIntoView());
}

function bindDetail(page: HTMLElement) {
  const slug = page.dataset.showcaseDetail!;
  const preview = page.querySelector<HTMLElement>('.showcase-live-panel')!;
  const instance = preview.querySelector<HTMLElement>('.showcase-preview-instance')!;
  const initial = instance.innerHTML;
  let demo = new AbortController();
  bindShowcasePreview(preview, slug, true, demo.signal);
  preview.querySelector('.showcase-reset')?.addEventListener(
    'click',
    () => {
      demo.abort();
      instance.innerHTML = initial;
      demo = new AbortController();
      bindShowcasePreview(preview, slug, true, demo.signal, true);
    },
    { signal },
  );
  signal.addEventListener('abort', () => demo.abort(), { once: true });

  page
    .querySelector('[data-showcase-return]')
    ?.addEventListener('click', () => store(backKey, slug), {
      capture: true,
      signal,
    });
  const copy = page.querySelector<HTMLButtonElement>('[data-showcase-copy]')!;
  const buttonLabel = copy.querySelector('span')!;
  const originalIcon = copy.querySelector('svg')!.cloneNode(true);
  const copied = page.querySelector<HTMLTemplateElement>('[data-showcase-copied]')!;
  const source = page.querySelector<HTMLElement>('.showcase-code-panel code')!;
  let copyTimer = 0;
  copy.addEventListener(
    'click',
    async () => {
      try {
        await navigator.clipboard.writeText(source.textContent ?? '');
        if (signal.aborted) return;
        copy.querySelector('svg')!.replaceWith(copied.content.cloneNode(true));
        buttonLabel.textContent = '已复制';
        clearTimeout(copyTimer);
        copyTimer = window.setTimeout(() => {
          copy.querySelector('svg')!.replaceWith(originalIcon.cloneNode(true));
          buttonLabel.textContent = '复制';
        }, 1600);
      } catch {
        // 剪贴板不可用时，保留代码的选取与手动复制。
      }
    },
    { signal },
  );

  const toc = [...page.querySelectorAll<HTMLAnchorElement>('.showcase-toc a')];
  const linked = toc.map((item) => page.querySelector<HTMLElement>(item.hash)!);
  let frame = 0;
  window.addEventListener(
    'scroll',
    () => {
      if (frame) return;
      frame = requestAnimationFrame(() => {
        frame = 0;
        let active = 0;
        for (const [index, section] of linked.entries()) {
          if (section.getBoundingClientRect().top <= 140) active = index;
        }
        for (const [index, link] of toc.entries()) {
          link.classList.toggle('is-active', index === active);
          if (index === active) link.setAttribute('aria-current', 'location');
          else link.removeAttribute('aria-current');
        }
      });
    },
    { passive: true, signal },
  );
  signal.addEventListener(
    'abort',
    () => {
      clearTimeout(copyTimer);
      cancelAnimationFrame(frame);
    },
    { once: true },
  );
}

if (gallery) bindGallery(gallery);
if (detail) bindDetail(detail);
window.addEventListener('pagehide', (event) => {
  if (!event.persisted) lifetime.abort();
});

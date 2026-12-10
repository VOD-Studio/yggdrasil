import { assetUrl } from '@yggdrasil/shared';

interface StreamFilter {
  query: string;
  kind: string;
  tag: string;
}

declare global {
  interface Window {
    __notesStream: {
      filter(): StreamFilter;
      reload(): Promise<void>;
      changed(root: HTMLElement): void;
      invalidate(): void;
    };
  }
}

const page = document.querySelector<HTMLElement>('[data-notes-stream-page]')!;
const stream = page.querySelector<HTMLElement>('.notes-stream')!;
const form = page.querySelector('.notes-filter')!;
const query = form.querySelector<HTMLInputElement>('input')!;
const base: StreamFilter = { query: '', kind: '', tag: '' };
const lifetime = new AbortController();
const { signal } = lifetime;
const scripts = new Map<string, Promise<void>>();
const buttonRequests = new WeakMap<HTMLButtonElement, AbortController>();
const storageKey = 'yggNotesFilter';
let rows = stream.querySelector<HTMLElement>('[data-notes-stream-rows]')!;
let cachedDefault = rows.querySelector('[data-retry]')
  ? null
  : (rows.cloneNode(true) as HTMLElement);
let wanted = base;
let rendered = base;
let pending: AbortController | undefined;
let composing = false;
let debounce = 0;

function sameFilter(a: StreamFilter, b: StreamFilter) {
  return a.query === b.query && a.kind === b.kind && a.tag === b.tag;
}

function setBusy(element: HTMLElement, busy: boolean) {
  if (busy) element.setAttribute('aria-busy', 'true');
  else element.removeAttribute('aria-busy');
}

function relativeDays(root: HTMLElement) {
  const today = new Date().toISOString().slice(0, 10);
  const now = Date.parse(today);
  const weekdays = ['周日', '周一', '周二', '周三', '周四', '周五', '周六'];
  for (const day of root.querySelectorAll<HTMLElement>('[data-note-day]')) {
    const date = day.dataset.noteDay!;
    const at = new Date(date);
    const diff = (now - at.getTime()) / 86_400_000;
    const label =
      diff === 0
        ? '今天'
        : diff === 1
          ? '昨天'
          : diff >= 2 && diff <= 6
            ? weekdays[at.getUTCDay()]
            : date.slice(0, 4) !== today.slice(0, 4)
              ? date.slice(0, 4)
              : '';
    day.querySelector('.notes-day-rel')!.textContent = label;
  }
}

function style(path: string) {
  const url = new URL(assetUrl(path), location.href).href;
  if (
    [...document.head.querySelectorAll<HTMLLinkElement>('link[rel="stylesheet"]')].some(
      (link) => link.href === url,
    )
  )
    return;
  const link = document.createElement('link');
  link.rel = 'stylesheet';
  link.href = url;
  document.head.append(link);
}

function script(path: string, ready: () => boolean) {
  if (ready()) return Promise.resolve();
  const running = scripts.get(path);
  if (running) return running;
  const loading = new Promise<void>((resolve, reject) => {
    const url = new URL(assetUrl(path), location.href).href;
    const previous = [...document.scripts].find((entry) => entry.src === url);
    const element = previous ?? document.createElement('script');
    element.onload = () => resolve();
    element.onerror = () => {
      element.remove();
      scripts.delete(path);
      reject(new Error('正文增强资源加载失败'));
    };
    if (!previous) {
      element.src = url;
      document.head.append(element);
    }
  });
  scripts.set(path, loading);
  return loading;
}

function enhance(root: HTMLElement) {
  if (root.dataset.highlight === 'true' || root.querySelector('pre')) style('/highlight.css');
  if (root.dataset.katex === 'true' || root.querySelector('.katex')) style('/katex/katex.min.css');
  const parts = root.querySelectorAll<HTMLElement>('.post-content');
  if (parts.length) {
    style('/lightbox/lightbox.css');
    void script('/yggdrasil-core/yggdrasil-enhance.js', () => Boolean(window.__initPostContent))
      .then(() => {
        for (const part of parts) if (part.isConnected) window.__initPostContent(part);
      })
      .catch(() => {});
    void script('/lightbox/lightbox.js', () => Boolean(window.__initLightbox))
      .then(() => window.__initLightbox('.notes-stream .post-content'))
      .catch(() => {});
  }
  if (root.querySelector('[data-runner-language]')) {
    style('/runner.css');
    void script('/yggdrasil-core/yggdrasil-article-runner.js', () =>
      Boolean(window.__mountNativeRunners),
    )
      .then(() => {
        if (root.isConnected) window.__mountNativeRunners(root);
      })
      .catch(() => {});
  }
}

function buttons() {
  for (const button of page.querySelectorAll<HTMLButtonElement>('[data-notes-kind]')) {
    button.setAttribute('aria-pressed', String(button.dataset.notesKind === wanted.kind));
  }
  for (const button of page.querySelectorAll<HTMLButtonElement>('[data-notes-tag]')) {
    const tag = button.closest('.note-moment-foot') ? rendered.tag : wanted.tag;
    button.setAttribute('aria-pressed', String(button.dataset.notesTag === tag));
  }
}

function replace(next: HTMLElement) {
  page.dispatchEvent(new CustomEvent('ygg:notes-replacing'));
  window.__disposeNativeRunners?.(rows);
  rows.replaceWith(next);
  rows = next;
  relativeDays(rows);
  enhance(rows);
  buttons();
}

function append(next: HTMLElement) {
  const oldMore = rows.querySelector('.notes-more');
  const days = next.querySelectorAll<HTMLElement>('[data-note-day]');
  let last = rows.querySelector<HTMLElement>(':scope > .notes-day:last-of-type');
  for (const day of days) {
    if (last && last.dataset.noteDay === day.dataset.noteDay) {
      last.append(...day.querySelectorAll(':scope > article'));
    } else {
      rows.insertBefore(day, oldMore);
      last = day;
    }
  }
  oldMore?.remove();
  const more = next.querySelector('.notes-more');
  if (more) rows.append(more);
  relativeDays(rows);
  enhance(rows);
}

async function load(filter: StreamFilter, number: number) {
  pending?.abort();
  const request = new AbortController();
  pending = request;
  let fetchingButton: HTMLButtonElement | null = null;
  if (number > 1) {
    fetchingButton = rows.querySelector<HTMLButtonElement>('[data-notes-next]');
    const error = rows.querySelector<HTMLElement>('.notes-more-error');
    if (error) error.hidden = true;
  } else fetchingButton = rows.querySelector<HTMLButtonElement>('[data-retry]');
  if (fetchingButton) {
    buttonRequests.set(fetchingButton, request);
    fetchingButton.disabled = true;
    setBusy(fetchingButton, true);
    const spinner = fetchingButton.querySelector<HTMLTemplateElement>('template');
    if (spinner) fetchingButton.append(spinner.content.cloneNode(true));
  }
  stream.setAttribute('aria-busy', String(number === 1 && !sameFilter(filter, rendered)));
  try {
    const params = new URLSearchParams({
      query: filter.query,
      tag: filter.tag,
      page: String(number),
    });
    if (filter.kind) params.set('kind', filter.kind);
    const response = await fetch(`/api/notes/stream-html?${params}`, { signal: request.signal });
    if (!response.ok) throw new Error('加载笔记失败');
    const fragment = document.createElement('template');
    fragment.innerHTML = await response.text();
    const next = fragment.content.querySelector<HTMLElement>('[data-notes-stream-rows]');
    if (!next) throw new Error('笔记列表响应无效');
    if (request.signal.aborted) return;
    if (number === 1) {
      rendered = filter;
      if (sameFilter(filter, base))
        cachedDefault = next.querySelector('[data-retry]')
          ? null
          : (next.cloneNode(true) as HTMLElement);
      replace(next);
    } else append(next);
  } catch {
    if (!request.signal.aborted) {
      if (number > 1) rows.querySelector<HTMLElement>('.notes-more-error')!.hidden = false;
      else {
        rendered = filter;
        const template = page.querySelector<HTMLTemplateElement>('[data-notes-failed]')!;
        replace(template.content.firstElementChild!.cloneNode(true) as HTMLElement);
      }
    }
  } finally {
    if (fetchingButton?.isConnected && buttonRequests.get(fetchingButton) === request) {
      buttonRequests.delete(fetchingButton);
      setBusy(fetchingButton, false);
      fetchingButton.disabled = false;
      fetchingButton.querySelector('.btn-spinner')?.remove();
    }
    if (pending === request) {
      pending = undefined;
      stream.setAttribute('aria-busy', 'false');
    }
  }
}

function select(next: StreamFilter) {
  pending?.abort();
  wanted = next;
  history.replaceState({ ...history.state, [storageKey]: next }, '');
  buttons();
  if (sameFilter(next, rendered)) return;
  if (sameFilter(next, base) && cachedDefault) {
    rendered = base;
    replace(cachedDefault.cloneNode(true) as HTMLElement);
  } else void load(next, 1);
}

function search() {
  clearTimeout(debounce);
  select({ ...wanted, query: query.value.trim() });
}

function type() {
  clearTimeout(debounce);
  if (!composing) debounce = window.setTimeout(search, 300);
}

query.addEventListener('input', type, { signal });
query.addEventListener(
  'compositionstart',
  () => {
    composing = true;
    clearTimeout(debounce);
  },
  { signal },
);
query.addEventListener(
  'compositionend',
  () => {
    composing = false;
    type();
  },
  { signal },
);
form.addEventListener(
  'submit',
  (event) => {
    event.preventDefault();
    search();
  },
  { signal },
);
page.addEventListener(
  'click',
  (event) => {
    if (!(event.target instanceof Element)) return;
    const button = event.target.closest<HTMLButtonElement>('button');
    if (!button || button.disabled) return;
    if (button.dataset.notesKind !== undefined)
      select({ ...wanted, kind: button.dataset.notesKind });
    else if (button.dataset.notesTag !== undefined) {
      const tag = button.dataset.notesTag;
      select({
        ...wanted,
        tag: button.closest('.note-moment-foot') ? tag : wanted.tag === tag ? '' : tag,
      });
    } else if (button.hasAttribute('data-notes-clear')) {
      query.value = '';
      select(base);
    } else if (button.hasAttribute('data-retry')) void load(wanted, 1);
    else if (button.dataset.notesNext) void load(rendered, Number(button.dataset.notesNext));
  },
  { signal },
);

const restored = history.state?.[storageKey] as StreamFilter | undefined;
if (restored) {
  query.value = restored.query;
  select(restored);
}
relativeDays(rows);
window.__notesStream = {
  filter: () => rendered,
  reload: () => load(wanted, 1),
  changed(root) {
    relativeDays(rows);
    enhance(root);
    buttons();
  },
  invalidate() {
    cachedDefault = null;
  },
};
document.addEventListener('DOMContentLoaded', () => enhance(rows), { once: true, signal });
window.addEventListener(
  'pagehide',
  (event) => {
    if (event.persisted) return;
    pending?.abort();
    clearTimeout(debounce);
    lifetime.abort();
  },
  { signal },
);

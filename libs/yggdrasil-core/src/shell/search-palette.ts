import { THEME_CHANGE_EVENT } from '@yggdrasil/shared';
import type { ThemeMode } from '../shared/theme/theme-choices';
import {
  makeTextMatch,
  type PaletteRenderedRow,
  renderPaletteGroups,
  selectPaletteRow,
} from '../shared/ui/palette-core';

declare const __SEARCH_PALETTE_HTML__: string;

type Post = { slug: string; title: string; summary: string | null; published_at: string | null };
type Tag = { name: string; post_count: number };
type Item = {
  kind: 'post' | 'tag' | 'page' | 'recent' | 'theme';
  title: string;
  meta: string;
  href?: string;
  summary?: string;
  theme?: ThemeMode;
};
type Group = [label: string, items: Item[]];

const PAGES = [
  ['首页', '/'],
  ['笔记', '/notes'],
  ['归档', '/archives'],
  ['友链', '/friends'],
  ['关于', '/about'],
  ['写作指南', '/about/writing'],
  ['更新日志', '/changelog'],
  ['组件图鉴', '/about/components'],
] as const;
const RECENTS_KEY = 'yggdrasil-search-recent';
const DEBOUNCE_MS = 150;
const PROGRESS_DELAY_MS = 300;
const EXIT_MS = 120;

function readRecents(): string[] {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(RECENTS_KEY) ?? '[]');
    return Array.isArray(value) && value.every((term) => typeof term === 'string') ? value : [];
  } catch {
    return [];
  }
}

function remember(query: string, recents: string[]) {
  try {
    localStorage.setItem(
      RECENTS_KEY,
      JSON.stringify([query, ...recents.filter((term) => term !== query)].slice(0, 5)),
    );
  } catch {
    // 搜索也可以在禁用存储的窗口使用。
  }
}

function encode(value: string, segment: boolean) {
  // 与 Rust Route 的路径段、查询值编码保持一致。
  const reserved = ' "#%&+<=>';
  const segmentExtras = '?^`{}';
  return [...value.replace(/[\uD800-\uDFFF]/gu, '\uFFFD')]
    .map((char) =>
      char.charCodeAt(0) < 32 ||
      char.charCodeAt(0) >= 127 ||
      reserved.includes(char) ||
      (segment && segmentExtras.includes(char))
        ? encodeURIComponent(char)
        : char,
    )
    .join('');
}

function snippet(text: string, query: string) {
  const { chars, matchAt, length } = makeTextMatch(text, query);
  const hit = Math.max(
    0,
    chars.findIndex((_, index) => matchAt(index)),
  );
  const start = Math.max(0, hit - 18);
  const end = hit + length + 18;
  return `${start ? '…' : ''}${chars.slice(start, end).join('')}${end < chars.length ? '…' : ''}`;
}

async function post<T>(endpoint: string, body: object, signal?: AbortSignal): Promise<T> {
  const response = await fetch(`/api/${endpoint}`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', Accept: 'application/json' },
    body: JSON.stringify(body),
    signal,
  });
  if (!response.ok) throw new Error(`搜索请求失败：${response.status}`);
  return response.json();
}

export interface SearchPalette {
  open(): void;
}

export function createPalette(
  template: HTMLTemplateElement,
  chooseTheme: (mode: ThemeMode) => void,
  onOpen: (open: boolean) => void,
): SearchPalette {
  const markup = document.createElement('template');
  markup.innerHTML = __SEARCH_PALETTE_HTML__;
  const fragment = markup.content;
  const scrim = fragment.querySelector<HTMLElement>('.palette-scrim')!;
  const panel = fragment.querySelector<HTMLElement>('.palette')!;
  const input = panel.querySelector<HTMLInputElement>('.palette-input')!;
  const list = panel.querySelector<HTMLElement>('.palette-list')!;
  const progress = panel.querySelector<HTMLElement>('.palette-progress')!;
  const clear = panel.querySelector<HTMLButtonElement>('[data-clear]')!;
  const full = panel.querySelector<HTMLButtonElement>('.palette-full-text')!;
  const scopes = [...panel.querySelectorAll<HTMLButtonElement>('.palette-scope')];
  const emptyTemplate = fragment.querySelector<HTMLTemplateElement>('[data-empty]')!;
  const icons = new Map(
    [...fragment.querySelectorAll<HTMLTemplateElement>('[data-icon]')].map((icon) => [
      icon.dataset.icon,
      icon,
    ]),
  );
  let recents: string[] = [];
  let tags: Tag[] | undefined;
  let tagsPending = false;
  let posts: Post[] = [];
  let currentPostsQuery = '';
  let scope = 0;
  let active = 0;
  let rows: PaletteRenderedRow<Item>[] = [];
  let priorFocus: HTMLElement | undefined;
  let opened = false;
  let composing = false;
  let waiting = false;
  let debounceTimer = 0;
  let progressTimer = 0;
  let closeTimer = 0;
  let pending: AbortController | undefined;

  function close() {
    if (!opened) return;
    opened = false;
    onOpen(false);
    stopSearch();
    // 立即复位查询状态，避免 120ms 退场动画期间重新打开时保留旧输入或被旧定时器清空。
    input.value = '';
    active = 0;
    scope = 0;
    composing = false;
    posts = [];
    currentPostsQuery = '';
    panel.inert = true;
    panel.dataset.yggModalOpen = 'false';
    panel.classList.add('is-closing');
    scrim.classList.add('is-closing');
    priorFocus?.focus();
    priorFocus = undefined;
    window.clearTimeout(closeTimer);
    closeTimer = window.setTimeout(() => {
      if (opened) return;
      panel.remove();
      scrim.remove();
    }, EXIT_MS);
  }

  function searchPage() {
    const query = input.value.trim();
    close();
    location.assign(query ? `/search?q=${encode(query, false)}` : '/search');
  }

  function activate(item: Item, newTab: boolean) {
    const query = input.value.trim();
    if (item.kind === 'recent') {
      input.value = item.title;
      active = 0;
      schedule();
      return;
    }
    close();
    if (item.theme) chooseTheme(item.theme);
    else if (item.href) {
      if (item.kind === 'post' || item.kind === 'tag') remember(query, recents);
      if (item.kind === 'post' && newTab) window.open(item.href, '_blank');
      else location.assign(item.href);
    }
  }

  function select(index: number) {
    active = selectPaletteRow(rows, input, index);
  }

  function render() {
    const query = input.value.trim();
    const lower = query.toLowerCase();
    const jump: Item[] = PAGES.filter(
      ([label, path]) => label.toLowerCase().includes(lower) || path.includes(lower),
    ).map(([title, href]) => ({ kind: 'page', title, meta: href, href }));
    const matchingTags = (tags ?? []).filter(({ name }) => name.toLowerCase().includes(lower));
    const counts = [
      posts.length + matchingTags.length + jump.length,
      posts.length,
      matchingTags.length,
      jump.length,
    ];
    for (const [index, button] of scopes.entries()) {
      button.setAttribute('aria-selected', String(scope === index));
      const count = button.querySelector<HTMLElement>('.palette-scope-count')!;
      count.hidden = !query;
      count.textContent = String(counts[index]);
    }
    clear.hidden = !query;
    full.hidden = !query;
    full.querySelector('span')!.textContent = `全文搜索「${query}」`;

    const groups: Group[] = [];
    if (!query) {
      if (recents.length)
        groups.push(['最近搜索', recents.map((title) => ({ kind: 'recent', title, meta: '' }))]);
      const dark = document.documentElement.classList.contains('dark');
      groups.push([
        '跳转',
        [
          ...jump.slice(0, 4),
          {
            kind: 'theme',
            theme: dark ? 'light' : 'dark',
            title: dark ? '切换到浅色' : '切换到深色',
            meta: '外观',
          },
        ],
      ]);
    } else {
      if (scope <= 1 && posts.length) {
        groups.push([
          '文章',
          posts.slice(0, scope ? 8 : 5).map((entry) => ({
            kind: 'post',
            title: entry.title,
            meta: entry.published_at?.slice(0, 10).replace(/-/g, '.') ?? '',
            summary: entry.summary?.trim() ? snippet(entry.summary, query) : undefined,
            href: `/post/${encode(entry.slug, true)}`,
          })),
        ]);
      }
      if ((scope === 0 || scope === 2) && matchingTags.length) {
        groups.push([
          '标签',
          matchingTags.slice(0, scope ? 8 : 3).map((tag) => ({
            kind: 'tag',
            title: tag.name,
            meta: `${tag.post_count} 篇`,
            href: `/tags/${encode(tag.name, true)}`,
          })),
        ]);
      }
      if ((scope === 0 || scope === 3) && jump.length)
        groups.push(['跳转', jump.slice(0, scope ? 8 : 3)]);
    }

    rows = renderPaletteGroups(
      list,
      groups.map(([label, entries]) => [
        label,
        entries.map((item) => ({
          item,
          title: item.title,
          query: item.kind === 'recent' || item.kind === 'theme' ? '' : query,
          icon: icons.get(item.kind)!.content,
          summary: item.summary,
          summaryQuery: query,
          meta: item.meta || undefined,
          metaClass:
            item.kind === 'post' || item.kind === 'page'
              ? 'palette-option-meta palette-option-key'
              : 'palette-option-meta',
        })),
      ]),
      {
        idPrefix: 'palette-opt-',
        onHover: (index) => {
          if (active !== index) select(index);
        },
        onActivate: (item, event) => activate(item, event.metaKey || event.ctrlKey),
      },
    );
    if (query && !rows.length && !(waiting && currentPostsQuery !== query)) {
      const empty = emptyTemplate.content.cloneNode(true) as DocumentFragment;
      empty.querySelector('.palette-empty-title')!.textContent = `没有找到「${query}」`;
      empty.querySelector('button')!.addEventListener('click', searchPage);
      list.append(empty);
    }
    select(Math.max(0, Math.min(active, rows.length - 1)));
  }

  function stopSearch() {
    window.clearTimeout(debounceTimer);
    window.clearTimeout(progressTimer);
    pending?.abort();
    progress.hidden = true;
    waiting = false;
  }

  function schedule() {
    stopSearch();
    const query = input.value.trim();
    if (!query) {
      posts = [];
      currentPostsQuery = '';
    } else if (!composing) {
      debounceTimer = window.setTimeout(async () => {
        const controller = new AbortController();
        pending = controller;
        waiting = true;
        render();
        progressTimer = window.setTimeout(() => {
          progress.hidden = false;
        }, PROGRESS_DELAY_MS);
        try {
          const result = await post<{ posts: Post[] }>(
            'suggest_posts',
            { query },
            controller.signal,
          );
          if (!controller.signal.aborted) {
            posts = result.posts;
            currentPostsQuery = query;
          }
        } catch {
          // 暂时保留上一次建议。
        } finally {
          if (!controller.signal.aborted) {
            pending = undefined;
            stopSearch();
            render();
          }
        }
      }, DEBOUNCE_MS);
    }
    render();
  }

  function resetQuery() {
    input.value = '';
    active = 0;
    schedule();
    input.focus();
  }

  scrim.addEventListener('click', close);
  panel.querySelector('.palette-esc')!.addEventListener('click', close);
  clear.addEventListener('click', resetQuery);
  full.addEventListener('click', searchPage);
  for (const [index, button] of scopes.entries()) {
    button.addEventListener('click', () => {
      scope = index;
      active = 0;
      render();
      input.focus();
    });
  }
  input.addEventListener('input', () => {
    active = 0;
    schedule();
  });
  input.addEventListener('compositionstart', () => {
    composing = true;
    stopSearch();
  });
  input.addEventListener('compositionend', () => {
    composing = false;
    schedule();
  });
  input.addEventListener('keydown', (event) => {
    if (composing || event.isComposing || event.key === 'Process' || event.keyCode === 229) return;
    switch (event.key) {
      case 'ArrowDown':
      case 'ArrowUp':
        event.preventDefault();
        if (rows.length) {
          const delta = event.key === 'ArrowDown' ? 1 : -1;
          select((active + delta + rows.length) % rows.length);
        }
        break;
      case 'Enter':
        event.preventDefault();
        if (rows[active]) activate(rows[active].item, event.metaKey || event.ctrlKey);
        break;
      case 'Escape':
        event.preventDefault();
        if (input.value) resetQuery();
        else close();
        break;
    }
  });
  panel.addEventListener('keydown', (event) => {
    if (event.key !== 'Tab') return;
    const visible = [...panel.querySelectorAll<HTMLElement>('input, button')].filter(
      (node) => node.offsetParent !== null,
    );
    const first = visible[0];
    const last = visible[visible.length - 1];
    const boundary = event.shiftKey ? first : last;
    if (document.activeElement === boundary) {
      event.preventDefault();
      (event.shiftKey ? last : first)?.focus();
    }
  });
  window.addEventListener(THEME_CHANGE_EVENT, () => {
    if (opened) queueMicrotask(render);
  });

  return {
    open() {
      if (opened) return;
      const focused = document.activeElement;
      priorFocus = focused instanceof HTMLElement ? focused : undefined;
      window.clearTimeout(closeTimer);
      opened = true;
      onOpen(true);
      recents = readRecents();
      panel.inert = false;
      panel.dataset.yggModalOpen = 'true';
      panel.classList.remove('is-closing');
      scrim.classList.remove('is-closing');
      if (!panel.isConnected) template.before(scrim, panel);
      render();
      input.focus();
      if (!tags && !tagsPending) {
        tagsPending = true;
        void post<{ tags: Tag[] }>('list_tags', {})
          .then((result) => {
            tags = result.tags.filter((tag) => tag.post_count > 0);
            if (opened) render();
          })
          .catch(() => {})
          .finally(() => {
            tagsPending = false;
          });
      }
    },
  };
}

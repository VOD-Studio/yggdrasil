import type { ThemeMode } from '../../shared/theme/theme-choices';
import {
  type PaletteRenderedRow,
  renderPaletteGroups,
  selectPaletteRow,
} from '../../shared/ui/palette-core';

type Post = { id: number; title: string; status: string; published_at: string | null };
interface Item {
  title: string;
  href?: string;
  icon: Node;
  mode?: ThemeMode;
  logout?: boolean;
  meta?: string;
}

let activePanel: HTMLElement | undefined;
let closingCleanup: (() => void) | undefined;

export function openAdminPalette(
  chooseTheme: (mode: ThemeMode) => void,
  logout: () => Promise<void>,
) {
  if (activePanel) {
    activePanel.querySelector('input')?.focus();
    return;
  }
  // 快速关闭并重开时立刻清理尚未退场完毕的旧节点，避免双层遮罩残留。
  closingCleanup?.();
  const template = document.querySelector<HTMLTemplateElement>('#admin-palette-template')!;
  const content = template.content.cloneNode(true) as DocumentFragment;
  const scrim = content.querySelector<HTMLElement>('.palette-scrim')!;
  const panel = content.querySelector<HTMLElement>('.palette')!;
  const input = panel.querySelector<HTMLInputElement>('input')!;
  const list = panel.querySelector<HTMLElement>('.palette-list')!;
  const progress = panel.querySelector<HTMLElement>('.palette-progress')!;
  const empty = content.querySelector<HTMLTemplateElement>('[data-command-empty]')!;
  const postIcon = content.querySelector<HTMLTemplateElement>('[data-command-post]')!.content;
  const commands = Array.from(content.querySelectorAll<HTMLTemplateElement>('[data-command]'));
  const prior = document.activeElement;
  const controller = new AbortController();
  const { signal } = controller;
  let searching: AbortController | undefined;
  let composing = false;
  let completedQuery = '';
  let searchTimer = 0;
  let progressTimer = 0;
  let active = 0;
  let posts: Post[] = [];
  let rows: PaletteRenderedRow<Item>[] = [];

  const jumps: Item[] = Array.from(
    document.querySelectorAll<HTMLAnchorElement>('.admin-side-slot .admin-nav-item'),
    (anchor) => {
      const icon = anchor.querySelector('svg')!.cloneNode(true) as SVGElement;
      icon.classList.remove('admin-nav-icon');
      icon.setAttribute('width', '15');
      icon.setAttribute('height', '15');
      return { title: anchor.dataset.tip!, href: anchor.href, icon, meta: '跳转' };
    },
  );
  const actions: Item[] = [];
  for (const command of commands) {
    const kind = command.dataset.command;
    const item = {
      title: command.dataset.label!,
      href: command.dataset.href,
      mode: (command.dataset.mode || undefined) as ThemeMode | undefined,
      icon: command.content,
      logout: kind === 'logout',
      meta: kind === 'jump' ? '跳转' : '',
    };
    (kind === 'jump' ? jumps : actions).push(item);
  }

  let closed = false;
  let closeTimer = 0;

  function scrub() {
    clearTimeout(closeTimer);
    closeTimer = 0;
    if (closingCleanup === scrub) closingCleanup = undefined;
    panel.remove();
    scrim.remove();
  }

  function close() {
    if (closed) return;
    closed = true;
    controller.abort();
    searching?.abort();
    clearTimeout(searchTimer);
    clearTimeout(progressTimer);
    if (activePanel === panel) activePanel = undefined;
    panel.inert = true;
    panel.classList.add('is-closing');
    scrim.classList.add('is-closing');
    if (prior instanceof HTMLElement) prior.focus();
    closingCleanup = scrub;
    closeTimer = window.setTimeout(scrub, 120);
  }

  function activate(item: Item) {
    close();
    if (item.logout) void logout();
    else if (item.mode) chooseTheme(item.mode);
    else if (item.href) location.assign(item.href);
  }

  function select(index: number, scroll = false) {
    active = selectPaletteRow(rows, input, index, scroll);
  }

  function render() {
    const query = input.value.trim().toLowerCase();
    const fit = (item: Item) => item.title.toLowerCase().includes(query);
    const result = query
      ? posts.map((post) => ({
          title: post.title,
          href: `/admin/write/${post.id}`,
          icon: postIcon,
          meta:
            post.status === 'draft'
              ? '草稿'
              : (post.published_at?.slice(0, 10).replace(/-/g, '.') ?? ''),
        }))
      : [];
    const theme = document.documentElement.classList.contains('dark') ? 'light' : 'dark';
    const groups = [
      ['文章', result],
      [
        '操作',
        actions.filter(
          (item) => (!item.mode || item.mode === theme) && (query ? fit(item) : !item.logout),
        ),
      ],
      ['跳转', jumps.filter(fit)],
    ] as const;
    rows = renderPaletteGroups(
      list,
      groups.map(([label, items]) => [
        label,
        items.map((item) => ({
          item,
          title: item.title,
          query,
          icon: item.icon,
          meta: item.meta ?? '',
        })),
      ]),
      {
        idPrefix: 'admin-palette-opt-',
        onHover: (index) => select(index),
        onActivate: (item) => activate(item),
      },
    );
    if (!rows.length && input.value.trim() === completedQuery) {
      const placeholder = empty.content.cloneNode(true) as DocumentFragment;
      placeholder.querySelector('.palette-empty-title')!.textContent =
        `没有找到「${input.value.trim()}」`;
      list.append(placeholder);
    }
    select(Math.max(0, Math.min(active, rows.length - 1)));
  }

  function schedule() {
    clearTimeout(searchTimer);
    clearTimeout(progressTimer);
    searching?.abort();
    progress.hidden = true;
    const query = input.value.trim();
    if (!query) {
      completedQuery = '';
      posts = [];
    } else {
      const request = new AbortController();
      searching = request;
      progressTimer = window.setTimeout(() => {
        progress.hidden = false;
      }, 300);
      searchTimer = window.setTimeout(async () => {
        try {
          const response = await fetch('/api/list_posts', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ page: 1, per_page: 6, query: { search: query } }),
            signal: request.signal,
          });
          if (!response.ok) throw new Error('查询文章失败');
          const result = (await response.json()) as { posts: Post[] };
          if (!request.signal.aborted) posts = result.posts;
        } catch {
          // 失败时保留上一批结果。
        } finally {
          if (!request.signal.aborted) {
            completedQuery = query;
            clearTimeout(progressTimer);
            progress.hidden = true;
            render();
          }
        }
      }, 150);
    }
    active = 0;
    render();
  }

  input.addEventListener(
    'input',
    () => {
      if (!composing) schedule();
    },
    { signal },
  );
  input.addEventListener(
    'compositionstart',
    () => {
      composing = true;
    },
    { signal },
  );
  input.addEventListener(
    'compositionend',
    () => {
      composing = false;
      schedule();
    },
    { signal },
  );
  panel.addEventListener(
    'keydown',
    (event) => {
      if (composing || event.isComposing || event.keyCode === 229) return;
      if (event.key === 'Escape') {
        event.preventDefault();
        if (!input.value) close();
        else {
          input.value = '';
          schedule();
          input.focus();
        }
      } else if (event.key === 'Tab') {
        event.preventDefault();
        if (document.activeElement === input)
          panel.querySelector<HTMLButtonElement>('.palette-esc')!.focus();
        else input.focus();
      } else if (event.target === input && event.key === 'Enter' && rows[active]) {
        event.preventDefault();
        activate(rows[active].item);
      } else if (
        event.target === input &&
        ['ArrowUp', 'ArrowDown'].includes(event.key) &&
        rows.length
      ) {
        event.preventDefault();
        select((active + (event.key === 'ArrowUp' ? rows.length - 1 : 1)) % rows.length, true);
      }
    },
    { signal },
  );
  panel.querySelector('.palette-esc')!.addEventListener('click', close, { signal });
  scrim.addEventListener('click', close, { signal });
  activePanel = panel;
  document.body.append(scrim, panel);
  render();
  input.focus();
}

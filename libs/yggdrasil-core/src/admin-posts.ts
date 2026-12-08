import { bindSelect } from './admin-controls';
import { mountModal } from './modal';
import { showNoteToast } from './notes-editor-settings';
import { notesRpc } from './notes-editor-state';
import { editorFailure } from './notes-editor-transport';

interface Filters {
  page: number;
  status: string;
  search_input: string;
  search_query: string;
  tag: string;
}

interface Outcome {
  success: boolean;
  message: string;
}

interface PostStats {
  stats: { published: number; drafts: number; trash: number };
}

const PAGE_SIZE = 20;
const root = document.querySelector<HTMLElement>('[data-admin-posts]')!;
const trash = root.dataset.adminPosts === 'true';
const bracket = root.querySelector<HTMLElement>('[data-post-batch]')!;
const description = root.querySelector<HTMLElement>('[data-post-summary]')!;
const scroller = root.closest<HTMLElement>('[data-vt-scroll="admin-main"]')!;
const search = root.querySelector<HTMLInputElement>('[data-post-search]');
const tabs = root.querySelector<HTMLElement>('[data-post-tabs]');
const empty = root.querySelector<HTMLButtonElement>('[data-post-action="empty"]');
const selected = new Set<number>();
const busy = new Set<number>();
const life = new AbortController();
const { signal } = life;
const defaults = { page: 1, status: 'all', search_input: '', search_query: '', tag: '' };
const storageKey = trash ? 'yggAdminTrash' : 'yggAdminPosts';
const saved = history.state?.[storageKey] as Partial<Filters> | undefined;
const filters: Filters = { ...defaults, ...saved };
const template = (selector: string) => root.querySelector<HTMLTemplateElement>(selector)!;
let table = root.querySelector<HTMLElement>('[data-post-table]')!;
let pending: AbortController | undefined;
let dismiss: (() => void) | undefined;
let menuClose: ((focus?: boolean) => void) | undefined;
let batchBusy = false;
let rebuilding = false;
let debounce = 0;

function saveState() {
  try {
    history.replaceState({ ...history.state, [storageKey]: { ...filters } }, '');
  } catch {
    // 浏览器禁用历史写入时，当前列表仍能继续操作。
  }
}

function tableRows() {
  return [...table.querySelectorAll<HTMLElement>('[data-post-id]')];
}

function renderSelection() {
  const rows = tableRows();
  const selectAll = table.querySelector<HTMLInputElement>('[data-post-action="select-all"]');
  if (selectAll)
    selectAll.checked =
      rows.length > 0 && rows.every((row) => selected.has(Number(row.dataset.postId)));
  for (const row of rows) {
    const id = Number(row.dataset.postId);
    const checked = selected.has(id);
    row.querySelector<HTMLInputElement>('input[type="checkbox"]')!.checked = checked;
    if (checked) row.dataset.selected = 'true';
    else delete row.dataset.selected;
    const working = busy.has(id) || (trash && batchBusy);
    if (working) row.setAttribute('aria-busy', 'true');
    else row.removeAttribute('aria-busy');
    for (const control of row.querySelectorAll<HTMLButtonElement>('button'))
      control.disabled = working;
  }
  bracket.hidden = !selected.size;
  bracket.querySelector('.batch-bar-count')!.textContent = `已选 ${selected.size} 篇`;
  for (const button of bracket.querySelectorAll<HTMLButtonElement>(
    '.batch-bar button:not([data-post-action="clear-selected"])',
  ))
    button.disabled = batchBusy;
  if (empty) empty.disabled = batchBusy;
}

const datePart = (value: number) => String(value).padStart(2, '0');
function localize() {
  for (const time of table.querySelectorAll('time')) {
    const date = new Date(time.dateTime);
    const day = `${date.getFullYear()}-${datePart(date.getMonth() + 1)}-${datePart(date.getDate())}`;
    time.textContent = trash
      ? day
      : `${day} ${datePart(date.getHours())}:${datePart(date.getMinutes())}`;
  }
}

async function load(restoreScroll?: number) {
  pending?.abort();
  menuClose?.();
  const request = new AbortController();
  pending = request;
  const panel = table.querySelector('.admin-table-wrap');
  let skeletonTimer: number | undefined;
  table.querySelector('[data-vt-list]')?.remove();
  panel?.setAttribute('aria-busy', 'true');
  if (!table.querySelector('[data-post-id]')) {
    table.replaceChildren();
    skeletonTimer = window.setTimeout(() => {
      if (pending === request)
        table.append(template('[data-post-loading]').content.cloneNode(true));
    }, 200);
  }
  const params = new URLSearchParams({ page: String(filters.page) });
  if (filters.status !== 'all') params.set('status', filters.status);
  if (filters.tag) params.set('tag', filters.tag);
  if (filters.search_query) params.set('q', filters.search_query);
  try {
    const url = `/admin/fragments/posts${trash ? '/trash' : ''}?${params}`;
    const response = await fetch(url, { signal: request.signal });
    if (!response.ok || response.redirected) throw new Error('服务暂时不可用');
    const next = document.createElement('template');
    next.innerHTML = await response.text();
    const content = next.content.querySelector<HTMLElement>('[data-post-table]');
    if (!content) throw new Error('列表响应无效');
    if (request.signal.aborted) return;
    table.replaceWith(content);
    table = content;
    filters.page = Number(content.dataset.page);
    description.replaceChildren(
      table
        .querySelector<HTMLTemplateElement>('[data-post-summary-value]')!
        .content.cloneNode(true),
    );
    if (empty) empty.hidden = !Number(content.dataset.total);
    localize();
    renderSelection();
    if (restoreScroll !== undefined) scroller.scrollTop = restoreScroll;
    saveState();
  } catch {
    if (!request.signal.aborted) {
      table.replaceChildren(template('[data-post-load-error]').content.cloneNode(true));
    }
  } finally {
    clearTimeout(skeletonTimer);
    panel?.removeAttribute('aria-busy');
    if (pending === request) pending = undefined;
  }
}

function resetFilter() {
  filters.page = 1;
  selected.clear();
  renderSelection();
  saveState();
  void load();
}

let select: ReturnType<typeof bindSelect> | undefined;
const chooser = root.querySelector<HTMLElement>('[data-native-select]');
if (chooser) {
  select = bindSelect(chooser, (tag) => {
    filters.tag = tag;
    resetFilter();
  });
  if (filters.tag) select.set(filters.tag);
}

if (tabs) {
  const choices = [...tabs.querySelectorAll<HTMLElement>('.segmented-item')];
  const thumb = tabs.querySelector<HTMLElement>('.segmented-thumb')!;
  const option = () =>
    Math.max(
      0,
      choices.findIndex((button) => button.dataset.value === filters.status),
    );
  const measure = () => {
    const button = choices[option()];
    thumb.style.transform = `translate(${button.offsetLeft}px, ${button.offsetTop}px)`;
    thumb.style.width = `${button.offsetWidth}px`;
    thumb.style.height = `${button.offsetHeight}px`;
    thumb.style.opacity = '1';
    tabs.dataset.ready = 'true';
  };
  function mark() {
    const active = choices[option()];
    for (const button of choices) {
      button.tabIndex = button === active ? 0 : -1;
      button.setAttribute('aria-selected', String(button === active));
      if (button === active) button.dataset.active = 'true';
      else delete button.dataset.active;
    }
    measure();
  }
  const activate = (button: HTMLElement) => {
    if (button instanceof HTMLAnchorElement) {
      location.assign(button.href);
    } else if (button.dataset.value !== filters.status) {
      filters.status = button.dataset.value!;
      mark();
      resetFilter();
    }
  };
  for (const button of choices)
    if (button instanceof HTMLButtonElement)
      button.addEventListener('click', () => activate(button), { signal });
  tabs.addEventListener(
    'keydown',
    (event) => {
      if (event.key === ' ' && event.target instanceof HTMLAnchorElement) {
        event.preventDefault();
        activate(event.target);
        return;
      }
      const index = option();
      const next =
        event.key === 'Home'
          ? 0
          : event.key === 'End'
            ? choices.length - 1
            : event.key === 'ArrowLeft'
              ? (index + choices.length - 1) % choices.length
              : event.key === 'ArrowRight'
                ? (index + 1) % choices.length
                : -1;
      if (next < 0) return;
      event.preventDefault();
      choices[next].focus();
      activate(choices[next]);
    },
    { signal },
  );
  const observer = new ResizeObserver(measure);
  observer.observe(tabs);
  signal.addEventListener('abort', () => observer.disconnect(), { once: true });
  mark();
}

function submitSearch() {
  clearTimeout(debounce);
  const query = filters.search_input.trim();
  if (query === filters.search_query) return;
  filters.search_query = query;
  resetFilter();
}

if (search) {
  search.value = filters.search_input;
  search.addEventListener(
    'input',
    () => {
      filters.search_input = search.value;
      saveState();
      clearTimeout(debounce);
      debounce = window.setTimeout(submitSearch, 300);
    },
    { signal },
  );
  search.addEventListener(
    'keydown',
    (event) => {
      if (event.isComposing || event.keyCode === 229) return;
      if (event.key === 'Enter') submitSearch();
      if (event.key === 'Escape' && search.value) {
        event.preventDefault();
        search.value = '';
        filters.search_input = '';
        saveState();
        submitSearch();
      }
    },
    { signal },
  );
}

function openMenu(trigger: HTMLButtonElement, last = false) {
  if (trigger.getAttribute('aria-expanded') === 'true') {
    menuClose?.();
    return;
  }
  menuClose?.();
  const wrapper = trigger.closest('.menu-wrap')!;
  const tooltip = wrapper.querySelector<HTMLElement>('.tooltip')!;
  const scrim = document.createElement('div');
  scrim.className = 'floating-scrim';
  const panel = template(
    `[data-post-menu-template="${trigger.dataset.postMenu}"]`,
  ).content.firstElementChild!.cloneNode(true) as HTMLElement;
  const row = trigger.closest<HTMLElement>('[data-post-id]');
  if (row?.dataset.postPublished === 'false') {
    const copy = panel.querySelector<HTMLButtonElement>('[data-post-action="copy"]')!;
    copy.setAttribute('aria-disabled', 'true');
    copy.title = '草稿还没有公开地址';
  }
  const items = [
    ...panel.querySelectorAll<HTMLButtonElement>('[role="menuitem"]:not([aria-disabled="true"])'),
  ];
  const rect = trigger.getBoundingClientRect();
  const height = Math.min(288, panel.querySelectorAll('[role="menuitem"]').length * 36 + 8);
  const viewport = document.documentElement;
  const above = innerHeight - rect.bottom < height + 14 && rect.top > innerHeight - rect.bottom;
  panel.dataset.placement = above ? 'top' : 'bottom';
  if (above) panel.style.bottom = `${viewport.clientHeight - rect.top + 6}px`;
  else panel.style.top = `${rect.bottom + 6}px`;
  panel.style.right = `${viewport.clientWidth - rect.right}px`;
  panel.setAttribute('aria-label', trigger.getAttribute('aria-label') || '更多操作');
  trigger.setAttribute('aria-expanded', 'true');
  tooltip.dataset.placement = above ? 'bottom' : 'top';
  wrapper.append(scrim, panel);

  function focus(index: number) {
    for (const [i, item] of items.entries()) item.tabIndex = i === index ? 0 : -1;
    items[index]?.focus({ preventScroll: true });
  }
  function close(restore = false) {
    menuClose = undefined;
    trigger.setAttribute('aria-expanded', 'false');
    tooltip.dataset.placement = 'top';
    panel.remove();
    scrim.remove();
    if (restore) trigger.focus({ preventScroll: true });
  }

  menuClose = close;
  focus(last ? items.length - 1 : 0);
  scrim.addEventListener('click', () => close());
  scrim.addEventListener('wheel', () => close());
  panel.addEventListener('keydown', (event) => {
    const current = items.indexOf(document.activeElement as HTMLButtonElement);
    if (event.key === 'Escape') {
      event.preventDefault();
      close(true);
    } else if (event.key === 'Tab') close(true);
    else {
      const next =
        event.key === 'Home'
          ? 0
          : event.key === 'End'
            ? items.length - 1
            : event.key === 'ArrowDown'
              ? (current + 1) % items.length
              : event.key === 'ArrowUp'
                ? (current + items.length - 1) % items.length
                : -1;
      if (next < 0) return;
      event.preventDefault();
      focus(next);
    }
  });
  for (const [index, item] of items.entries())
    item.addEventListener('mouseenter', () => focus(index));
}

async function rebuild(all: boolean) {
  if (rebuilding) return;
  rebuilding = true;
  const button = root.querySelector<HTMLButtonElement>('[data-post-menu="rebuild"]')!;
  const tooltip = button.parentElement!.querySelector('.tooltip')!;
  const label = (text: string) => {
    button.setAttribute('aria-label', text);
    tooltip.textContent = text;
  };
  label('正在重建渲染…');
  let cursor = 0;
  let rebuilt = 0;
  let failed = 0;
  let firstError = '';
  try {
    for (;;) {
      const result = await notesRpc<{
        rebuilt: number;
        failed: number;
        next_after_id: number | null;
        errors: string[];
      }>('rebuild_content_html', { rebuild_all: all, after_id: cursor }, signal);
      rebuilt += result.rebuilt;
      failed += result.failed;
      firstError ||= result.errors[0] ?? '';
      if (result.next_after_id === null) break;
      cursor = result.next_after_id;
    }
    if (failed)
      showNoteToast(
        `已重建 ${rebuilt} 篇，失败 ${failed} 篇${firstError ? `：${firstError}` : ''}`,
        'danger',
      );
    else showNoteToast(`已重建 ${rebuilt} 篇文章的渲染`);
  } catch (error) {
    if (!signal.aborted)
      showNoteToast(
        editorFailure(rebuilt ? `已重建 ${rebuilt} 篇后中断` : '重建失败', error),
        'danger',
      );
  } finally {
    rebuilding = false;
    label('更多操作');
  }
}

function confirmPurge(row: HTMLElement | null, ids: number[], all: boolean) {
  if (dismiss) return;
  const overlay = template('[data-post-confirm]').content.firstElementChild!.cloneNode(
    true,
  ) as HTMLElement;
  overlay.querySelector('h2')!.textContent = all ? '清空回收站？' : '彻底删除文章？';
  overlay.querySelector('p')!.textContent = row
    ? `《${row.dataset.postTitle}》会被彻底删除，无法恢复。它引用的素材会变为未引用。`
    : `${all ? Number(table.dataset.total) : `选中的 ${ids.length}`} 篇文章会被彻底删除，无法恢复。被这些文章引用的素材会变为未引用。`;
  const close = mountModal(overlay, root, signal, () => {
    dismiss = undefined;
  });
  dismiss = close;
  overlay.querySelector('[data-post-confirm-action="cancel"]')!.addEventListener('click', close);
  overlay.querySelector('[data-post-confirm-action="delete"]')!.addEventListener('click', () => {
    close();
    const action = all ? 'empty_trash' : row ? 'purge_post' : 'batch_purge_posts';
    const message = all ? '回收站已清空' : row ? `已彻底删除《${row.dataset.postTitle}》` : '';
    void writeTrash(action, ids, message, '彻底删除失败');
  });
}

async function writeTrash(endpoint: string, ids: number[], message: string, failure: string) {
  const single = endpoint === 'restore_post' || endpoint === 'purge_post';
  if (single ? busy.has(ids[0]) : batchBusy) return;
  if (single) busy.add(ids[0]);
  else batchBusy = true;
  renderSelection();
  try {
    const args = single ? { post_id: ids[0] } : endpoint === 'empty_trash' ? {} : { post_ids: ids };
    const result = await notesRpc<Outcome>(endpoint, args, signal);
    if (!result.success) {
      showNoteToast(result.message, 'danger');
      return;
    }
    showNoteToast(message || result.message);
    if (endpoint === 'empty_trash') {
      filters.page = 1;
      selected.clear();
    } else {
      for (const id of ids) selected.delete(id);
    }
    await load();
  } catch (error) {
    if (!signal.aborted) showNoteToast(editorFailure(failure, error), 'danger');
  } finally {
    if (single) busy.delete(ids[0]);
    else batchBusy = false;
    renderSelection();
  }
}

async function batchPosts(action: 'Unpublish' | 'Trash') {
  if (batchBusy || !selected.size) return;
  batchBusy = true;
  renderSelection();
  try {
    const result = await notesRpc<{ done: number; failed: number }>(
      'batch_posts',
      { post_ids: [...selected], action },
      signal,
    );
    const prefix = action === 'Trash' ? '移到回收站' : '转为草稿';
    if (result.failed)
      showNoteToast(`已${prefix} ${result.done} 篇，${result.failed} 篇失败`, 'danger');
    else showNoteToast(`已${prefix} ${result.done} 篇`);
    selected.clear();
    await load();
  } catch (error) {
    if (!signal.aborted) showNoteToast(editorFailure('操作失败', error), 'danger');
  } finally {
    batchBusy = false;
    renderSelection();
  }
}

async function removePostRow(id: number) {
  selected.delete(id);
  const row = table.querySelector<HTMLElement>(`[data-post-id="${id}"]`);
  if (row) {
    row.remove();
    const total = Math.max(0, Number(table.dataset.total) - 1);
    table.dataset.total = String(total);
    const pager = table.querySelector<HTMLElement>('.table-pager')!;
    if (!table.querySelector('[data-post-id]')) {
      const key =
        filters.search_query || filters.tag
          ? 'filtered'
          : filters.status === 'draft'
            ? 'drafts'
            : 'all';
      table
        .querySelector('.admin-table-wrap')!
        .replaceWith(template(`[data-post-empty="${key}"]`).content.cloneNode(true));
    } else {
      const pages = Math.max(1, Math.ceil(total / PAGE_SIZE));
      const page = Math.min(filters.page, pages);
      const first = (page - 1) * PAGE_SIZE + 1;
      const last = Math.min(total, page * PAGE_SIZE);
      pager.querySelector('.table-pager-range')!.textContent =
        pages === 1 ? `共 ${total} 篇` : `第 ${first}–${last} 篇，共 ${total} 篇`;
      const buttons = pager.querySelector<HTMLElement>('.table-pager-controls');
      if (buttons) {
        buttons.hidden = pages === 1;
        buttons.querySelector('.table-pager-page')!.textContent = `${page} / ${pages}`;
        buttons.querySelector<HTMLButtonElement>('[data-post-action="previous"]')!.disabled =
          page === 1;
        buttons.querySelector<HTMLButtonElement>('[data-post-action="next"]')!.disabled =
          page >= pages;
      }
    }
  }
  renderSelection();
  try {
    const { stats } = await notesRpc<PostStats>('get_post_stats', {}, signal);
    const text = [`${stats.published} 篇已发布`];
    if (stats.drafts) text.push(`草稿 ${stats.drafts}`);
    if (stats.trash) text.push(`回收站 ${stats.trash}`);
    description.textContent = text.join(' · ');
  } catch {
    // 列表操作已经成功，下一次重新加载会带回统计。
  }
}

async function writePost(row: HTMLElement, move: boolean) {
  const id = Number(row.dataset.postId);
  if (busy.has(id)) return;
  busy.add(id);
  renderSelection();
  try {
    const outcome = await notesRpc<Outcome>(
      move ? 'delete_post' : 'rebuild_post_content_html',
      { post_id: id },
      signal,
    );
    if (!outcome.success) {
      showNoteToast(outcome.message, 'danger');
      return;
    }
    const title = row.dataset.postTitle;
    showNoteToast(move ? `已把《${title}》移到回收站` : `已重建《${title}》的渲染`);
    if (move) await removePostRow(id);
  } catch (error) {
    if (!signal.aborted)
      showNoteToast(editorFailure(move ? '移到回收站失败' : '重建失败', error), 'danger');
  } finally {
    busy.delete(id);
    renderSelection();
  }
}

root.addEventListener(
  'change',
  (event) => {
    const item = event.target;
    if (!(item instanceof HTMLInputElement)) return;
    const action = item.dataset.postAction;
    const ids =
      action === 'select-all'
        ? tableRows().map((row) => Number(row.dataset.postId))
        : action === 'select'
          ? [Number(item.closest<HTMLElement>('[data-post-id]')!.dataset.postId)]
          : [];
    for (const id of ids)
      if (item.checked) selected.add(id);
      else selected.delete(id);
    if (ids.length) renderSelection();
  },
  { signal },
);
root.addEventListener(
  'keydown',
  (event) => {
    const button = event.target;
    if (
      !(button instanceof HTMLButtonElement) ||
      !button.dataset.postMenu ||
      button.getAttribute('aria-expanded') === 'true'
    )
      return;
    if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return;
    event.preventDefault();
    openMenu(button, event.key === 'ArrowUp');
  },
  { signal },
);
root.addEventListener(
  'click',
  (event) => {
    if (!(event.target instanceof Element)) return;
    const button = event.target.closest<HTMLButtonElement>('button');
    if (!button || button.disabled || button.getAttribute('aria-disabled') === 'true') return;
    if (button.dataset.postMenu) {
      openMenu(button);
      return;
    }
    if (button.hasAttribute('data-retry')) {
      void load();
      return;
    }
    const row = button.closest<HTMLElement>('[data-post-id]');
    if (button.getAttribute('role') === 'menuitem') menuClose?.(true);
    switch (button.dataset.postAction) {
      case 'back-to-posts':
      case 'write-new':
        location.assign(
          button.dataset.postAction === 'back-to-posts' ? '/admin/posts' : '/admin/write',
        );
        break;
      case 'clear-filter':
        if (search) search.value = '';
        filters.tag = '';
        filters.search_query = '';
        filters.search_input = '';
        select?.set('');
        resetFilter();
        break;
      case 'clear-selected':
        selected.clear();
        renderSelection();
        break;
      case 'previous':
      case 'next':
        filters.page += button.dataset.postAction === 'next' ? 1 : -1;
        if (trash) selected.clear();
        else scroller.scrollTop = 0;
        saveState();
        void load();
        break;
      case 'edit':
      case 'preview':
        if (row)
          location.assign(
            (button.dataset.postAction === 'edit'
              ? row.dataset.postEdit
              : row.dataset.postPreview)!,
          );
        break;
      case 'copy':
        if (row) {
          const write = navigator.clipboard?.writeText(location.origin + row.dataset.postUrl);
          const failed = () => showNoteToast('复制失败，请手动复制地址栏中的链接', 'danger');
          if (write) void write.then(() => showNoteToast('已复制文章链接'), failed);
          else failed();
        }
        break;
      case 'rebuild':
      case 'trash':
        if (row) void writePost(row, button.dataset.postAction === 'trash');
        break;
      case 'rebuild-missing':
      case 'rebuild-all':
        void rebuild(button.dataset.postAction === 'rebuild-all');
        break;
      case 'draft-selected':
      case 'trash-selected':
        void batchPosts(button.dataset.postAction === 'draft-selected' ? 'Unpublish' : 'Trash');
        break;
      case 'restore':
      case 'restore-selected': {
        const ids = row ? [Number(row.dataset.postId)] : [...selected];
        if (ids.length === 1)
          void writeTrash('restore_post', ids, '已恢复，文章回到原来的状态', '恢复失败');
        else if (ids.length > 1) void writeTrash('batch_restore_posts', ids, '', '恢复失败');
        break;
      }
      case 'purge':
      case 'purge-selected':
      case 'empty':
        confirmPurge(
          row,
          row ? [Number(row.dataset.postId)] : [...selected],
          button.dataset.postAction === 'empty',
        );
        break;
    }
  },
  { signal },
);

window.addEventListener(
  'pagehide',
  (event) => {
    clearTimeout(debounce);
    pending?.abort();
    menuClose?.();
    dismiss?.();
    saveState();
    if (!event.persisted) life.abort();
  },
  { signal },
);

window.addEventListener(
  'pageshow',
  (event) => {
    if (event.persisted) void load(history.state?.yggAdminScroll);
  },
  { signal },
);

localize();
if (
  saved &&
  (filters.page !== 1 || filters.status !== 'all' || filters.search_query || filters.tag)
)
  void load(history.state?.yggAdminScroll);
else saveState();

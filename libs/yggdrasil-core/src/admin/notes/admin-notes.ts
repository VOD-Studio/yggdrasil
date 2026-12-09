import { showNoteToast } from '../../shared/editor/notes-editor-settings';
import { notesRpc } from '../../shared/editor/notes-editor-state';
import { editorFailure } from '../../shared/editor/notes-editor-transport';
import { mountModal } from '../../shared/ui/modal';
import { bindSelect } from '../shared/admin-controls';

type BatchAction = keyof typeof batchLabels;
const batchLabels = {
  publish: '设为公开',
  unpublish: '设为私密',
  include_knowledge: '收录到 AI 知识库',
  exclude_knowledge: '移出 AI 知识库',
};
type FilterKey = 'published' | 'knowledge' | 'book';
interface Filters {
  q: string;
  kind: string;
  published: string;
  knowledge: string;
  book: string;
  trash: boolean;
  page: number;
  input: string;
}
interface Target {
  id: number;
  expected_version: number;
}

const root = document.querySelector<HTMLElement>('[data-admin-notes]')!;
const field = <T extends HTMLElement>(selector: string) => root.querySelector<T>(selector)!;
const data = <T extends HTMLElement>(name: string) => field<T>(`[data-note-list-${name}]`);
const template = (name: string) => data<HTMLTemplateElement>(name);
const selectRows = () => [...rows.querySelectorAll<HTMLElement>('.admin-notes-selectable')];
const action = (name: string) => data<HTMLButtonElement>(`action="${name}"`);
const lifetime = new AbortController();
const { signal } = lifetime;
const scroll = root.closest<HTMLElement>('[data-vt-scroll="admin-main"]')!;
const navigation = performance.getEntriesByType('navigation')[0] as PerformanceNavigationTiming;
const saved =
  navigation?.type === 'back_forward'
    ? (history.state?.yggAdminNotes as Partial<Filters> | undefined)
    : undefined;
const filters: Filters = {
  page: 1,
  q: '',
  kind: '',
  published: '',
  knowledge: '',
  book: '',
  trash: false,
  input: '',
  ...saved,
};
const controls = new Map<FilterKey, ReturnType<typeof bindSelect>>();
const tabs = field<HTMLElement>('[data-admin-notes-kind]');
const track = tabs.querySelector<HTMLElement>('.segmented')!;
const thumb = track.querySelector<HTMLElement>('.segmented-thumb')!;
const options = [...track.querySelectorAll<HTMLButtonElement>('[data-kind]')];
const search = data<HTMLInputElement>('search');
const batch = data('batch');
const selected = new Set<number>();
let rows = data('rows');
let pending: AbortController | undefined;
let delayedSearch = 0;
let batchBusy = false;
let closeConfirm: (() => void) | undefined;
const restoreBusy = new Set<number>();

function saveHistory() {
  try {
    history.replaceState({ ...history.state, yggAdminNotes: { ...filters } }, '');
  } catch {
    // 当前页筛选仍可用。
  }
}

function localizeRows() {
  const now = new Date();
  const pad = (part: number) => String(part).padStart(2, '0');
  const time = (date: Date) => `${pad(date.getHours())}:${pad(date.getMinutes())}`;
  const monthDay = (date: Date) => `${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
  for (const node of rows.querySelectorAll<HTMLTimeElement>('time[datetime]')) {
    const date = new Date(node.dateTime);
    const year = date.getFullYear();
    const sameYear = year === now.getFullYear();
    node.textContent = node.hasAttribute('data-deleted')
      ? `删除于 ${year}-${monthDay(date)}`
      : sameYear && monthDay(date) === monthDay(now)
        ? time(date)
        : sameYear
          ? monthDay(date)
          : `${year}-${monthDay(date)}`;
  }
}

function markSelection() {
  const choices = selectRows();
  const busy = Boolean(pending || batchBusy);
  for (const row of choices) {
    const checked = selected.has(Number(row.dataset.adminNote));
    row.classList.toggle('is-selected', checked);
    row.querySelector('input')!.checked = checked;
  }
  for (const fieldset of rows.querySelectorAll<HTMLFieldSetElement>('fieldset')) {
    fieldset.disabled = busy;
  }
  const all = rows.querySelector<HTMLInputElement>('[data-note-list-action="select-page"]');
  if (all) all.checked = choices.length > 0 && choices.length === selected.size;
  batch.hidden = selected.size === 0;
  batch.setAttribute('aria-busy', String(batchBusy));
  batch.querySelector('.batch-bar-count')!.textContent = batchBusy
    ? '处理中…'
    : `已选 ${selected.size} 条`;
  for (const button of batch.querySelectorAll('button')) button.disabled = batchBusy;
}

async function load(restoreScroll?: number) {
  pending?.abort();
  closeConfirm?.();
  selected.clear();
  const request = new AbortController();
  pending = request;
  markSelection();
  let skeletonTimer: number | undefined;
  if (!rows.querySelector('[data-admin-note]')) {
    rows.replaceChildren();
    skeletonTimer = window.setTimeout(() => {
      if (pending === request) rows.append(template('loading').content.cloneNode(true));
    }, 150);
  }
  const params = new URLSearchParams({ page: String(filters.page) });
  if (filters.trash) params.set('trash', 'true');
  for (const key of ['q', 'kind', 'published', 'knowledge', 'book'] as const) {
    if (filters[key]) params.set(key, filters[key]);
  }
  try {
    const response = await fetch(`/admin/fragments/notes?${params}`, { signal: request.signal });
    if (!response.ok || response.redirected) throw new Error('笔记列表加载失败');
    const html = document.createElement('template');
    html.innerHTML = await response.text();
    const next = html.content.querySelector<HTMLElement>('[data-note-list-rows]');
    if (!next) throw new Error('笔记列表加载失败');
    if (request.signal.aborted) return;
    rows.replaceWith(next);
    rows = next;
    filters.page = Number(next.dataset.page) || filters.page;
    localizeRows();
    if (restoreScroll !== undefined) scroll.scrollTop = restoreScroll;
    saveHistory();
  } catch {
    if (request.signal.aborted) return;
    const fallback = template('failed').content.firstElementChild!.cloneNode(true) as HTMLElement;
    rows.replaceWith(fallback);
    rows = fallback;
  } finally {
    clearTimeout(skeletonTimer);
    if (pending === request) pending = undefined;
    if (!request.signal.aborted) markSelection();
  }
}

function resetPage() {
  filters.page = 1;
  refreshToolbar();
  saveHistory();
  void load();
}

function activeIndex() {
  return Math.max(
    0,
    options.findIndex((choice) => choice.dataset.kind === filters.kind),
  );
}

function measureThumb() {
  const choice = options[activeIndex()];
  thumb.style.transform = `translate(${choice.offsetLeft}px, ${choice.offsetTop}px)`;
  thumb.style.width = `${choice.offsetWidth}px`;
  thumb.style.height = `${choice.offsetHeight}px`;
  thumb.style.opacity = '1';
  track.dataset.ready = 'true';
}

function refreshToolbar() {
  tabs.hidden = filters.trash;
  data('trash-title').hidden = !filters.trash;
  data('filters').hidden = filters.trash;
  action('trash').setAttribute('aria-pressed', String(filters.trash));
  data('open-trash').hidden = filters.trash;
  data('close-trash').hidden = !filters.trash;
  const active = options[activeIndex()];
  for (const choice of options) {
    const chosen = choice === active;
    choice.tabIndex = chosen ? 0 : -1;
    choice.setAttribute('aria-selected', String(chosen));
    if (chosen) choice.dataset.active = 'true';
    else delete choice.dataset.active;
  }
  if (!filters.trash) measureThumb();
}

const resize = new ResizeObserver(measureThumb);
resize.observe(track);
for (const choice of options) {
  choice.addEventListener(
    'click',
    () => {
      if (filters.kind === choice.dataset.kind) return;
      filters.kind = choice.dataset.kind!;
      resetPage();
    },
    { signal },
  );
}
track.addEventListener(
  'keydown',
  (event) => {
    const active = activeIndex();
    const length = options.length;
    const next =
      event.key === 'Home'
        ? 0
        : event.key === 'End'
          ? length - 1
          : event.key === 'ArrowLeft'
            ? (active + length - 1) % length
            : event.key === 'ArrowRight'
              ? (active + 1) % length
              : -1;
    if (next < 0) return;
    event.preventDefault();
    options[next].focus();
    options[next].click();
  },
  { signal },
);

for (const [key, suffix] of [
  ['published', 'published'],
  ['knowledge', 'knowledge'],
  ['book', 'notebook'],
] as const) {
  const picker = root
    .querySelector(`#admin-notes-${suffix}`)
    ?.closest<HTMLElement>('[data-native-select]');
  if (!picker) continue;
  const control = bindSelect(picker, (value) => {
    filters[key] = value;
    resetPage();
  });
  control.set(filters[key]);
  controls.set(key, control);
}

function commitSearch() {
  clearTimeout(delayedSearch);
  const value = filters.input.trim();
  if (filters.q === value) return;
  filters.q = value;
  resetPage();
}
search.value = filters.input;
search.addEventListener(
  'input',
  () => {
    filters.input = search.value;
    saveHistory();
    clearTimeout(delayedSearch);
    delayedSearch = window.setTimeout(commitSearch, 300);
  },
  { signal },
);
search.addEventListener(
  'keydown',
  (event) => {
    if (event.isComposing || event.keyCode === 229) return;
    if (event.key === 'Enter') commitSearch();
    if (event.key === 'Escape' && search.value) {
      event.preventDefault();
      search.value = filters.input = '';
      commitSearch();
    }
  },
  { signal },
);

function rowTarget(row: HTMLElement): Target {
  return { id: Number(row.dataset.adminNote), expected_version: Number(row.dataset.version) };
}

async function restore(row: HTMLElement, button: HTMLButtonElement) {
  const target = rowTarget(row);
  if (restoreBusy.has(target.id)) return;
  restoreBusy.add(target.id);
  row.setAttribute('aria-busy', 'true');
  button.disabled = true;
  try {
    await notesRpc('act_on_note', { ...target, action: 'restore' }, signal);
    const title = row.querySelector('.admin-notes-title')!.textContent;
    showNoteToast(`已把「${title}」恢复为草稿`);
    await load();
  } catch (error) {
    if (!signal.aborted) showNoteToast(editorFailure('恢复失败', error), 'danger');
  } finally {
    restoreBusy.delete(target.id);
    row.removeAttribute('aria-busy');
    button.disabled = false;
  }
}

async function applyBatch(action: BatchAction) {
  if (pending || batchBusy) return;
  const targets = selectRows()
    .map(rowTarget)
    .filter((row) => selected.has(row.id));
  if (!targets.length) return;
  batchBusy = true;
  markSelection();
  try {
    await notesRpc('batch_act_on_notes', { targets, action }, signal);
    showNoteToast(`已将 ${targets.length} 条笔记${batchLabels[action]}`);
  } catch (error) {
    if (!signal.aborted)
      showNoteToast(editorFailure('批量操作失败，请核对刷新后的状态', error), 'danger');
  } finally {
    if (!signal.aborted) await load();
    batchBusy = false;
    markSelection();
  }
}

function confirmBatch(action: 'publish' | 'include_knowledge') {
  if (closeConfirm || pending || batchBusy || !selected.size) return;
  const overlay = template(`confirm="${action}"`).content.firstElementChild!.cloneNode(
    true,
  ) as HTMLElement;
  const message =
    action === 'publish'
      ? `将公开所选 ${selected.size} 条笔记的当前工作稿，包括尚未发布的修改。AI 知识库收录状态不变。`
      : `将所选 ${selected.size} 条笔记的当前工作稿收录到 AI 知识库，包括尚未发布的修改。公开状态不变；私密笔记仍需知识库授权才能读取。`;
  overlay.querySelector('[data-confirm-desc]')!.textContent = message;
  const close = mountModal(overlay, root, signal, () => {
    closeConfirm = undefined;
  });
  closeConfirm = close;
  overlay.querySelector('[data-confirm-cancel]')!.addEventListener('click', close);
  overlay.querySelector('[data-confirm-apply]')!.addEventListener('click', () => {
    close();
    void applyBatch(action);
  });
}

root.addEventListener(
  'change',
  (event) => {
    if (pending || batchBusy) return;
    const input = event.target as HTMLInputElement;
    if (input.dataset.noteListAction === 'select-page') {
      selected.clear();
      if (input.checked) for (const row of selectRows()) selected.add(rowTarget(row).id);
    } else if (input.dataset.noteListAction === 'select') {
      const row = input.closest<HTMLElement>('[data-admin-note]')!;
      if (input.checked) selected.add(rowTarget(row).id);
      else selected.delete(rowTarget(row).id);
    } else return;
    markSelection();
  },
  { signal },
);
root.addEventListener(
  'click',
  (event) => {
    const button = (event.target as Element).closest<HTMLButtonElement>('button');
    if (!button) return;
    if (button.hasAttribute('data-retry') && rows.contains(button)) {
      void load();
      return;
    }
    switch (button.dataset.noteListAction) {
      case 'new':
        location.assign('/admin/notes/new');
        break;
      case 'trash':
        filters.trash = !filters.trash;
        resetPage();
        break;
      case 'reset':
        search.value =
          filters.input =
          filters.q =
          filters.published =
          filters.knowledge =
          filters.book =
            '';
        for (const control of controls.values()) control.set('');
        resetPage();
        break;
      case 'previous':
      case 'next':
        filters.page += button.dataset.noteListAction === 'next' ? 1 : -1;
        saveHistory();
        void load();
        break;
      case 'cancel':
        selected.clear();
        markSelection();
        break;
      case 'restore': {
        const row = button.closest<HTMLElement>('[data-admin-note]')!;
        void restore(row, button);
        break;
      }
      case 'unpublish':
      case 'exclude_knowledge':
        void applyBatch(button.dataset.noteListAction);
        break;
      case 'publish':
      case 'include_knowledge':
        confirmBatch(button.dataset.noteListAction);
        break;
    }
  },
  { signal },
);

function bindQuickNote() {
  const composer = field<HTMLFormElement>('[data-admin-quick]');
  const body = composer.querySelector('textarea')!;
  const tags = composer.querySelector('input')!;
  const submit = composer.querySelector('button')!;
  const banner = field('[data-quick-recovery]');
  const key = `ygg.note-draft.${root.dataset.adminNotes}.quick`;
  const cacheError = field('[data-quick-cache-error]');
  let busy = false;
  let recovery: string | undefined;
  let leaving = false;
  let composing = false;

  try {
    const value: unknown = JSON.parse(sessionStorage.getItem(key) ?? 'null');
    if (typeof value === 'string' && value !== '') recovery = value;
  } catch {
    // 无法读取副本时仍可记笔记。
  }

  function flush() {
    if (recovery !== undefined) return;
    try {
      if (body.value) sessionStorage.setItem(key, JSON.stringify(body.value));
      else sessionStorage.removeItem(key);
      cacheError.hidden = true;
    } catch {
      cacheError.hidden = false;
    }
  }

  function render() {
    const recovering = recovery !== undefined;
    banner.hidden = !recovering;
    tags.disabled = body.disabled = recovering;
    submit.disabled = recovering || busy || !body.value.trim();
    submit.textContent = busy ? '保存中…' : '记下';
    flush();
  }

  async function save() {
    if (submit.disabled) return;
    const content = body.value;
    const tagValues = tags.value
      .split(/[,，]/)
      .map((tag) => tag.trim())
      .filter(Boolean);
    busy = true;
    render();
    try {
      const saved = await notesRpc<{ id: number }>(
        'save_note',
        {
          draft: {
            id: null,
            expected_version: null,
            kind: 'moment',
            title: '',
            content_md: content,
            tags: tagValues,
            notebook_ids: [],
          },
          before_notebooks: null,
        },
        signal,
      );
      if (signal.aborted) return;
      const href = `/admin/notes/edit/${saved.id}`;
      tags.value = '';
      if (body.value === content) {
        body.value = '';
        flush();
        leaving = true;
        location.assign(href);
      } else {
        field('[data-quick-saved]').hidden = false;
        field<HTMLAnchorElement>('[data-quick-saved-link]').href = href;
        void load();
      }
    } catch (error) {
      if (!signal.aborted) showNoteToast(editorFailure('保存失败', error), 'danger');
    } finally {
      busy = false;
      render();
    }
  }

  body.addEventListener('input', render, { signal });
  for (const [name, active] of [
    ['compositionstart', true],
    ['compositionend', false],
  ] as const)
    body.addEventListener(
      name,
      () => {
        composing = active;
      },
      { signal },
    );
  body.addEventListener(
    'keydown',
    (event) => {
      if (composing || event.isComposing || event.keyCode === 229) return;
      if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) {
        event.preventDefault();
        void save();
      }
    },
    { signal },
  );
  composer.addEventListener(
    'submit',
    (event) => {
      event.preventDefault();
      void save();
    },
    { signal },
  );
  banner.addEventListener(
    'click',
    (event) => {
      const button = (event.target as Element).closest<HTMLButtonElement>('[data-quick-action]');
      if (!button) return;
      if (button.dataset.quickAction === 'restore') body.value = recovery ?? '';
      recovery = undefined;
      render();
    },
    { signal },
  );
  document.addEventListener(
    'click',
    (event) => {
      if (
        event.defaultPrevented ||
        event.button !== 0 ||
        event.ctrlKey ||
        event.metaKey ||
        event.shiftKey ||
        event.altKey
      )
        return;
      if (!body.value && !busy) return;
      const link = (event.target as Element).closest<HTMLAnchorElement>('a[href]');
      const route = link && new URL(link.href);
      const newNote = (event.target as Element).closest('[data-note-list-action="new"]');
      if (
        !newNote &&
        (!route ||
          link.download ||
          (link.target && link.target !== '_self') ||
          route.origin !== location.origin ||
          (route.pathname === location.pathname && route.search === location.search))
      )
        return;
      flush();
      if (
        !confirm('还有未保存内容，或保存 / 上传尚未完成。确定离开？本地恢复副本不等于保存成功。')
      ) {
        event.preventDefault();
        event.stopImmediatePropagation();
        return;
      }
      leaving = true;
      window.setTimeout(() => {
        leaving = false;
      }, 1000);
    },
    { capture: true, signal },
  );
  window.addEventListener(
    'beforeunload',
    (event) => {
      flush();
      if (leaving || (!body.value && !busy)) return;
      event.preventDefault();
      event.returnValue = '';
    },
    { signal },
  );
  render();
}

bindQuickNote();
refreshToolbar();
localizeRows();
saveHistory();
if (
  filters.page !== 1 ||
  filters.q ||
  filters.kind ||
  filters.trash ||
  filters.published ||
  filters.knowledge ||
  filters.book
) {
  const previous = history.state?.yggAdminScroll;
  void load(typeof previous === 'number' ? previous : undefined);
}
window.addEventListener(
  'pagehide',
  (event) => {
    saveHistory();
    if (event.persisted) return;
    clearTimeout(delayedSearch);
    resize.disconnect();
    pending?.abort();
    lifetime.abort();
  },
  { signal },
);

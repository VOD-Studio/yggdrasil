import { showNoteToast } from '../../shared/editor/notes-editor-settings';
import { notesRpc } from '../../shared/editor/notes-editor-state';
import { editorFailure } from '../../shared/editor/notes-editor-transport';
import { mountModal } from '../../shared/ui/modal';
import { type NotebookEntry, openNotebookPicker } from './admin-notebook-picker';

const root = document.querySelector<HTMLElement>('[data-admin-notebooks]')!;
const life = new AbortController();
const { signal } = life;
const field = <T extends HTMLElement>(selector: string) => root.querySelector<T>(selector)!;
const template = (name: string) => field<HTMLTemplateElement>(`[data-book-${name}]`);
const clone = (name: string) =>
  template(name).content.firstElementChild!.cloneNode(true) as HTMLElement;
let gridRoot = field('[data-book-grid-root]');
let archived = gridRoot.dataset.archived === 'true';
let editor = gridRoot.querySelector<HTMLElement>('[data-book-editor]');
let selection = Number(editor?.dataset.bookEditorId) || undefined;
let pending: AbortController | undefined;
let editorLife: AbortController | undefined;

function markSelection() {
  for (const item of gridRoot.querySelectorAll<HTMLButtonElement>('[data-book-id]'))
    item.setAttribute('aria-pressed', String(Number(item.dataset.bookId) === selection));
}

async function fragment(url: string, selector: string, request: AbortController) {
  const response = await fetch(url, { signal: request.signal, cache: 'no-store' });
  if (!response.ok || response.redirected) throw new Error('服务暂时不可用');
  const html = document.createElement('template');
  html.innerHTML = await response.text();
  const selected = html.content.querySelector<HTMLElement>(selector);
  if (!selected) throw new Error('服务暂时不可用');
  request.signal.throwIfAborted();
  return selected;
}

function beginRequest() {
  pending?.abort();
  pending = new AbortController();
  return pending;
}

function mount(next: HTMLElement) {
  editorLife?.abort();
  editorLife = new AbortController();
  if (editor !== next) editor?.replaceWith(next);
  editor = next;
  bindEditor(next, editorLife.signal);
}

async function choose(id: number) {
  const request = beginRequest();
  selection = id;
  markSelection();
  try {
    mount(await fragment(`/admin/fragments/notebooks/${id}`, '[data-book-editor]', request));
  } catch {
    if (!request.signal.aborted) mount(clone('editor-error'));
  } finally {
    if (pending === request) pending = undefined;
  }
}

async function refresh(keepEditor = false, created?: { known: Set<number>; title: string }) {
  const request = beginRequest();
  const url = new URL('/admin/fragments/notebooks', location.href);
  url.searchParams.set('archived', String(archived));
  if (selection) url.searchParams.set('selected', String(selection));
  try {
    const next = await fragment(url.href, '[data-book-grid-root]', request);
    const nextEditor = next.querySelector<HTMLElement>('[data-book-editor]');
    const matched = nextEditor?.dataset.bookEditorId === editor?.dataset.bookEditorId;
    if (keepEditor && editor && nextEditor && matched) {
      const preserve = ['.admin-notebooks-list', '[data-book-known]'];
      for (const selector of preserve) {
        const before = gridRoot.querySelector(selector);
        const after = next.querySelector(selector);
        if (before && after) before.replaceWith(after);
      }
    } else {
      editorLife?.abort();
      gridRoot.replaceWith(next);
      gridRoot = next;
      editor = nextEditor;
      selection = Number(nextEditor?.dataset.bookEditorId) || undefined;
      if (nextEditor) mount(nextEditor);
    }
    if (created) {
      const fresh = [...gridRoot.querySelectorAll<HTMLButtonElement>('[data-book-id]')].filter(
        (row) => !created.known.has(Number(row.dataset.bookId)),
      );
      const id = Number(
        (
          fresh.find(
            (row) => row.querySelector('.admin-notebook-item-title')!.textContent === created.title,
          ) ?? fresh[0]
        )?.dataset.bookId,
      );
      if (id && id !== selection) await choose(id);
    }
    markSelection();
  } catch (cause) {
    if (!request.signal.aborted) showNoteToast(editorFailure('笔记本加载失败', cause), 'danger');
  } finally {
    if (pending === request) pending = undefined;
  }
}

function entryState(row: NotebookEntry) {
  if (row.trashed) return '在回收站 · 访客不可见';
  if (!row.published) return '私密草稿 · 访客不可见';
  return row.ahead ? '已发布 · 有未发布修改' : '已发布';
}

function bindEditor(section: HTMLElement, lifetime: AbortSignal) {
  const get = <T extends HTMLElement>(selector: string) => section.querySelector<T>(selector)!;
  const action = (name: string) => get<HTMLButtonElement>(`[data-book-action="${name}"]`);
  const title = get<HTMLInputElement>('#notebook-title');
  if (!title) return;
  const description = get<HTMLTextAreaElement>('#notebook-description');
  const visibility = action('public');
  const save = action('save');
  const id = Number(section.dataset.bookEditorId) || null;
  const order = get<HTMLOListElement>('[data-book-order]');
  const submittedFields = () => ({
    title: title.value,
    description: description.value,
    is_public: visibility.getAttribute('aria-checked') === 'true',
  });
  const orderNodes = () =>
    order ? [...order.querySelectorAll<HTMLLIElement>('[data-book-entry]')] : [];
  const orderedIds = () => orderNodes().map((row) => Number(row.dataset.bookEntry));
  let original = submittedFields();
  let originalOrder = orderedIds();
  let isBusy = false;
  let moved: number | undefined;
  let confirmClose: (() => void) | undefined;
  let pickerOpen = false;
  let fetchingOrder = false;
  let orderEdited = false;
  let renderedBusy: boolean | undefined;

  const metadataDirty = () => {
    const current = submittedFields();
    return (
      current.title !== original.title ||
      current.description !== original.description ||
      current.is_public !== original.is_public
    );
  };
  const orderDirty = () => {
    const current = orderedIds();
    return (
      current.length !== originalOrder.length ||
      current.some((id, index) => id !== originalOrder[index])
    );
  };

  function resizeOrder() {
    const rows = orderNodes();
    for (const [index, row] of rows.entries()) {
      row.querySelector('.admin-notebook-row-n')!.textContent = String(index + 1).padStart(2, '0');
      if (Number(row.dataset.bookEntry) === moved) row.dataset.moved = 'true';
      else delete row.dataset.moved;
      const [up, down] = row.querySelectorAll<HTMLButtonElement>('[data-book-shift]');
      up.disabled = isBusy || index === 0;
      down.disabled = isBusy || index + 1 === rows.length;
    }
  }

  function render(updateOrder = false) {
    if (updateOrder) orderEdited = orderDirty();
    const dirty = metadataDirty() || orderEdited;
    save.disabled = isBusy || !title.value.trim() || (id !== null && !dirty);
    save.textContent = isBusy ? '保存中…' : id === null ? '创建笔记本' : dirty ? '保存' : '已保存';
    for (const name of ['pick', 'restore', 'confirm-archive'] as const) {
      const control = action(name);
      if (control) control.disabled = isBusy;
    }
    if (updateOrder || renderedBusy !== isBusy) {
      renderedBusy = isBusy;
      resizeOrder();
    }
  }

  function showRows(entries: NotebookEntry[]) {
    order.replaceChildren();
    for (const entry of entries) {
      const row = clone('order-row');
      row.dataset.bookEntry = String(entry.id);
      row.querySelector('.admin-notebook-row-title')!.textContent = entry.title;
      row.querySelector('.admin-notebook-row-state')!.textContent = entryState(entry);
      for (const shift of row.querySelectorAll<HTMLButtonElement>('[data-book-shift]')) {
        const label = `${shift.dataset.bookShift}「${entry.title}」`;
        shift.setAttribute('aria-label', label);
        shift.nextElementSibling!.textContent = label;
      }
      order.append(row);
    }
    get('[data-book-order-error]').hidden = true;
    get('[data-book-order-empty]').hidden = entries.length > 0;
    order.hidden = entries.length === 0;
    render(true);
  }

  function updateCount(entries: NotebookEntry[]) {
    const book = gridRoot.querySelector<HTMLElement>(`[data-book-id="${id}"] [data-book-count]`);
    if (book) {
      const state = book.textContent?.split(' · ')[1] ?? '';
      book.textContent = `${entries.filter((item) => !item.trashed).length} 篇 · ${state}`;
    }
  }

  async function readOrder() {
    if (id === null || fetchingOrder) return;
    fetchingOrder = true;
    const notice = get('[data-book-order-error]');
    const retry = notice.querySelector<HTMLButtonElement>('[data-retry]')!;
    retry.disabled = true;
    try {
      const rows = await notesRpc<NotebookEntry[]>('notebook_order', { id }, lifetime);
      if (lifetime.aborted) return;
      originalOrder = rows.map((row) => row.id);
      moved = undefined;
      showRows(rows);
      updateCount(rows);
    } catch {
      if (!lifetime.aborted) notice.hidden = false;
    } finally {
      fetchingOrder = false;
      retry.disabled = false;
    }
  }

  async function submit() {
    if (save.disabled) return;
    const metadata = metadataDirty() || id === null;
    const orderChanged = orderDirty();
    const draft = submittedFields();
    const orderSnapshot = orderedIds();
    const known = new Set(
      [
        ...(gridRoot
          .querySelector<HTMLTemplateElement>('[data-book-known]')
          ?.content.querySelectorAll<HTMLElement>('[data-known-id]') ?? []),
      ].map((span) => Number(span.dataset.knownId)),
    );
    isBusy = true;
    render();
    try {
      if (metadata) {
        await notesRpc(
          'save_notebook',
          {
            input: { id, ...draft, note_ids: id && orderChanged ? orderSnapshot : null },
          },
          signal,
        );
      } else if (orderChanged) {
        await notesRpc('reorder_notebook', { id, note_ids: orderSnapshot }, signal);
      }
      showNoteToast(id === null ? '笔记本已创建' : '笔记本已保存');
      if (lifetime.aborted) return;
      original = { ...draft, title: draft.title.trim() };
      if (title.value === draft.title) title.value = original.title;
      if (orderChanged) {
        originalOrder = orderSnapshot;
        moved = undefined;
      }
      if (id === null) archived = false;
      await refresh(id !== null, id === null ? { known, title: original.title } : undefined);
    } catch (cause) {
      if (!signal.aborted) showNoteToast(editorFailure('保存失败', cause), 'danger');
      if (!lifetime.aborted && id) void readOrder();
    } finally {
      isBusy = false;
      if (!lifetime.aborted) render(true);
    }
  }

  async function setArchived(archive: boolean) {
    if (id === null || isBusy) return;
    isBusy = true;
    render();
    try {
      await notesRpc('archive_notebook', { id, archived: archive }, signal);
      showNoteToast(archive ? '已归档，公开目录不再显示' : '已恢复，目录保持私密');
      if (!lifetime.aborted) {
        selection = undefined;
        await refresh();
      }
    } catch (cause) {
      if (!signal.aborted) showNoteToast(editorFailure('操作失败', cause), 'danger');
    } finally {
      isBusy = false;
      if (!lifetime.aborted) render();
    }
  }

  function picker() {
    if (id === null || pickerOpen || isBusy) return;
    pickerOpen = true;
    openNotebookPicker(
      section,
      lifetime,
      { id, title: original.title, public: original.is_public },
      () => {
        pickerOpen = false;
      },
      (busy) => {
        isBusy = busy;
        if (!lifetime.aborted) render();
      },
      ({ added, entries }) => {
        const byId = new Map(entries.map((entry) => [entry.id, entry]));
        const draft = orderDirty()
          ? orderedIds()
              .flatMap((id) => {
                const entry = byId.get(id);
                byId.delete(id);
                return entry ?? [];
              })
              .concat([...byId.values()])
          : entries;
        originalOrder = entries.map((entry) => entry.id);
        updateCount(entries);
        showRows(draft);
        showNoteToast(added === 0 ? '所选笔记已在目录中' : `已加入 ${added} 篇笔记`);
      },
    );
  }

  for (const input of [title, description])
    input.addEventListener('input', () => render(), { signal: lifetime });
  section.addEventListener(
    'click',
    (event) => {
      const clicked = (event.target as Element).closest<HTMLButtonElement>('button');
      if (!clicked || clicked.disabled) return;
      if (clicked.hasAttribute('data-retry')) {
        if (id !== null && clicked.closest('[data-book-order-error]')) void readOrder();
        return;
      }
      const move = clicked.dataset.bookShift;
      if (move) {
        const row = clicked.closest<HTMLLIElement>('[data-book-entry]')!;
        if (move === '上移') row.previousElementSibling?.before(row);
        else row.nextElementSibling?.after(row);
        moved = Number(row.dataset.bookEntry);
        render(true);
        return;
      }
      switch (clicked.dataset.bookAction) {
        case 'public':
          visibility.setAttribute(
            'aria-checked',
            String(visibility.getAttribute('aria-checked') !== 'true'),
          );
          render();
          break;
        case 'save':
          void submit();
          break;
        case 'pick':
          picker();
          break;
        case 'restore':
          void setArchived(false);
          break;
        case 'confirm-archive':
          if (!confirmClose) {
            const overlay = clone('archive-confirm');
            const close = mountModal(
              overlay,
              section.parentElement!,
              lifetime,
              () => {
                confirmClose = undefined;
              },
              section.nextSibling,
            );
            confirmClose = close;
            overlay
              .querySelector('[data-book-action="cancel-archive"]')!
              .addEventListener('click', close);
            overlay.querySelector('[data-book-action="archive"]')!.addEventListener('click', () => {
              close();
              void setArchived(true);
            });
          }
          break;
      }
    },
    { signal: lifetime },
  );
  render();
}

root.addEventListener(
  'click',
  (event) => {
    const clicked = (event.target as Element).closest<HTMLButtonElement>('button');
    if (!clicked || clicked.disabled) return;
    if (clicked.dataset.bookTab) {
      const toArchived = clicked.dataset.bookTab === 'archived';
      if (archived === toArchived && editor?.dataset.new !== 'true') return;
      archived = toArchived;
      selection = undefined;
      void refresh();
    } else if (clicked.dataset.bookId) {
      const id = Number(clicked.dataset.bookId);
      if (Number(editor?.dataset.bookEditorId) !== id) void choose(id);
    } else if (clicked.dataset.bookAction === 'new') {
      pending?.abort();
      if (!editor) return;
      selection = undefined;
      gridRoot.querySelector<HTMLElement>('[data-book-grid]')!.hidden = false;
      gridRoot.querySelector<HTMLElement>('[data-book-empty]')!.hidden = true;
      mount(clone('editor-new'));
      markSelection();
    } else if (clicked.dataset.bookAction === 'cancel-new') {
      mount(clone('editor-blank'));
      if (gridRoot.dataset.size === '0') {
        gridRoot.querySelector<HTMLElement>('[data-book-grid]')!.hidden = true;
        gridRoot.querySelector<HTMLElement>('[data-book-empty]')!.hidden = false;
      }
    } else if (clicked.hasAttribute('data-retry')) {
      if (clicked.closest('[data-book-order-error], .notebook-picker')) return;
      if (selection) void choose(selection);
      else void refresh();
    }
  },
  { signal },
);

if (editor) mount(editor);
window.addEventListener(
  'pagehide',
  (event) => {
    if (event.persisted) return;
    editorLife?.abort();
    pending?.abort();
    life.abort();
  },
  { signal },
);

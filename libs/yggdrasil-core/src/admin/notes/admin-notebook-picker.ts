import { notesRpc } from '../../shared/editor/notes-editor-state';
import { editorFailure } from '../../shared/editor/notes-editor-transport';
import { mountModal } from '../../shared/ui/modal';

interface Candidate {
  id: number;
  title: string;
  kind: 'moment' | 'topic';
  published: boolean;
  joined: boolean;
  at_limit: boolean;
}

export interface NotebookEntry {
  id: number;
  title: string;
  published: boolean;
  ahead: boolean;
  trashed: boolean;
}

interface Added {
  added: number;
  entries: NotebookEntry[];
}

const PAGE = 20;
const LIMIT = 100;
const available = (note: Candidate) => !note.joined && !note.at_limit;

export function openNotebookPicker(
  editor: HTMLElement,
  outside: AbortSignal,
  book: { id: number; title: string; public: boolean },
  onClose: () => void,
  onBusy: (busy: boolean) => void,
  added: (result: Added) => void,
) {
  const model = document.querySelector<HTMLTemplateElement>('[data-book-picker]')!;
  const overlay = model.content.firstElementChild!.cloneNode(true) as HTMLElement;
  const get = <T extends HTMLElement>(selector: string) => overlay.querySelector<T>(selector)!;
  const data = (name: string) => get<HTMLElement>(`[data-picker-${name}]`);
  const button = (name: string) => get<HTMLButtonElement>(`[data-picker-action="${name}"]`);
  const life = new AbortController();
  const { signal } = life;
  const view = get<HTMLUListElement>('.notebook-picker-list');
  const query = get<HTMLInputElement>('input[type=search]');
  const pager = data('pager');
  const selectPage = pager.querySelector<HTMLInputElement>('input')!;
  const tabs = get<HTMLElement>('.segmented');
  const thumb = get<HTMLElement>('.segmented-thumb');
  const choices = [...tabs.querySelectorAll<HTMLButtonElement>('[data-picker-mode]')];
  const selected = new Map<number, Candidate>();
  let mode = 'all';
  let page = 1;
  let total = 0;
  let notes: Candidate[] = [];
  let chosenQuery = '';
  let debounce = 0;
  let pending: AbortController | undefined;
  let fetching = true;
  let applying = false;
  let error = false;
  let savedError = '';

  function dispose() {
    life.abort();
    pending?.abort();
    clearTimeout(debounce);
    resize.disconnect();
    outside.removeEventListener('abort', dispose);
    onClose();
  }

  outside.addEventListener('abort', dispose, { once: true });
  data('title').textContent = `添加到「${book.title}」`;
  data('public').hidden = !book.public;
  const close = mountModal(
    overlay,
    editor,
    outside,
    dispose,
    editor.querySelector('.admin-notebook-order'),
    () => !applying,
  );
  const resize = new ResizeObserver(measure);
  resize.observe(tabs);

  const displayed = () => (mode === 'selected' ? [...selected.values()] : notes);
  const loading = () => mode !== 'selected' && (fetching || query.value.trim() !== chosenQuery);
  const busy = () => applying || loading();

  function measure() {
    const active = choices.find((choice) => choice.dataset.pickerMode === mode)!;
    thumb.style.transform = `translate(${active.offsetLeft}px, ${active.offsetTop}px)`;
    thumb.style.width = `${active.offsetWidth}px`;
    thumb.style.height = `${active.offsetHeight}px`;
    thumb.style.opacity = '1';
    tabs.dataset.ready = 'true';
  }

  function displayNotes() {
    const skeleton = get<HTMLTemplateElement>('[data-picker-row]');
    const visible = !loading() && !error;
    view.hidden = !visible;
    if (!visible) return;
    const rows = displayed();
    const prior = new Map(
      [...view.querySelectorAll<HTMLLIElement>('[data-candidate-id]')].map((row) => [
        Number(row.dataset.candidateId),
        row,
      ]),
    );
    for (const [index, note] of rows.entries()) {
      let row = prior.get(note.id);
      if (!row || (available(note) && !row.querySelector('input'))) {
        const replacement = skeleton.content.firstElementChild!.cloneNode(true) as HTMLLIElement;
        row?.replaceWith(replacement);
        row = replacement;
        row.dataset.candidateId = String(note.id);
      }
      prior.delete(note.id);
      const label = row.querySelector<HTMLElement>('.notebook-picker-row')!;
      label.querySelector('.notebook-picker-row-title')!.textContent = note.title;
      label.querySelector('.admin-notebook-hint')!.textContent =
        `${note.kind === 'topic' ? '主题笔记' : '随记'} · ${note.published ? '已发布' : '私密'}`;
      label.classList.toggle('is-selected', selected.has(note.id));
      if (available(note)) {
        const input = row.querySelector<HTMLInputElement>('input')!;
        input.setAttribute('aria-label', `选择笔记「${note.title}」`);
        input.dataset.pickId = String(note.id);
        input.checked = selected.has(note.id);
        input.disabled = applying || (selected.size >= LIMIT && !input.checked);
      } else if (label.tagName === 'LABEL') {
        const blocked = document.createElement('div');
        blocked.className = label.className;
        const detail = document.createElement('span');
        detail.className = 'admin-notebook-hint';
        detail.textContent = note.joined ? '已加入' : '已达收录上限';
        blocked.append(label.querySelector('.notebook-picker-row-copy')!, detail);
        label.replaceWith(blocked);
      }
      if (row !== view.children[index]) view.insertBefore(row, view.children[index] ?? null);
    }
    for (const row of prior.values()) row.remove();
  }

  function render() {
    for (const choice of choices) {
      const active = choice.dataset.pickerMode === mode;
      choice.setAttribute('aria-checked', String(active));
      choice.tabIndex = active ? 0 : -1;
      if (active) choice.dataset.active = 'true';
      else delete choice.dataset.active;
    }
    measure();
    data('search').hidden = mode === 'selected';
    query.disabled = applying;
    data('body').setAttribute('aria-busy', String(loading()));
    const reading = loading();
    const status = data('status');
    status.hidden = !reading && (error || displayed().length > 0);
    status.textContent = reading
      ? '正在读取笔记…'
      : mode === 'selected'
        ? '还没有勾选笔记。'
        : chosenQuery
          ? '没有符合条件的笔记。'
          : mode === 'missing'
            ? '没有未加入的笔记。'
            : '还没有笔记。';
    data('error').hidden = !error;
    displayNotes();
    pager.hidden = mode === 'selected' || error || total === 0;
    const eligible = displayed().filter(available);
    const checked = eligible.filter((row) => selected.has(row.id)).length;
    const remaining = eligible.length - checked;
    selectPage.checked = eligible.length > 0 && remaining === 0;
    selectPage.indeterminate = checked > 0 && remaining > 0;
    selectPage.disabled =
      busy() || !eligible.length || (checked === 0 && remaining > LIMIT - selected.size);
    const pages = Math.max(1, Math.ceil(total / PAGE));
    pager.querySelector<HTMLElement>('.table-pager-controls')!.hidden = pages <= 1;
    pager.querySelector('.table-pager-range')!.textContent =
      pages > 1
        ? `第 ${(page - 1) * PAGE + 1}–${Math.min(page * PAGE, total)} 篇，共 ${total} 篇`
        : `共 ${total} 篇`;
    pager.querySelector('.table-pager-page')!.textContent = `${page} / ${pages}`;
    button('previous').disabled = page <= 1 || busy();
    button('next').disabled = page >= pages || busy();
    const cap = remaining > LIMIT - selected.size || selected.size === LIMIT;
    data('count').textContent = `已选 ${selected.size} 篇${cap ? '，本次最多 100 篇' : ''}`;
    data('add-error').hidden = !savedError;
    data('add-error').textContent = savedError;
    button('cancel').disabled = button('close').disabled = applying;
    const insert = button('insert');
    insert.disabled = applying || selected.size === 0;
    insert.querySelector<HTMLElement>('.btn-spinner')!.hidden = !applying;
    if (applying) insert.setAttribute('aria-busy', 'true');
    else insert.removeAttribute('aria-busy');
  }

  async function load() {
    pending?.abort();
    error = false;
    if (mode === 'selected') {
      fetching = false;
      render();
      return;
    }
    const controller = new AbortController();
    pending = controller;
    fetching = true;
    render();
    try {
      const result = await notesRpc<{ notes: Candidate[]; total: number }>(
        'notebook_candidates',
        { id: book.id, query: chosenQuery, page, only_missing: mode === 'missing' },
        controller.signal,
      );
      if (controller.signal.aborted) return;
      notes = result.notes;
      total = result.total;
      const max = Math.max(1, Math.ceil(total / PAGE));
      if (page > max) {
        page = max;
        void load();
        return;
      }
    } catch {
      if (!controller.signal.aborted) error = true;
    } finally {
      if (pending === controller && !controller.signal.aborted) {
        fetching = false;
        render();
      }
    }
  }

  function setMode(value: string) {
    if (mode === value || applying) return;
    mode = value;
    page = 1;
    void load();
  }

  async function submit() {
    if (applying || !selected.size) return;
    applying = true;
    savedError = '';
    render();
    onBusy(true);
    try {
      const result = await notesRpc<Added>(
        'add_notebook_notes',
        { id: book.id, note_ids: [...selected.keys()] },
        signal,
      );
      if (signal.aborted) return;
      applying = false;
      added(result);
      onBusy(false);
      close();
    } catch (cause) {
      if (!signal.aborted) savedError = editorFailure('加入失败', cause);
    } finally {
      applying = false;
      onBusy(false);
      if (!signal.aborted) render();
    }
  }

  query.addEventListener(
    'input',
    () => {
      clearTimeout(debounce);
      render();
      debounce = window.setTimeout(() => {
        if (query.value.trim() === chosenQuery) return;
        chosenQuery = query.value.trim();
        page = 1;
        void load();
      }, 300);
    },
    { signal },
  );
  query.addEventListener(
    'keydown',
    (event) => {
      if (event.isComposing || event.keyCode === 229 || event.key !== 'Enter') return;
      clearTimeout(debounce);
      if (query.value.trim() === chosenQuery) return;
      chosenQuery = query.value.trim();
      page = 1;
      void load();
    },
    { signal },
  );
  tabs.addEventListener(
    'keydown',
    (event) => {
      if (applying || event.isComposing) return;
      const index = choices.findIndex((choice) => choice.dataset.pickerMode === mode);
      const count = choices.length;
      const next =
        event.key === 'Home'
          ? 0
          : event.key === 'End'
            ? count - 1
            : event.key === 'ArrowLeft'
              ? (index + count - 1) % count
              : event.key === 'ArrowRight'
                ? (index + 1) % count
                : -1;
      if (next < 0) return;
      event.preventDefault();
      choices[next].focus();
      setMode(choices[next].dataset.pickerMode!);
    },
    { signal },
  );
  overlay.addEventListener(
    'change',
    (event) => {
      const input = event.target;
      if (!(input instanceof HTMLInputElement) || busy()) return;
      if (input === selectPage) {
        const choices = displayed().filter(available);
        const missing = choices.filter((note) => !selected.has(note.id)).length;
        const check = input.checked && missing <= LIMIT - selected.size;
        for (const note of choices) {
          if (check) selected.set(note.id, note);
          else selected.delete(note.id);
        }
      } else if (input.dataset.pickId) {
        const id = Number(input.dataset.pickId);
        const note = displayed().find((item) => item.id === id);
        if (!input.checked) selected.delete(id);
        else if (note && available(note) && selected.size < LIMIT) selected.set(id, note);
      } else return;
      savedError = '';
      render();
    },
    { signal },
  );
  overlay.addEventListener(
    'click',
    (event) => {
      const pressed = (event.target as Element).closest<HTMLButtonElement>('button');
      if (!pressed || applying) return;
      if (pressed.dataset.pickerMode) setMode(pressed.dataset.pickerMode);
      else if (pressed.hasAttribute('data-retry')) void load();
      else if (pressed.dataset.pickerAction === 'insert') void submit();
      else if (
        pressed.dataset.pickerAction === 'cancel' ||
        pressed.dataset.pickerAction === 'close'
      )
        close();
      else if (
        pressed.dataset.pickerAction === 'previous' ||
        pressed.dataset.pickerAction === 'next'
      ) {
        if (busy()) return;
        page += pressed.dataset.pickerAction === 'next' ? 1 : -1;
        void load();
      }
    },
    { signal },
  );
  void load();
}

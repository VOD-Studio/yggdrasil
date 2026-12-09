import { assetUrl } from '@yggdrasil/shared';
import { mountModal } from '../ui/modal';
import {
  type NoteAction,
  type NotesEditorState,
  notesRpc,
  type SavedNote,
} from './notes-editor-state';

interface Notebook {
  id: number;
  title: string;
  archived_at: string | null;
}

interface Revision {
  version: number;
  title: string;
  created_at: string;
}

function element<K extends keyof HTMLElementTagNameMap>(tag: K, className: string, text = '') {
  const value = document.createElement(tag);
  value.className = className;
  if (text) value.textContent = text;
  return value;
}

function appendStyle(path: string) {
  const href = new URL(assetUrl(path), location.href).href;
  if (
    [...document.head.querySelectorAll<HTMLLinkElement>('link[rel="stylesheet"]')].some(
      (link) => link.href === href,
    )
  )
    return;
  const link = element('link', '');
  link.rel = 'stylesheet';
  link.href = href;
  document.head.append(link);
}

function previewTitle(note: SavedNote) {
  return note.title.trim()
    ? note.title
    : [...note.summary.trim()].slice(0, 48).join('') ||
        (note.kind === 'topic' ? '主题笔记' : '随记');
}

export function showNoteToast(message: string, tone: 'info' | 'success' | 'danger' = 'success') {
  const target = document.querySelector('[data-note-toasts]')!;
  const template = document.querySelector<HTMLTemplateElement>(`[data-note-toast="${tone}"]`)!;
  const node = template.content.firstElementChild!.cloneNode(true) as HTMLElement;
  node.querySelector('.toast-message')!.textContent = message;
  target.append(node);
  while (target.children.length > 3) target.firstElementChild?.remove();
  const dismiss = () => {
    if (node.dataset.leaving) return;
    node.dataset.leaving = 'true';
    window.setTimeout(() => node.remove(), 180);
  };
  node.querySelector('button')!.addEventListener('click', dismiss);
  window.setTimeout(dismiss, tone === 'danger' ? 6000 : 3600);
}

export function mountNoteSettings(
  target: HTMLElement,
  state: NotesEditorState,
  close: () => void,
  trashed: () => void,
  initial?: {
    books: Notebook[] | null;
    history: Revision[] | null;
    version: number | undefined;
  },
) {
  const template = document.querySelector<HTMLTemplateElement>('[data-note-settings-template]')!;
  target.replaceChildren(template.content.cloneNode(true));
  const panel = target.querySelector<HTMLElement>('.note-drawer')!;
  const field = (name: string) => panel.querySelector<HTMLElement>(`[data-panel-${name}]`)!;
  const action = (name: string) =>
    panel.querySelector<HTMLButtonElement>(`[data-panel-action="${name}"]`)!;
  const lifetime = new AbortController();
  const { signal } = lifetime;
  const booksSlot = field('books');
  const history = field('history');
  const hint = field('history-hint');
  const preview = panel.querySelector<HTMLDialogElement>('[data-note-history-preview]')!;
  const previewMessage = preview.querySelector<HTMLElement>('[data-note-history-preview-message]')!;
  const previewContent = preview.querySelector<HTMLElement>('[data-note-history-preview-content]')!;
  const previewRetry = preview.querySelector<HTMLButtonElement>(
    '[data-note-setting="reload-preview"]',
  )!;
  const trashTemplate = panel.querySelector<HTMLTemplateElement>('[data-note-trash-confirm]')!;
  const bookRows = new Map<number, HTMLButtonElement>();
  const historyRows = new Map<number, HTMLLIElement>();
  let books: Notebook[] = [];
  let historyKey = '';
  let renderedState = '';
  let previewKey: [id: number, version: number] | undefined;
  let previewRequest: AbortController | undefined;
  let closeTrash: (() => void) | undefined;

  function renderBooks(locked: boolean) {
    const selected = new Set(state.draft.notebook_ids);
    const check = panel.querySelector<HTMLTemplateElement>('[data-panel-book-check]')!;
    for (const book of books) {
      if (book.archived_at && !selected.has(book.id)) {
        bookRows.get(book.id)?.remove();
        bookRows.delete(book.id);
        continue;
      }
      let row = bookRows.get(book.id);
      if (!row) {
        row = element('button', 'note-book', book.title);
        row.type = 'button';
        row.dataset.notebookId = String(book.id);
        if (book.archived_at) row.append(element('span', 'note-book-archived', '已归档'));
        bookRows.set(book.id, row);
        booksSlot.append(row);
      }
      const active = selected.has(book.id);
      row.disabled = locked;
      row.setAttribute('aria-pressed', String(active));
      const icon = row.querySelector('svg');
      if (!active) icon?.remove();
      else if (!icon) row.prepend(check.content.cloneNode(true));
    }
  }

  function addHistoryRow(item: Revision) {
    const row = element('li', '');
    const date = new Date(item.created_at);
    const two = (number: number) => String(number).padStart(2, '0');
    const label = `${two(date.getMonth() + 1)}-${two(date.getDate())} ${two(date.getHours())}:${two(date.getMinutes())}`;
    const when = element(
      'span',
      'note-history-when',
      label + (item.title ? ` · ${item.title}` : ''),
    );
    const actions = element('div', 'note-history-actions');
    const preview = element('button', '', '预览');
    preview.type = 'button';
    preview.setAttribute('aria-label', `预览 v${item.version}`);
    preview.setAttribute('aria-haspopup', 'dialog');
    preview.dataset.previewVersion = String(item.version);
    const restore = element('button', '', '恢复');
    restore.type = 'button';
    restore.setAttribute('aria-label', `恢复 v${item.version}`);
    restore.dataset.restoreVersion = String(item.version);
    actions.append(preview, restore, element('span', 'note-history-current', '当前'));
    row.append(element('span', 'note-history-v', `v${item.version}`), when, actions);
    historyRows.set(item.version, row);
    return row;
  }

  function renderRevisionActions(locked: boolean) {
    for (const [version, row] of historyRows) {
      const restore = row.querySelector<HTMLButtonElement>('[data-restore-version]')!;
      const current = version === state.saved?.version;
      restore.disabled = locked;
      restore.hidden = current;
      row.querySelector<HTMLElement>('.note-history-current')!.hidden = !current;
    }
  }

  function showHistory(items: Revision[]) {
    hint.hidden = true;
    const keep = new Set(items.map(({ version }) => version));
    for (const [version, row] of historyRows) {
      if (keep.has(version)) continue;
      row.remove();
      historyRows.delete(version);
    }
    for (const [index, item] of items.entries()) {
      const row = historyRows.get(item.version) ?? addHistoryRow(item);
      if (history.children[index] !== row)
        history.insertBefore(row, history.children[index] ?? null);
    }
    renderRevisionActions(locked());
  }

  const locked = () => state.busy || Boolean(state.recovery || state.saved?.deleted_at);

  async function refreshHistory(note: SavedNote | null) {
    const key = note ? `${note.id}/${note.version}` : 'new';
    if (key === historyKey) return;
    historyKey = key;
    if (!note) {
      hint.textContent = '保存后开始记录版本。';
      return;
    }
    if (initial?.history && initial.version === note.version && !historyRows.size) {
      showHistory(initial.history);
      return;
    }
    if (!historyRows.size) {
      hint.textContent = '正在读取历史版本…';
      hint.setAttribute('role', 'status');
    }
    try {
      const items = await notesRpc<Revision[]>('note_history', { id: note.id }, signal);
      if (signal.aborted || historyKey !== key) return;
      showHistory(items);
    } catch (error) {
      if (signal.aborted || historyKey !== key) return;
      hint.hidden = false;
      hint.setAttribute('role', 'alert');
      hint.textContent =
        error instanceof Error && error.message
          ? `历史版本加载失败：${error.message}`
          : '历史版本加载失败，请稍后再试';
    }
  }

  async function loadPreview() {
    if (!previewKey) return;
    previewRequest?.abort();
    const request = new AbortController();
    previewRequest = request;
    const [id, version] = previewKey;
    previewRetry.hidden = true;
    previewContent.replaceChildren();
    previewMessage.hidden = false;
    previewMessage.setAttribute('role', 'status');
    previewMessage.textContent = '正在加载版本…';
    try {
      const note = await notesRpc<SavedNote>('get_owned_note', { id, version }, request.signal);
      if (request.signal.aborted || !preview.open) return;
      const html = note.content_html;
      if (/<pre[ >]/.test(html)) appendStyle('/highlight.css');
      if (html.includes('class="katex')) appendStyle('/katex/katex.min.css');
      previewMessage.hidden = true;
      const heading = element('h3', 'note-history-dialog-title', previewTitle(note));
      if (html.trim()) {
        const body = element('div', 'md-content');
        body.innerHTML = html;
        previewContent.append(heading, body);
      } else {
        previewContent.append(heading, element('p', 'note-history-message', '这版没有正文。'));
      }
    } catch (error) {
      if (request.signal.aborted || !preview.open) return;
      previewMessage.setAttribute('role', 'alert');
      previewMessage.textContent =
        error instanceof Error && error.message
          ? `版本预览加载失败：${error.message}`
          : '版本预览加载失败，请稍后再试';
      previewRetry.hidden = false;
    }
  }

  function update() {
    const note = state.saved;
    const work = note?.version;
    const published = note?.published_version;
    const knowledge = note?.knowledge_version;
    const frozen = locked();
    const key = [
      note?.id,
      work,
      published,
      knowledge,
      frozen,
      state.dirty,
      note?.deleted_at,
      state.draft.notebook_ids.join(','),
    ].join('|');
    if (key === renderedState) return;
    renderedState = key;
    field('work').textContent = work ? `v${work}` : '';
    field('work').hidden = !work;
    field('public').textContent = published ? `v${published}` : '';
    field('public').hidden = !published;
    field('public-tone').dataset.tone = published ? 'clay' : 'muted';
    const publicAhead = published && work ? work - published : 0;
    field('public-copy').classList.toggle('note-version-ahead', publicAhead > 0);
    field('public-copy').textContent = !published
      ? '仅自己可见。发布后访客可以在笔记页读到这一版。'
      : publicAhead > 0
        ? `工作稿比公开版新 ${publicAhead} 个版本，修改不会自动发布。`
        : '与工作稿一致。';
    field('knowledge').textContent = knowledge ? `v${knowledge}` : '未收录';
    const knowledgeAhead = knowledge && work ? work - knowledge : 0;
    field('knowledge-copy').hidden = knowledgeAhead <= 0;
    field('knowledge-copy').textContent = `已收录的是 ${knowledgeAhead} 个版本之前的内容。`;
    const publish = action('publish');
    publish.textContent = published ? '更新公开版' : '发布到前台';
    publish.disabled = frozen || Boolean(published && work === published && !state.dirty);
    action('unpublish').hidden = !published;
    action('unpublish').disabled = frozen;
    action('include_knowledge').disabled =
      frozen || Boolean(knowledge && work === knowledge && !state.dirty);
    action('exclude_knowledge').hidden = !knowledge;
    action('exclude_knowledge').disabled = frozen;
    field('trash').hidden = !note || Boolean(note.deleted_at);
    field('trash').querySelector('button')!.disabled = frozen;
    renderBooks(frozen);
    renderRevisionActions(frozen);
    void refreshHistory(note);
  }

  panel.addEventListener(
    'click',
    async (event) => {
      if (!(event.target instanceof Element)) return;
      const button = event.target.closest('button');
      if (!button || button.disabled) return;
      const { noteSetting, panelAction, notebookId, previewVersion, restoreVersion } =
        button.dataset;
      if (panelAction) await state.persist(panelAction as NoteAction);
      else if (notebookId) {
        const id = Number(notebookId);
        const ids = new Set(state.draft.notebook_ids);
        if (!ids.delete(id)) ids.add(id);
        state.update({ notebook_ids: [...ids].sort((a, b) => a - b) });
      } else if (previewVersion && state.saved) {
        previewKey = [state.saved.id, Number(previewVersion)];
        preview.querySelector('h2')!.textContent = `历史版本 v${previewVersion}`;
        preview.showModal();
        void loadPreview();
      } else if (restoreVersion) await state.restoreRevision(Number(restoreVersion));
      else if (noteSetting === 'close') close();
      else if (noteSetting === 'hide-preview') preview.close();
      else if (noteSetting === 'reload-preview') void loadPreview();
      else if (noteSetting === 'trash' && !closeTrash) {
        const overlay = trashTemplate.content.firstElementChild!.cloneNode(true) as HTMLElement;
        closeTrash = mountModal(overlay, panel, signal, () => {
          closeTrash = undefined;
        });
      } else if (noteSetting === 'cancel-trash') closeTrash?.();
      else if (noteSetting === 'confirm-trash') {
        closeTrash?.();
        if (await state.persist('trash')) trashed();
      }
    },
    { signal },
  );
  preview.addEventListener('close', () => previewRequest?.abort(), { signal });
  preview.addEventListener(
    'keydown',
    (event) => {
      if (event.key === 'Escape') event.stopPropagation();
    },
    { signal },
  );

  function showBooks(list: Notebook[]) {
    if (signal.aborted) return;
    books = list;
    field('books-loading').hidden = true;
    field('books-empty').hidden = list.length > 0;
    renderBooks(locked());
  }
  if (initial?.books) showBooks(initial.books);
  else {
    void notesRpc<Notebook[]>('owned_notebooks', {}, signal)
      .then(showBooks)
      .catch(() => {
        if (signal.aborted) return;
        field('books-loading').hidden = true;
        field('books-failed').hidden = false;
      });
  }
  update();
  return {
    update,
    dispose() {
      lifetime.abort();
      previewRequest?.abort();
      target.replaceChildren();
    },
  };
}

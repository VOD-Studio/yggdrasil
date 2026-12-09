import { assetUrl } from '@yggdrasil/shared';
import { showNoteToast } from '../../shared/editor/notes-editor-settings';
import { type NoteDraft, notesRpc, type SavedNote } from '../../shared/editor/notes-editor-state';
import { editorFailure } from '../../shared/editor/notes-editor-transport';
import type { mountInlineNoteEditor } from './notes-inline-editor';

const page = document.querySelector<HTMLElement>('[data-notes-stream-page]')!;
const owner = Number(page.dataset.streamOwner);
const compose = page.querySelector<HTMLElement>('.notes-compose-slot')!;
const form = compose.querySelector<HTMLFormElement>('.notes-compose')!;
const text = form.querySelector('textarea')!;
const tags = form.querySelector<HTMLInputElement>('[data-quick-tags]')!;
const expand = form.querySelector<HTMLButtonElement>('[data-quick-action="expand"]')!;
const publish = form.querySelector<HTMLButtonElement>('button[type="submit"]')!;
const hint = form.querySelector('.notes-compose-hint')!;
const banner = compose.querySelector<HTMLElement>('[data-quick-recovery]')!;
const storageWarning = compose.querySelector<HTMLElement>('[data-quick-cache-failed]')!;
const host = page.querySelector<HTMLElement>('[data-quick-editor]')!;
const lifetime = new AbortController();
const { signal } = lifetime;
const stream = window.__notesStream;
const key = `ygg.note-draft.${owner}.front-quick`;
let pending: SavedNote | null = null;
let recovery = '';
let busy = false;
let opening: number | null = null;
let composing = false;
let fresh: HTMLElement | undefined;
let freshTimer = 0;
let active: { id: number; dispose: () => void } | undefined;
let editorModule: Promise<{ mountInlineNoteEditor: typeof mountInlineNoteEditor }> | undefined;

const parsedTags = () =>
  tags.value
    .split(/[,，]/)
    .map((tag) => tag.trim())
    .filter(Boolean);

function flush() {
  if (recovery) return;
  try {
    if (text.value || busy) sessionStorage.setItem(key, JSON.stringify(text.value));
    else sessionStorage.removeItem(key);
    storageWarning.hidden = true;
  } catch {
    storageWarning.hidden = false;
  }
}

function render() {
  const lock = busy || Boolean(recovery);
  banner.hidden = !recovery;
  text.disabled = lock;
  tags.disabled = lock;
  expand.disabled = lock || opening === 0;
  publish.disabled = lock || !text.value.trim();
  publish.textContent = busy ? '发布中…' : pending ? '重试发布' : '发布';
  hint.textContent = pending ? '已存为私密草稿，还没发布' : '发布后所有人可见';
  if (text.value.trim() || tags.value.trim() || pending) form.dataset.filled = 'true';
  else delete form.dataset.filled;
  flush();
}

function openEditorModule() {
  const url = assetUrl('/yggdrasil-core/yggdrasil-note-inline-editor.js');
  editorModule ??= import(/* @vite-ignore */ url);
  return editorModule.catch((error) => {
    editorModule = undefined;
    throw error;
  });
}

function canOpen() {
  if (!active && opening === null) return true;
  showNoteToast('先完成正在编辑的笔记', 'info');
  return false;
}

function markFresh(card: HTMLElement) {
  clearTimeout(freshTimer);
  if (fresh) delete fresh.dataset.fresh;
  fresh = card;
  card.dataset.fresh = 'true';
  freshTimer = window.setTimeout(() => {
    delete card.dataset.fresh;
    fresh = undefined;
  }, 2500);
}

async function place(note: SavedNote) {
  stream.invalidate();
  const currentFilter = stream.filter();
  const original = page.querySelector<HTMLElement>(`[data-note-stream-id="${note.id}"]`);
  if (note.deleted_at || note.published_version === null) {
    if (!original) return;
    const day = original.parentElement!;
    window.__disposeNativeRunners?.(original);
    original.remove();
    if (!day.querySelector('article')) day.remove();
    if (!page.querySelector('.notes-stream article')) await stream.reload();
    return;
  }
  if (note.published_version !== note.version) return;
  if (original && Number(original.dataset.noteStreamVersion) === note.version) {
    markFresh(original);
    return;
  }
  if (
    !original &&
    (currentFilter.query ||
      (currentFilter.kind && currentFilter.kind !== note.kind) ||
      (currentFilter.tag && !note.tags.includes(currentFilter.tag)))
  )
    return;

  try {
    const response = await fetch(
      `/api/notes/${note.id}/stream-card-html?${new URLSearchParams({ tag: currentFilter.tag })}`,
      { signal },
    );
    if (!response.ok) throw new Error('没能加载已发布的笔记');
    const markup = document.createElement('template');
    markup.innerHTML = await response.text();
    if (signal.aborted || stream.filter() !== currentFilter) return;
    const day = markup.content.querySelector<HTMLElement>('[data-note-day]');
    const card = day?.querySelector<HTMLElement>('article');
    if (!day || !card) throw new Error('没能加载已发布的笔记');
    const rows = page.querySelector('[data-notes-stream-rows]')!;
    if (original?.isConnected) {
      const clock = original.querySelector('.note-moment-time');
      if (clock) card.querySelector('.note-moment-time')?.replaceWith(clock);
      window.__disposeNativeRunners?.(original);
      original.replaceWith(card);
    } else {
      rows.querySelector('.empty-state')?.remove();
      const first = rows.querySelector<HTMLElement>('[data-note-day]');
      if (first && first.dataset.noteDay === day.dataset.noteDay) {
        first.insertBefore(card, first.querySelector('article'));
      } else rows.prepend(day);
    }
    markFresh(card);
    stream.changed(card);
  } catch (error) {
    if (!signal.aborted) showNoteToast(editorFailure('没能刷新笔记列表', error), 'danger');
  }
}

async function expandEditor() {
  if (!canOpen()) return;
  opening = 0;
  render();
  try {
    const module = await openEditorModule();
    if (signal.aborted) return;
    const seed: Partial<NoteDraft> = {
      kind: 'moment',
      title: '',
      content_md: text.value,
      tags: parsedTags(),
    };
    active = {
      id: 0,
      dispose: module.mountInlineNoteEditor(host, 'compose', owner, pending, seed, (note) => {
        active?.dispose();
        active = undefined;
        compose.hidden = false;
        if (!note || note.deleted_at) return;
        if (note.published_version !== note.version) {
          showNoteToast('已存为私密草稿，访客看不到；可以在后台「笔记」里继续编辑。', 'info');
        } else if (note.kind === 'topic')
          location.assign(`/notes/${encodeURIComponent(note.slug)}`);
        else void place(note);
      }).dispose,
    };
    compose.hidden = true;
    text.value = '';
    tags.value = '';
    pending = null;
  } catch (error) {
    if (!signal.aborted) showNoteToast(editorFailure('没能打开编辑器', error), 'danger');
  } finally {
    opening = null;
    render();
  }
}

async function editMoment(button: HTMLButtonElement) {
  if (!canOpen()) return;
  const id = Number(button.dataset.notesEdit);
  const card = button.closest<HTMLElement>('article')!;
  const view = card.querySelector<HTMLElement>('.note-moment-view')!;
  const editHost = document.createElement('div');
  editHost.style.display = 'contents';
  opening = id;
  button.setAttribute('aria-busy', 'true');
  try {
    const [note, module] = await Promise.all([
      notesRpc<SavedNote>('get_owned_note', { id, version: null }, signal),
      openEditorModule(),
    ]);
    if (signal.aborted || !card.isConnected) return;
    view.after(editHost);
    const session = module.mountInlineNoteEditor(editHost, 'moment', owner, note, {}, (saved) => {
      active?.dispose();
      active = undefined;
      view.hidden = false;
      delete card.dataset.editing;
      if (saved) void place(saved);
    });
    active = {
      id,
      dispose() {
        session.dispose();
        editHost.remove();
      },
    };
    view.hidden = true;
    card.dataset.editing = 'true';
  } catch (error) {
    if (!signal.aborted && card.isConnected)
      showNoteToast(editorFailure('没能打开编辑器', error), 'danger');
  } finally {
    opening = null;
    button.removeAttribute('aria-busy');
  }
}

async function quickPublish() {
  if (busy || recovery || !text.value.trim()) return;
  const submitted = text.value;
  const selectedTags = parsedTags();
  busy = true;
  render();
  try {
    const reused =
      pending?.content_md === submitted && pending.tags.join('\0') === selectedTags.join('\0');
    if (!reused) {
      const draft: NoteDraft = {
        id: pending?.id ?? null,
        expected_version: pending?.version ?? null,
        kind: 'moment',
        title: '',
        content_md: submitted,
        tags: selectedTags,
        notebook_ids: pending?.notebook_ids ?? [],
      };
      pending = await notesRpc<SavedNote>(
        'save_note',
        { draft, before_notebooks: pending?.notebook_ids ?? null },
        signal,
      );
    }
    const note = await notesRpc<SavedNote>(
      'act_on_note',
      { id: pending!.id, expected_version: pending!.version, action: 'publish' },
      signal,
    );
    pending = null;
    if (text.value === submitted) text.value = '';
    tags.value = '';
    await place(note);
    if (!signal.aborted) showNoteToast('已发布');
  } catch (error) {
    if (!signal.aborted)
      showNoteToast(
        editorFailure(pending ? '已存为私密草稿，发布失败' : '发布失败', error),
        'danger',
      );
  } finally {
    busy = false;
    if (!signal.aborted) render();
  }
}

try {
  const stored = JSON.parse(sessionStorage.getItem(key) || 'null');
  if (typeof stored === 'string') recovery = stored;
} catch {
  storageWarning.hidden = false;
}
render();

form.addEventListener('input', render, { signal });
form.addEventListener(
  'submit',
  (event) => {
    event.preventDefault();
    void quickPublish();
  },
  { signal },
);
text.addEventListener(
  'compositionstart',
  () => {
    composing = true;
  },
  { signal },
);
text.addEventListener(
  'compositionend',
  () => {
    composing = false;
  },
  { signal },
);
text.addEventListener(
  'keydown',
  (event) => {
    if (
      event.key !== 'Enter' ||
      (!event.metaKey && !event.ctrlKey) ||
      composing ||
      event.isComposing ||
      event.keyCode === 229
    )
      return;
    event.preventDefault();
    void quickPublish();
  },
  { signal },
);
page.addEventListener(
  'click',
  (event) => {
    if (!(event.target instanceof Element)) return;
    const button = event.target.closest<HTMLButtonElement>('button');
    if (!button || button.disabled) return;
    if (button.dataset.notesEdit) void editMoment(button);
    else if (button.dataset.quickAction === 'expand') void expandEditor();
    else if (button.dataset.quickAction === 'recover' || button.dataset.quickAction === 'discard') {
      if (button.dataset.quickAction === 'recover') text.value = recovery;
      recovery = '';
      render();
    }
  },
  { signal },
);
page.addEventListener(
  'ygg:notes-replacing',
  () => {
    if (active?.id) {
      active.dispose();
      active = undefined;
    }
  },
  { signal },
);
window.addEventListener(
  'beforeunload',
  (event) => {
    flush();
    if (text.value || busy) {
      event.preventDefault();
      event.returnValue = '';
    }
  },
  { signal },
);
window.addEventListener(
  'pagehide',
  (event) => {
    if (!event.persisted) {
      clearTimeout(freshTimer);
      active?.dispose();
      lifetime.abort();
    }
  },
  { signal },
);

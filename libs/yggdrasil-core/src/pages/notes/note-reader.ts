import { notesRpc, type SavedNote } from '../../shared/editor/notes-editor-state';
import { editorFailure } from '../../shared/editor/notes-editor-transport';
import { fetchHtmlFragment } from '../../shared/net/fragment';
import { ensureStyle, importModuleWithRetry, loadScript } from '../../shared/ui/runtime-assets';
import { showToast as showNoteToast } from '../../shared/ui/toast';
import type { mountInlineNoteEditor } from './notes-inline-editor';

const page = document.querySelector<HTMLElement>('[data-note-reader-page]')!;
const host = page.querySelector<HTMLElement>('[data-note-editor-host]')!;
const lifetime = new AbortController();
const { signal } = lifetime;
let current = page.querySelector<HTMLElement>('.note-reader-view')!;
let opening = false;
let editor: ReturnType<typeof mountInlineNoteEditor> | undefined;
let editorModule: Promise<{ mountInlineNoteEditor: typeof mountInlineNoteEditor }> | undefined;

function setOwnerStatus(saved: SavedNote) {
  const actions = current.querySelector('[data-note-owner]');
  if (!actions) return;
  const label =
    saved.published_version == null
      ? '未公开 · 访客看不到'
      : saved.version > saved.published_version
        ? '有未发布的修改'
        : '';
  const status = actions.querySelector<HTMLElement>('[data-note-owner-status]');
  if (!label) {
    status?.remove();
    return;
  }
  const next = status ?? document.createElement('span');
  next.className = 'status-dot';
  next.dataset.noteOwnerStatus = 'true';
  next.dataset.tone = saved.published_version == null ? 'muted' : 'clay';
  next.textContent = label;
  if (!status) actions.prepend(next);
}

async function mountRunners(view: HTMLElement) {
  if (!view.querySelector('[data-runner-language]')) return;
  await ensureStyle('/runner.css', true);
  try {
    await loadScript('/yggdrasil-core/yggdrasil-article-runner.js', () =>
      Boolean(window.__mountNativeRunners),
    );
  } catch {
    return;
  }
  if (view.isConnected) window.__mountNativeRunners?.(view);
}

async function refreshPublished(version: number) {
  const view = await fetchHtmlFragment(
    `/api${location.pathname}/reader-html${location.search}`,
    '.note-reader-view',
    { signal, allowRedirect: true, errorMessage: '没能加载已发布的笔记' },
  );
  if (Number(view.dataset.noteVersion) < version) throw new Error('没能加载已发布的笔记');
  window.__disposeNativeRunners?.(current);
  window.__disposeTocSidebar?.('#note-rail-toc');
  current.replaceWith(view);
  current = view;
  document.title = `${view.dataset.noteTitle} · 笔记`;
  const body = view.querySelector<HTMLElement>('.note-document .post-content')!;
  if (body.querySelector('pre')) void ensureStyle('/highlight.css');
  if (body.querySelector('.katex')) void ensureStyle('/katex/katex.min.css');
  window.__initPostContent?.(body);
  window.__initLightbox?.('.note-document .post-content');
  window.__initTocSidebar?.('#note-rail-toc', '#note-content');
  void mountRunners(view);
}

async function closeEditor(saved: SavedNote | null) {
  if (!editor) return;
  if (saved?.deleted_at) {
    editor.dispose();
    location.replace('/notes');
    return;
  }
  if (
    saved &&
    saved.version === saved.published_version &&
    Number(current.dataset.noteVersion) !== saved.version
  ) {
    try {
      await refreshPublished(saved.version);
    } catch (error) {
      if (!signal.aborted) showNoteToast(editorFailure('没能加载公开版', error), 'danger');
    }
  }
  if (signal.aborted) return;
  editor?.dispose();
  editor = undefined;
  current.hidden = false;
  if (saved) setOwnerStatus(saved);
  current.querySelector<HTMLButtonElement>('[data-note-edit]')?.focus({ preventScroll: true });
}

function loadOwned() {
  return notesRpc<SavedNote>(
    'get_owned_note',
    { id: Number(current.dataset.noteId), version: null },
    signal,
  );
}

void loadOwned()
  .then((note) => {
    if (!signal.aborted && !editor) setOwnerStatus(note);
  })
  .catch(() => {});

page.addEventListener(
  'click',
  async (event) => {
    if (!(event.target instanceof Element)) return;
    const button = event.target.closest<HTMLButtonElement>('[data-note-edit]');
    if (!button || editor || opening) return;
    opening = true;
    button.disabled = true;
    button.setAttribute('aria-busy', 'true');
    const spinner = button.querySelector<HTMLTemplateElement>('template')!;
    button.append(spinner.content.cloneNode(true));
    editorModule ??= importModuleWithRetry<{ mountInlineNoteEditor: typeof mountInlineNoteEditor }>(
      '/yggdrasil-core/yggdrasil-note-inline-editor.js',
    );
    try {
      const [note, module] = await Promise.all([loadOwned(), editorModule]);
      if (signal.aborted) return;
      editor = module.mountInlineNoteEditor(
        host,
        'document',
        Number(button.closest<HTMLElement>('[data-note-owner]')!.dataset.noteOwner),
        note,
        {},
        (saved) => {
          void closeEditor(saved);
        },
      );
      current.hidden = true;
    } catch (error) {
      editorModule = undefined;
      if (!signal.aborted) showNoteToast(editorFailure('没能打开编辑器', error), 'danger');
    } finally {
      opening = false;
      button.disabled = false;
      button.removeAttribute('aria-busy');
      button.querySelector('.btn-spinner')?.remove();
    }
  },
  { signal },
);

window.addEventListener(
  'pagehide',
  (event) => {
    if (event.persisted) return;
    lifetime.abort();
    editor?.dispose();
  },
  { signal },
);

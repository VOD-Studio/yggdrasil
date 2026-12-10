import { assetUrl } from '@yggdrasil/shared';
import { showNoteToast } from '../../shared/editor/notes-editor-settings';
import { notesRpc, type SavedNote } from '../../shared/editor/notes-editor-state';
import { editorFailure } from '../../shared/editor/notes-editor-transport';
import type { mountInlineNoteEditor } from './notes-inline-editor';

const page = document.querySelector<HTMLElement>('[data-note-reader-page]')!;
const host = page.querySelector<HTMLElement>('[data-note-editor-host]')!;
const lifetime = new AbortController();
const { signal } = lifetime;
let current = page.querySelector<HTMLElement>('.note-reader-view')!;
let opening = false;
let editor: ReturnType<typeof mountInlineNoteEditor> | undefined;
let editorModule: Promise<{ mountInlineNoteEditor: typeof mountInlineNoteEditor }> | undefined;
let runnerScript: Promise<void> | undefined;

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

function addStyle(path: string) {
  const href = new URL(assetUrl(path), location.href).href;
  if (
    [...document.head.querySelectorAll<HTMLLinkElement>('link[rel="stylesheet"]')].some(
      (link) => link.href === href,
    )
  )
    return;
  const link = document.createElement('link');
  link.rel = 'stylesheet';
  link.href = href;
  document.head.append(link);
}

async function mountRunners(view: HTMLElement) {
  if (!view.querySelector('[data-runner-language]')) return;
  addStyle('/runner.css');
  if (!window.__mountNativeRunners) {
    runnerScript ??= new Promise<void>((resolve, reject) => {
      const script = document.createElement('script');
      script.src = assetUrl('/yggdrasil-core/yggdrasil-article-runner.js');
      script.onload = () => resolve();
      script.onerror = () => {
        script.remove();
        reject(new Error('运行器加载失败'));
      };
      document.head.append(script);
    });
    try {
      await runnerScript;
    } catch {
      runnerScript = undefined;
      return;
    }
  }
  if (view.isConnected) window.__mountNativeRunners?.(view);
}

async function refreshPublished(version: number) {
  const response = await fetch(`/api${location.pathname}/reader-html${location.search}`, {
    signal,
  });
  if (!response.ok) throw new Error('没能加载已发布的笔记');
  const result = document.createElement('template');
  result.innerHTML = await response.text();
  if (signal.aborted) return;
  const view = result.content.querySelector<HTMLElement>('.note-reader-view');
  if (!view || Number(view.dataset.noteVersion) < version) throw new Error('没能加载已发布的笔记');
  window.__disposeNativeRunners?.(current);
  window.__disposeTocSidebar?.('#note-rail-toc');
  current.replaceWith(view);
  current = view;
  document.title = `${view.dataset.noteTitle} · 笔记`;
  const body = view.querySelector<HTMLElement>('.note-document .post-content')!;
  if (body.querySelector('pre')) addStyle('/highlight.css');
  if (body.querySelector('.katex')) addStyle('/katex/katex.min.css');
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
    const url = assetUrl('/yggdrasil-core/yggdrasil-note-inline-editor.js');
    editorModule ??= import(/* @vite-ignore */ url);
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

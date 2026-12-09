import { assetUrl } from '@yggdrasil/shared';
import type { pickAssets } from '../../shared/assets/notes-asset-picker';
import { loadBrowserLibrary } from '../../shared/browser-library';
import { noteComposer } from '../../shared/editor/notes-composer';
import { mountNoteSettings, showNoteToast } from '../../shared/editor/notes-editor-settings';
import {
  type NoteKind,
  NotesEditorState,
  type SavedNote,
} from '../../shared/editor/notes-editor-state';
import { editorFailure } from '../../shared/editor/notes-editor-transport';

type SettingsSeed = NonNullable<Parameters<typeof mountNoteSettings>[4]>;
interface Initial extends Omit<SettingsSeed, 'version'> {
  owner: number;
  note: SavedNote | null;
}

declare global {
  interface Window {
    __closeLightboxFor: (owner: string) => void;
  }
}

const frame = document.querySelector<HTMLElement>('[data-note-edit-frame]')!;
const scripts = new Map<string, Promise<void>>();
mountFrame();

function mountFrame() {
  const root = frame.querySelector<HTMLElement>('[data-note-edit]');
  if (root) {
    mountEditor(root);
    return;
  }
  const exit = frame.querySelector('[data-note-edit-exit]');
  exit?.addEventListener('click', () => location.assign('/admin/notes'));
  const retry = frame.querySelector<HTMLElement>('[data-note-edit-retry]');
  retry?.querySelector('[data-retry]')?.addEventListener('click', async () => {
    const failure = frame.firstElementChild!;
    const skeleton = frame.querySelector<HTMLTemplateElement>('[data-note-edit-retry-skeleton]')!;
    frame.replaceChildren(skeleton.content.cloneNode(true));
    try {
      const response = await fetch(retry.dataset.noteEditRetry!, { cache: 'no-store' });
      if (!response.ok || response.redirected) throw new Error();
      frame.innerHTML = await response.text();
      mountFrame();
    } catch {
      frame.replaceChildren(failure);
    }
  });
}

function style(path: string) {
  const href = new URL(assetUrl(path), location.href).href;
  if (
    [...document.querySelectorAll<HTMLLinkElement>('link[rel=stylesheet]')].some(
      (link) => link.href === href,
    )
  )
    return;
  const link = document.createElement('link');
  link.rel = 'stylesheet';
  link.href = href;
  document.head.append(link);
}

function script(path: string) {
  const existing = scripts.get(path);
  if (existing) return existing;
  const loading = new Promise<void>((resolve, reject) => {
    const node = document.createElement('script');
    node.src = assetUrl(path);
    node.onload = () => resolve();
    node.onerror = () => {
      node.remove();
      scripts.delete(path);
      reject(new Error('增强脚本加载失败'));
    };
    document.head.append(node);
  });
  scripts.set(path, loading);
  return loading;
}

async function enhancePreview(preview: HTMLElement) {
  if (preview.dataset.highlight === 'true') style('/highlight.css');
  if (preview.dataset.katex === 'true') style('/katex/katex.min.css');
  style('/lightbox/lightbox.css');
  if (preview.dataset.runnable === 'true') {
    window.__loadBrowserLibrary = loadBrowserLibrary;
    void script('/yggdrasil-core/yggdrasil-article-runner.js')
      .then(() => {
        if (preview.isConnected) window.__mountNativeRunners?.(preview);
      })
      .catch(() => {});
  }
  await Promise.allSettled([
    script('/yggdrasil-core/yggdrasil-enhance.js'),
    script('/lightbox/lightbox.js'),
  ]);
  if (!preview.isConnected) return;
  const selector = '#note-content .post-content';
  window.__initPostContent?.(selector);
  window.__initLightbox?.(selector);
}

function mountEditor(root: HTMLElement) {
  const field = <T extends HTMLElement>(selector: string) => root.querySelector<T>(selector)!;
  const data = <T extends HTMLElement>(name: string) => field<T>(`[data-note-${name}]`);
  const button = (name: string) => data<HTMLButtonElement>(`action="${name}"`);
  const initial: Initial = JSON.parse(
    data<HTMLTemplateElement>('editor-initial').content.textContent!,
  );
  const lifetime = new AbortController();
  const { signal } = lifetime;
  const title = field<HTMLTextAreaElement>('#note-title');
  const editorWrap = field('.write-editor-wrap');
  const drawer = field('#note-drawer');
  const track = data('kind-tabs');
  const thumb = track.querySelector<HTMLElement>('.segmented-thumb')!;
  const choices = [...track.querySelectorAll<HTMLButtonElement>('[data-note-kind]')];
  const status = data('save-state');
  const retrySave = button('retry-save');
  const editor = data('editing');
  const previewSlot = data('preview-slot');
  const publicLink = data<HTMLAnchorElement>('public-link');
  const error = data('save-error');
  let drawerState: ReturnType<typeof mountNoteSettings> | undefined;
  let tags: HTMLInputElement | undefined;
  let rawTags = initial.note?.tags.join(', ') ?? '';
  let epoch = 0;
  let previewLoading = false;
  let picker: Promise<typeof pickAssets> | undefined;

  const state = new NotesEditorState(
    initial.owner,
    initial.note ? String(initial.note.id) : 'new',
    initial.note,
    {},
    render,
    showNoteToast,
  );
  const composer = noteComposer(
    editorWrap,
    state,
    signal,
    () => {
      if (!picker) {
        const url = assetUrl('/yggdrasil-core/yggdrasil-asset-picker.js');
        picker = import(/* @vite-ignore */ url).then(
          (mod: { pickAssets: typeof pickAssets }) => mod.pickAssets,
          (err: unknown) => {
            picker = undefined;
            throw err;
          },
        );
      }
      return picker;
    },
    { pickerFailure: (message) => showNoteToast(message, 'danger') },
  );

  const frozen = () => Boolean(state.recovery || state.saved?.deleted_at);
  const locked = () => state.busy || frozen();
  const selected = () =>
    Math.max(
      0,
      choices.findIndex((element) => element.dataset.noteKind === state.draft.kind),
    );

  function measure() {
    const item = choices[selected()];
    if (!item.offsetWidth) return;
    thumb.style.transform = `translate(${item.offsetLeft}px, ${item.offsetTop}px)`;
    thumb.style.width = `${item.offsetWidth}px`;
    thumb.style.height = `${item.offsetHeight}px`;
    thumb.style.opacity = '1';
    track.dataset.ready = 'true';
  }

  function render() {
    const [key, tone, label] = state.status;
    status.hidden = key === 'failed';
    retrySave.hidden = key !== 'failed';
    retrySave.title = state.error;
    status.dataset.state = key;
    status.dataset.tone = tone;
    if (key === 'saving') status.dataset.pulse = 'true';
    else delete status.dataset.pulse;
    status.querySelector('[role=status]')!.textContent = label;
    error.hidden = !state.error;
    error.firstElementChild!.textContent = state.error;
    data('cache-failed').hidden = !state.cacheFailed;
    data('recovery').hidden = !state.recovery;
    data('trashed').hidden = !state.saved?.deleted_at;
    button('restore').disabled = state.busy;
    button('save').disabled = locked();
    button('preview').disabled =
      state.busy || !state.saved || Boolean(state.recovery) || previewLoading;
    const showing = !editor.hidden;
    button('preview').textContent = showing ? '预览' : '返回编辑';
    button('preview').setAttribute('aria-pressed', String(!showing));
    const visible = Boolean(state.saved?.published_version);
    publicLink.hidden = !visible;
    if (visible) publicLink.href = `/notes/${encodeURIComponent(state.saved!.slug)}`;
    title.readOnly = frozen();
    editorWrap.inert = frozen();
    const placeholder = state.draft.kind === 'topic' ? '给这篇笔记一个标题' : '标题可选，先记下来…';
    if (title.placeholder !== placeholder) title.placeholder = placeholder;
    if (title.value !== state.draft.title) title.value = state.draft.title;
    for (const [index, choice] of choices.entries()) {
      const checked = index === selected();
      choice.tabIndex = checked ? 0 : -1;
      choice.setAttribute('aria-selected', String(checked));
      if (checked) choice.dataset.active = 'true';
      else delete choice.dataset.active;
    }
    if (epoch !== state.editorEpoch) {
      epoch = state.editorEpoch;
      rawTags = state.draft.tags.join(', ');
      void composer.setMarkdown(state.draft.content_md);
    }
    if (tags) {
      tags.disabled = locked();
      if (tags.value !== rawTags) tags.value = rawTags;
    }
    measure();
    drawerState?.update();
  }

  function setDrawer(open: boolean, animate = true) {
    drawer.hidden = !open;
    if (animate) drawer.dataset.enter = 'true';
    button('settings').setAttribute('aria-pressed', String(open));
    if (!open) {
      drawerState?.dispose();
      drawerState = undefined;
      tags = undefined;
      return;
    }
    drawerState = mountNoteSettings(
      drawer,
      state,
      () => setDrawer(false),
      () => location.assign('/admin/notes'),
      { books: initial.books, history: initial.history, version: initial.note?.version },
    );
    const template = data<HTMLTemplateElement>('tags-template');
    const section = template.content.firstElementChild!.cloneNode(true) as HTMLElement;
    drawer.querySelector('#note-history-h')!.closest('section')!.before(section);
    tags = section.querySelector('input')!;
    tags.addEventListener(
      'input',
      () => {
        rawTags = tags!.value;
        state.update({
          tags: rawTags
            .split(/[,，]/)
            .map((tag) => tag.trim())
            .filter(Boolean),
        });
      },
      { signal },
    );
    render();
  }

  function closePreview() {
    window.__disposeNativeRunners?.(previewSlot);
    window.__closeLightboxFor?.('#note-content .post-content');
    previewSlot.replaceChildren();
    editor.hidden = false;
    void composer.mount();
  }

  async function togglePreview() {
    if (!editor.hidden && (previewLoading || !state.saved)) return;
    if (editor.hidden) {
      closePreview();
      render();
      return;
    }
    if (!(await state.persist()) || !state.saved || signal.aborted) return;
    previewLoading = true;
    render();
    try {
      const response = await fetch(`/admin/fragments/notes/edit/${state.saved.id}/preview`, {
        signal,
      });
      if (!response.ok || response.redirected) throw new Error('服务暂时不可用');
      const html = document.createElement('template');
      html.innerHTML = await response.text();
      if (signal.aborted) return;
      const preview = html.content.querySelector<HTMLElement>('[data-note-preview]');
      if (!preview) throw new Error('找不到这条笔记');
      editor.hidden = true;
      composer.unmount();
      previewSlot.replaceChildren(preview);
      void enhancePreview(preview);
    } catch (failure) {
      if (!signal.aborted) showNoteToast(editorFailure('笔记预览加载失败', failure), 'danger');
    } finally {
      previewLoading = false;
      if (!signal.aborted) render();
    }
  }

  title.addEventListener(
    'input',
    () => state.update({ title: title.value.replace(/[\r\n]/g, '') }),
    { signal },
  );
  title.addEventListener(
    'keydown',
    (event) => {
      if (event.key !== 'Enter' || event.isComposing) return;
      event.preventDefault();
      composer.focus();
    },
    { signal },
  );
  track.addEventListener(
    'keydown',
    (event) => {
      if (locked() || event.isComposing) return;
      const index = selected();
      const len = choices.length;
      const next =
        event.key === 'Home'
          ? 0
          : event.key === 'End'
            ? len - 1
            : event.key === 'ArrowLeft'
              ? (index + len - 1) % len
              : event.key === 'ArrowRight'
                ? (index + 1) % len
                : -1;
      if (next < 0) return;
      event.preventDefault();
      choices[next].focus();
      choices[next].click();
    },
    { signal },
  );
  root.addEventListener(
    'keydown',
    (event) => {
      if (!(event.ctrlKey || event.metaKey) || event.key !== 's') return;
      event.preventDefault();
      if (!locked()) void state.persist();
    },
    { signal },
  );
  root.addEventListener(
    'click',
    (event) => {
      const target = (event.target as Element).closest<HTMLButtonElement>('button');
      if (!target || target.disabled) return;
      const kind = target.dataset.noteKind;
      if ((kind === 'moment' || kind === 'topic') && !locked()) {
        if (state.draft.kind !== kind) state.update({ kind: kind as NoteKind });
        return;
      }
      switch (target.dataset.noteAction) {
        case 'settings':
          setDrawer(drawer.hidden === true);
          break;
        case 'restore-local':
          state.chooseRecovery(true);
          break;
        case 'ignore-local':
          state.chooseRecovery(false);
          break;
        case 'retry-library':
          void composer.mount();
          break;
        case 'save':
        case 'retry-save':
          if (!locked()) void state.persist();
          break;
        case 'restore':
          void state.persist('restore');
          break;
        case 'preview':
          void togglePreview();
          break;
      }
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
        event.altKey ||
        event.shiftKey
      )
        return;
      const link = (event.target as Element).closest<HTMLAnchorElement>('a[href]');
      if (!link || link.download || (link.target && link.target !== '_self')) return;
      const url = new URL(link.href);
      if (
        url.origin !== location.origin ||
        (url.pathname === location.pathname && url.search === location.search)
      )
        return;
      if (state.confirmLeaving()) return;
      event.preventDefault();
      event.stopImmediatePropagation();
    },
    { capture: true, signal },
  );

  const resize = new ResizeObserver(measure);
  resize.observe(track);
  window.addEventListener(
    'pagehide',
    (event) => {
      if (event.persisted) return;
      state.dispose();
      lifetime.abort();
      drawerState?.dispose();
      resize.disconnect();
      window.__disposeNativeRunners?.(previewSlot);
    },
    { signal },
  );
  setDrawer(matchMedia('(min-width:1024px)').matches, false);
  state.start();
  void composer.mount();
}

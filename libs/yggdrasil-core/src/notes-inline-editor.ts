import { loadBrowserLibrary } from './browser-library';
import { pickNoteAssets } from './notes-asset-picker';
import { mountNoteSettings, showNoteToast } from './notes-editor-settings';
import {
  type NoteDraft,
  type NoteKind,
  NotesEditorState,
  notesRpc,
  type SavedNote,
} from './notes-editor-state';
import { editorFailure, runEditorCode, uploadNoteEditorImage } from './notes-editor-transport';

type Variant = 'document' | 'moment' | 'compose';

interface Editor {
  setMarkdown(content: string): Promise<void>;
  focus(): void;
  destroy(): void;
  removeUploadByUploadId(id: string): void;
  insertImagesFromLibrary(json: string): void;
}

interface UploadEvent {
  kind: 'error' | 'success' | 'removed';
  uploadId: string;
  fileName: string;
  errorMsg?: string;
  counts: { uploading: number; error: number };
}

declare global {
  interface Window {
    TiptapEditor: {
      create(
        host: HTMLElement,
        options: {
          placeholder: string;
          onUpdate(markdown: string): void;
          onReady(): void;
          onImageUpload(file: File): Promise<string>;
          onUploadEvent(event: UploadEvent): void;
          onPickFromLibrary(): void;
          onRunCode(options: Parameters<typeof runEditorCode>[0]): Promise<string>;
          onRenderMermaid(source: string): Promise<string>;
        },
      ): Editor;
    };
  }
}

export function mountInlineNoteEditor(
  target: HTMLElement,
  variant: Variant,
  owner: number,
  initial: SavedNote | null,
  seed: Partial<NoteDraft>,
  onClose: (note: SavedNote | null) => void,
) {
  const template = document.querySelector<HTMLTemplateElement>(
    `[data-note-editor-template="${variant}"]`,
  )!;
  target.replaceChildren(template.content.cloneNode(true));
  const host = target.querySelector<HTMLElement>('#note-tiptap')!;
  const title = target.querySelector<HTMLTextAreaElement>('#note-edit-title')!;
  const tags = target.querySelector<HTMLInputElement>('[data-note-tags]')!;
  const frame = target.querySelector<HTMLElement>('.note-edit')!;
  const drawer = document.createElement('div');
  drawer.id = 'note-edit-drawer';
  drawer.className = 'note-edit-drawer';
  const sheet = target.querySelector<HTMLElement>('#note-edit-sheet')!;
  const sheetBody = sheet.querySelector<HTMLElement>('[data-note-settings-sheet]')!;
  const saving = target.querySelector<HTMLElement>('[data-note-save-state]')!;
  saving.style.display = 'contents';
  const barSettings = target.querySelector<HTMLButtonElement>('#note-edit-settings')!;
  const publishButton = target.querySelector<HTMLButtonElement>('[data-edit-action="publish"]')!;
  const closeButton = target.querySelector<HTMLButtonElement>('[data-edit-action="close"]')!;
  const editorWrap = host.closest<HTMLElement>('.write-editor-wrap')!;
  const skeleton = editorWrap.querySelector<HTMLElement>('.note-editor-skeleton')!;
  const track = target.querySelector<HTMLElement>('.note-edit-kind .segmented');
  const thumb = track?.querySelector<HTMLElement>('.segmented-thumb');
  const buttons = [...target.querySelectorAll<HTMLButtonElement>('[data-note-kind]')];
  const errorList = target.querySelector<HTMLElement>('[data-note-upload-errors]')!;
  const lifetime = new AbortController();
  const { signal } = lifetime;
  const failures = new Map<string, HTMLElement>();
  let editor: Editor | undefined;
  let propertyStatus = '';
  let mountedEpoch = 0;
  let assetsOpen = false;
  let pickingUpload = false;
  let inflight = 0;
  let uploadErrors = 0;
  let mountProgress = false;
  let settings: ReturnType<typeof mountNoteSettings> | undefined;
  let opener: HTMLElement | undefined;

  const state = new NotesEditorState(
    owner,
    initial ? String(initial.id) : 'front-new',
    initial,
    seed,
    render,
    showNoteToast,
  );
  title.value = state.draft.title;
  tags.value = state.draft.tags.join(', ');
  const field = (name: string) => target.querySelector<HTMLElement>(`[data-${name}]`);

  function measure() {
    if (!track || !thumb) return;
    const selected = buttons.find((button) => button.dataset.noteKind === state.draft.kind);
    if (!selected?.offsetWidth) {
      thumb.style.opacity = '0';
      delete track.dataset.ready;
      return;
    }
    thumb.style.transform = `translate(${selected.offsetLeft}px, ${selected.offsetTop}px)`;
    thumb.style.width = `${selected.offsetWidth}px`;
    thumb.style.height = `${selected.offsetHeight}px`;
    thumb.style.opacity = '1';
    track.dataset.ready = 'true';
  }

  function renderStatus() {
    const [key, tone, text] = state.status;
    if (propertyStatus !== key) {
      propertyStatus = key;
      const failed = key === 'failed';
      const item = document.createElement(failed ? 'button' : 'span');
      item.className = 'write-status';
      if (item instanceof HTMLButtonElement) {
        item.type = 'button';
        item.dataset.editAction = 'save';
      }
      const dot = document.createElement('span');
      dot.className = 'write-status-dot';
      dot.setAttribute('aria-hidden', 'true');
      const label = document.createElement('span');
      label.setAttribute('role', 'status');
      if (!failed) label.setAttribute('aria-live', 'polite');
      item.append(dot, label);
      saving.replaceChildren(item);
    }
    const item = saving.firstElementChild as HTMLElement;
    item.dataset.state = key;
    item.dataset.tone = tone;
    if (key === 'saving') item.dataset.pulse = 'true';
    if (key === 'failed') item.title = state.error;
    const label = item.querySelector('[role="status"]')!;
    if (label.textContent !== text) label.textContent = text;
  }

  function render() {
    const recovering = Boolean(state.recovery);
    const locked = state.busy || recovering;
    const version = state.saved?.version;
    const published = state.saved?.published_version;
    const knowledge = state.saved?.knowledge_version;
    const upToDate = Boolean(published && published === version && !state.dirty);
    title.readOnly = recovering;
    title.placeholder =
      state.draft.kind === 'moment' ? '标题可选，先记下来…' : '给这篇笔记一个标题';
    if (title.value !== state.draft.title) title.value = state.draft.title;
    tags.disabled = locked;
    editorWrap.inert = recovering;
    field('note-recovery')!.hidden = !recovering;
    field('note-cache-failed')!.hidden = !state.cacheFailed;
    publishButton.hidden = upToDate;
    publishButton.disabled = locked;
    publishButton.textContent = published ? '发布更新' : '发布';
    field('note-published')!.hidden = !upToDate;
    closeButton.disabled = state.busy;
    for (const button of buttons) {
      const selected = button.dataset.noteKind === state.draft.kind;
      button.setAttribute('aria-checked', String(selected));
      if (selected) button.dataset.active = 'true';
      else delete button.dataset.active;
      button.tabIndex = selected ? 0 : -1;
    }
    measure();
    if (variant === 'document') {
      const date = initial?.created_at.slice(0, 10).replace(/-/g, '.') ?? '';
      field('note-created')!.textContent = date ? `记录于 ${date}` : '';
      field('note-work-meta')!.textContent = version ? `工作稿 v${version}` : '';
      field('note-public-meta')!.textContent = published ? `公开版 v${published}` : '未公开';
      field('version-work')!.textContent = version ? `v${version}` : '';
      field('version-published')!.textContent = published ? `v${published}` : '未公开';
      field('version-knowledge')!.textContent = knowledge ? `v${knowledge}` : '未收录';
      field('tone-published')!.dataset.tone = !published
        ? 'muted'
        : published === version
          ? 'clay'
          : 'warning';
      field('tone-knowledge')!.dataset.tone = !knowledge
        ? 'muted'
        : knowledge === version
          ? 'clay'
          : 'warning';
      const hint = field('version-hint')!;
      const ahead = published && version ? version - published : 0;
      hint.dataset.tone = !published ? 'private' : ahead > 0 ? 'ahead' : '';
      hint.textContent = !published
        ? '未公开：访客看不到这条笔记。'
        : ahead > 0
          ? `工作稿比公开版新 ${ahead} 个版本，发布后读者才能看到。`
          : '公开版与工作稿一致。';
    } else if (variant === 'compose') {
      field('note-compose-meta')!.textContent = version
        ? `已存为私密草稿 · 工作稿 v${version} · 发布后所有人可见`
        : '新笔记 · 发布后所有人可见';
    }
    if (mountedEpoch !== state.editorEpoch) {
      mountedEpoch = state.editorEpoch;
      tags.value = state.draft.tags.join(', ');
      void editor?.setMarkdown(state.draft.content_md);
    }
    renderStatus();
    settings?.update();
  }

  function refreshUploads() {
    state.setUploading(inflight > 0 || uploadErrors > 0 || pickingUpload);
  }

  function uploadEvent(event: UploadEvent) {
    const { uploadId, fileName, errorMsg, counts } = event;
    failures.get(uploadId)?.remove();
    failures.delete(uploadId);
    if (event.kind === 'error') {
      const warning = document.createElement('p');
      warning.className = 'write-notice';
      warning.setAttribute('role', 'alert');
      const description = document.createElement('span');
      description.textContent = `${fileName}：${errorMsg || '上传失败'}`;
      const remove = document.createElement('button');
      remove.type = 'button';
      remove.className = 'btn btn-sm btn-ghost';
      remove.textContent = '移除失败图片';
      remove.addEventListener('click', () => editor?.removeUploadByUploadId(uploadId), { signal });
      warning.append(description, remove);
      errorList.append(warning);
      failures.set(uploadId, warning);
    }
    uploadErrors = counts.error;
    refreshUploads();
  }

  async function pick() {
    if (assetsOpen) return;
    assetsOpen = true;
    try {
      const items = await pickNoteAssets(host.parentElement!, signal, (isUploading) => {
        pickingUpload = isUploading;
        refreshUploads();
      });
      if (items.length && !signal.aborted) editor?.insertImagesFromLibrary(JSON.stringify(items));
    } finally {
      assetsOpen = false;
    }
  }

  async function mountEditor() {
    if (mountProgress || editor) return;
    mountProgress = true;
    field('note-editor-load-error')!.hidden = true;
    const timer = window.setTimeout(() => {
      skeleton.hidden = false;
    }, 200);
    try {
      await loadBrowserLibrary('tiptap');
      if (signal.aborted) return;
      editor = window.TiptapEditor.create(host, {
        placeholder: '从一个想法开始。输入 / 插入代码、图片、公式或引用…',
        onUpdate: (content_md) => state.update({ content_md }),
        onReady: () => {
          clearTimeout(timer);
          skeleton.hidden = true;
        },
        onUploadEvent: uploadEvent,
        async onImageUpload(file) {
          inflight++;
          refreshUploads();
          try {
            return await uploadNoteEditorImage('/api/notes/upload', file, signal);
          } finally {
            inflight--;
            refreshUploads();
          }
        },
        onPickFromLibrary: () => {
          void pick();
        },
        onRunCode: (options) => runEditorCode(options, signal),
        async onRenderMermaid(source) {
          try {
            return await notesRpc<string>('render_mermaid_preview', { source }, signal);
          } catch (error) {
            throw new Error(editorFailure('图表渲染失败', error));
          }
        },
      });
      await editor.setMarkdown(state.draft.content_md);
    } catch {
      if (!signal.aborted) {
        field(window.TiptapEditor ? 'note-editor-error' : 'note-editor-load-error')!.hidden = false;
      }
    } finally {
      clearTimeout(timer);
      skeleton.hidden = true;
      mountProgress = false;
    }
  }

  function closeSettings(restoreFocus = true) {
    if (sheet.matches(':popover-open')) sheet.hidePopover();
    else {
      settings?.dispose();
      settings = undefined;
      drawer.remove();
      barSettings.setAttribute('aria-expanded', 'false');
      if (restoreFocus) opener?.focus({ preventScroll: true });
    }
  }

  function openSettings(button: HTMLElement) {
    if (settings) {
      closeSettings();
      return;
    }
    const mobile = matchMedia('(max-width: 767px)').matches;
    opener = button;
    if (!mobile) target.insertBefore(drawer, sheet);
    settings = mountNoteSettings(mobile ? sheetBody : drawer, state, closeSettings, () =>
      onClose(state.saved),
    );
    barSettings.setAttribute('aria-expanded', 'true');
    if (mobile) sheet.showPopover();
  }

  const resize = new ResizeObserver(measure);
  if (track) resize.observe(track);
  title.addEventListener(
    'input',
    () => state.update({ title: title.value.replace(/[\r\n]/g, '') }),
    { signal },
  );
  title.addEventListener(
    'keydown',
    (event) => {
      if (event.key === 'Enter' && !event.isComposing) {
        event.preventDefault();
        editor?.focus();
      }
    },
    { signal },
  );
  tags.addEventListener(
    'input',
    () =>
      state.update({
        tags: tags.value
          .split(/[,，]/)
          .map((tag) => tag.trim())
          .filter(Boolean),
      }),
    { signal },
  );
  sheet.addEventListener(
    'toggle',
    (event) => {
      if ((event as ToggleEvent).newState === 'closed') {
        window.setTimeout(() => {
          if (!sheet.matches(':popover-open') && !signal.aborted) closeSettings();
        }, 200);
      }
    },
    { signal },
  );
  target.addEventListener(
    'keydown',
    (event) => {
      if (
        event.key === 'Escape' &&
        settings &&
        drawer.isConnected &&
        !(event.target instanceof Element && event.target.closest('dialog'))
      ) {
        event.preventDefault();
        closeSettings();
      }
      if (
        (event.metaKey || event.ctrlKey) &&
        event.key === 's' &&
        frame.contains(event.target as Node)
      ) {
        event.preventDefault();
        void state.persist();
      }
      if (!track?.contains(event.target as Node) || state.busy || state.recovery) return;
      const current = buttons.findIndex((button) => button.dataset.noteKind === state.draft.kind);
      const next =
        event.key === 'Home'
          ? 0
          : event.key === 'End'
            ? buttons.length - 1
            : event.key === 'ArrowRight'
              ? (current + 1) % buttons.length
              : event.key === 'ArrowLeft'
                ? (current + buttons.length - 1) % buttons.length
                : -1;
      if (next < 0) return;
      event.preventDefault();
      state.update({ kind: buttons[next].dataset.noteKind as NoteKind });
      buttons[next].focus();
    },
    { signal },
  );
  target.addEventListener(
    'click',
    async (event) => {
      if (!(event.target instanceof Element)) return;
      const button = event.target.closest<HTMLButtonElement>('button');
      if (!button || button.disabled) return;
      const { editAction: action, noteKind: kind } = button.dataset;
      if (kind && !state.busy && !state.recovery) state.update({ kind: kind as NoteKind });
      else if (action === 'restore-local') state.chooseRecovery(true);
      else if (action === 'ignore-local') state.chooseRecovery(false);
      else if (action === 'retry-library') void mountEditor();
      else if (action === 'save') await state.persist();
      else if (action === 'settings') openSettings(button);
      else if (action === 'close' || action === 'publish') {
        if (await state.settle(action === 'publish' ? 'publish' : undefined)) onClose(state.saved);
      }
    },
    { signal },
  );
  state.start();
  void mountEditor();
  return {
    dispose() {
      lifetime.abort();
      state.dispose();
      closeSettings(false);
      settings?.dispose();
      resize.disconnect();
      editor?.destroy();
      target.replaceChildren();
    },
  };
}

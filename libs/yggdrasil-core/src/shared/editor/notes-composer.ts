import type { pickAssets } from '../assets/notes-asset-picker';
import { loadBrowserLibrary } from '../browser-library';
import { type NotesEditorState, notesRpc } from './notes-editor-state';
import { editorFailure, runEditorCode, uploadNoteEditorImage } from './notes-editor-transport';

type Options = Parameters<typeof window.TiptapEditor.create>[1];
type UploadEvent = Parameters<Options['onUploadEvent']>[0];

export function noteComposer(
  root: HTMLElement,
  state: NotesEditorState,
  lifetime: AbortSignal,
  picker: () => Promise<typeof pickAssets>,
  options: {
    pickerFailure?: (message: string) => void;
    uploadMessage?: (event: UploadEvent) => string;
  } = {},
) {
  const get = <T extends HTMLElement>(selector: string) => root.querySelector<T>(selector)!;
  const host = get('#note-tiptap');
  const skeleton = get('.note-editor-skeleton');
  const errors = get('[data-note-upload-errors]');
  const loadError = get('[data-note-editor-load-error]');
  const editorError = get('[data-note-editor-error]');
  let editor: ReturnType<typeof window.TiptapEditor.create> | undefined;
  let mounting: AbortController | undefined;
  let editorLifetime: AbortController | undefined;
  let loadingTimer = 0;
  let picking: AbortController | undefined;
  let uploading = 0;
  let failed = 0;
  let pickerUploading = false;
  const failures = new Map<string, HTMLElement>();

  function setUploading() {
    state.setUploading(uploading > 0 || failed > 0 || pickerUploading);
  }

  function recordUpload(event: UploadEvent, signal: AbortSignal) {
    if (signal.aborted) return;
    const { uploadId, fileName, errorMsg, counts } = event;
    failures.get(uploadId)?.remove();
    failures.delete(uploadId);
    if (event.kind === 'error') {
      const warning = document.createElement('p');
      warning.className = 'write-notice';
      warning.setAttribute('role', 'alert');
      const description = document.createElement('span');
      description.textContent =
        options.uploadMessage?.(event) ??
        errorMsg ??
        (fileName ? `${fileName}：上传失败` : '上传失败');
      const remove = document.createElement('button');
      remove.type = 'button';
      remove.className = 'btn btn-sm btn-ghost';
      remove.textContent = '移除失败图片';
      remove.addEventListener('click', () => editor?.removeUploadByUploadId(uploadId), { signal });
      warning.append(description, remove);
      errors.append(warning);
      failures.set(uploadId, warning);
    }
    failed = counts.error;
    setUploading();
  }

  async function selectImages(signal: AbortSignal) {
    if (picking) return;
    const selection = new AbortController();
    picking = selection;
    const abort = () => selection.abort();
    signal.addEventListener('abort', abort, { once: true });
    try {
      const show = await picker();
      const items = await show(root, selection.signal, (pending) => {
        pickerUploading = pending;
        setUploading();
      });
      if (items.length && !selection.signal.aborted) {
        editor?.insertImagesFromLibrary(JSON.stringify(items));
      }
    } catch (error) {
      if (!selection.signal.aborted)
        options.pickerFailure?.(editorFailure('打开素材库失败', error));
    } finally {
      signal.removeEventListener('abort', abort);
      if (picking === selection) {
        picking = undefined;
        pickerUploading = false;
        setUploading();
      }
    }
  }

  async function mount() {
    if (mounting || editor || lifetime.aborted) return;
    const current = new AbortController();
    const { signal } = current;
    mounting = current;
    editorLifetime = current;
    loadError.hidden = editorError.hidden = true;
    loadingTimer = window.setTimeout(() => {
      skeleton.hidden = false;
    }, 200);
    try {
      await loadBrowserLibrary('tiptap');
      if (signal.aborted) return;
      editor = window.TiptapEditor.create(host, {
        placeholder: '从一个想法开始。输入 / 插入代码、图片、公式或引用…',
        onUpdate: (content_md) => state.update({ content_md }),
        onReady: () => {
          clearTimeout(loadingTimer);
          skeleton.hidden = true;
        },
        onUploadEvent: (event) => recordUpload(event, signal),
        async onImageUpload(file) {
          uploading++;
          setUploading();
          try {
            return await uploadNoteEditorImage('/api/notes/upload', file, signal);
          } finally {
            if (!signal.aborted) {
              uploading--;
              setUploading();
            }
          }
        },
        onPickFromLibrary: () => {
          void selectImages(signal);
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
        (window.TiptapEditor ? editorError : loadError).hidden = false;
      }
    } finally {
      if (mounting === current) {
        clearTimeout(loadingTimer);
        skeleton.hidden = true;
        mounting = undefined;
      }
    }
  }

  function unmount() {
    editorLifetime?.abort();
    editorLifetime = undefined;
    mounting = undefined;
    clearTimeout(loadingTimer);
    skeleton.hidden = true;
    editor?.destroy();
    editor = undefined;
    picking = undefined;
    uploading = failed = 0;
    pickerUploading = false;
    setUploading();
    failures.clear();
    errors.replaceChildren();
  }

  lifetime.addEventListener('abort', unmount, { once: true });
  return {
    mount,
    unmount,
    focus: () => editor?.focus(),
    setMarkdown: (value: string) => editor?.setMarkdown(value),
  };
}

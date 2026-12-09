import { assetUrl } from '@yggdrasil/shared';
import type { pickAssets } from '../../shared/assets/notes-asset-picker';
import { editorFailure, uploadNoteEditorImage } from '../../shared/editor/notes-editor-transport';

export function bindWriteCover(
  root: HTMLElement,
  signal: AbortSignal,
  picker: () => Promise<typeof pickAssets>,
  onChange: (value: string) => void,
) {
  const get = <T extends HTMLElement>(name: string) =>
    root.querySelector<T>(`[data-cover-${name}]`)!;
  const region = root.querySelector<HTMLElement>('[data-write-cover]')!;
  const existing = region.querySelector<HTMLImageElement>('img');
  const empty = get<HTMLElement>('empty');
  const progress = get<HTMLElement>('progress');
  const loading = get<HTMLElement>('loading');
  const dropLabel = get<HTMLElement>('drop-label');
  const dropOver = get<HTMLElement>('drop-over');
  const actions = get<HTMLElement>('actions');
  const error = get<HTMLElement>('error');
  const linkPanel = get<HTMLElement>('url-panel');
  const link = get<HTMLInputElement>('url');
  const replace = get<HTMLLabelElement>('replace');
  const fileInputs = [...root.querySelectorAll<HTMLInputElement>('#write-drawer input[type=file]')];
  const button = (name: string) => get<HTMLButtonElement>(`action="${name}"`);
  let value = existing?.dataset.src ?? '';
  let image = existing;
  let dragging = false;
  let uploading = false;
  let selecting = false;
  let linkOpen = false;
  let lightbox: Promise<void> | undefined;

  function setError(message: string) {
    error.textContent = message;
    error.hidden = !message;
  }

  function render() {
    const filled = value !== '';
    region.dataset.state = uploading ? 'uploading' : filled ? 'filled' : 'empty';
    if (dragging) region.dataset.drag = 'true';
    else delete region.dataset.drag;
    empty.hidden = filled || uploading;
    progress.hidden = !uploading;
    if (image) image.hidden = uploading;
    loading.hidden = !image || image.complete || uploading;
    dropOver.hidden = !dragging || !filled || uploading;
    dropLabel.textContent = dragging ? '松开以上传' : '拖拽、粘贴或点击上传';
    linkPanel.hidden = !linkOpen || filled;
    actions.hidden = !linkPanel.hidden;
    replace.hidden = !filled;
    button('remove').hidden = !filled;
    button('link').hidden = filled;
    button('link').disabled = uploading;
    button('picker').disabled = uploading;
    for (const file of fileInputs) file.disabled = uploading;
  }

  function initLightbox() {
    if (window.__initLightbox) {
      window.__initLightbox('.cover-preview');
      return;
    }
    lightbox ??= new Promise<void>((resolve, reject) => {
      const css = document.createElement('link');
      css.rel = 'stylesheet';
      css.href = assetUrl('/lightbox/lightbox.css');
      const script = document.createElement('script');
      script.src = assetUrl('/lightbox/lightbox.js');
      script.onload = () => resolve();
      script.onerror = () => {
        css.remove();
        script.remove();
        reject();
      };
      document.head.append(css, script);
    });
    void lightbox.then(
      () => window.__initLightbox?.('.cover-preview'),
      () => {
        lightbox = undefined;
      },
    );
  }

  function observeImage(element: HTMLImageElement) {
    const errorMessage = '封面图加载失败，请检查链接';
    element.addEventListener('load', render, { signal });
    element.addEventListener(
      'error',
      () => {
        if (image !== element) return;
        setError(errorMessage);
        render();
      },
      { signal },
    );
    if (element.complete && !element.naturalWidth) setError(errorMessage);
    initLightbox();
  }

  function set(valueAfter: string) {
    if (valueAfter === value) return;
    value = valueAfter;
    image?.remove();
    image = null;
    setError('');
    if (value) {
      image = document.createElement('img');
      image.className = 'lightbox-single';
      image.alt = '封面预览';
      image.dataset.src = value;
      image.src = value.startsWith('/uploads/')
        ? `${value.split('?')[0]}${value.includes('?') ? '&' : '?'}w=600`
        : value;
      region.prepend(image);
      observeImage(image);
    }
    render();
  }

  function change(next: string) {
    set(next);
    onChange(next);
  }

  async function upload(file: File) {
    if (uploading) return;
    uploading = true;
    setError('');
    render();
    try {
      change(await uploadNoteEditorImage('/api/upload', file, signal));
    } catch (cause) {
      if (!signal.aborted) setError(editorFailure('封面上传失败', cause));
    } finally {
      uploading = false;
      render();
    }
  }

  function confirmLink() {
    const next = link.value.trim();
    if (!next) return;
    linkOpen = false;
    change(next);
  }

  if (image) observeImage(image);
  render();
  root.addEventListener(
    'click',
    (event) => {
      const action = (event.target as Element).closest<HTMLElement>('[data-cover-action]')?.dataset
        .coverAction;
      switch (action) {
        case 'confirm':
          confirmLink();
          break;
        case 'cancel':
          linkOpen = false;
          link.value = '';
          render();
          break;
        case 'link':
          link.value = '';
          linkOpen = true;
          render();
          break;
        case 'remove':
          change('');
          break;
        case 'picker':
          if (!selecting && !uploading) {
            selecting = true;
            void picker()
              .then((open) =>
                open(
                  root.querySelector<HTMLElement>('.write-drawer')!,
                  signal,
                  (pending) => {
                    uploading = pending;
                    render();
                  },
                  '选择封面图',
                  false,
                ),
              )
              .then(([picked]) => {
                if (picked) change(picked.src);
              })
              .catch((cause) => {
                if (!signal.aborted) setError(editorFailure('打开素材库失败', cause));
              })
              .finally(() => {
                selecting = false;
              });
          }
          break;
      }
    },
    { signal },
  );
  link.addEventListener(
    'keydown',
    (event) => {
      if (event.key === 'Enter' && !event.isComposing) confirmLink();
      if (event.key === 'Escape') {
        linkOpen = false;
        render();
      }
    },
    { signal },
  );
  region.addEventListener('dragenter', (event) => event.preventDefault(), { signal });
  region.addEventListener(
    'dragover',
    (event) => {
      event.preventDefault();
      if (uploading || dragging) return;
      dragging = true;
      render();
    },
    { signal },
  );
  region.addEventListener(
    'dragleave',
    () => {
      dragging = false;
      render();
    },
    { signal },
  );
  region.addEventListener(
    'drop',
    (event) => {
      event.preventDefault();
      dragging = false;
      render();
      const file = event.dataTransfer?.files[0];
      if (file) void upload(file);
    },
    { signal },
  );
  region.addEventListener(
    'paste',
    (event) => {
      event.preventDefault();
      const file = event.clipboardData?.files[0];
      if (file) void upload(file);
    },
    { signal },
  );
  for (const input of fileInputs) {
    input.addEventListener(
      'change',
      () => {
        const file = input.files?.[0];
        if (file) void upload(file);
        input.value = '';
      },
      { signal },
    );
  }
  return { set, uploading: () => uploading };
}

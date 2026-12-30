import { notesRpc } from '../editor/notes-editor-state';
import { editorFailure, uploadNoteEditorImage } from '../editor/notes-editor-transport';
import { MAX_IMAGE_BYTES, parseMaxImageBytes, validateImageFile } from '../net/fragment';
import { mountModal } from '../ui/modal';
import { bindDebouncedSearch } from '../ui/search-input';

export interface AssetSelection {
  src: string;
  alt?: string;
}
interface Asset {
  path: string;
  filename: string;
  alt: string | null;
}
interface PickerPage {
  assets: Asset[];
  total: number;
  max_file_size_mb?: number;
}

const PAGE_SIZE = 60;

function node<K extends keyof HTMLElementTagNameMap>(tag: K, className: string, text = '') {
  const value = document.createElement(tag);
  value.className = className;
  if (text) value.textContent = text;
  return value;
}

export function pickAssets(
  parent: HTMLElement,
  signal: AbortSignal,
  onUploading: (loading: boolean) => void,
  title = '选择公开素材',
  multi = true,
  before: Node | null = null,
): Promise<AssetSelection[]> {
  if (signal.aborted) return Promise.resolve([]);
  const template = document.querySelector<HTMLTemplateElement>('[data-note-asset-picker]')!;
  const dialog = template.content.firstElementChild!.cloneNode(true) as HTMLElement;
  dialog.querySelector('h2')!.textContent = title;
  if (!multi) dialog.querySelector<HTMLElement>('.asset-modal-foot')!.hidden = true;
  const query = dialog.querySelector<HTMLInputElement>('[data-picker-search]')!;
  const file = dialog.querySelector<HTMLInputElement>('[data-picker-file]')!;
  const field = (name: string) => dialog.querySelector<HTMLElement>(`[data-picker-${name}]`)!;
  const button = (name: string) =>
    dialog.querySelector<HTMLButtonElement>(`[data-picker="${name}"]`)!;
  const selected = new Map<string, AssetSelection>();
  const grid = field('grid');
  const status = field('status');
  const lifetime = new AbortController();
  let loading = false;
  let pending: AbortController | undefined;
  let error = '';
  let assets: Asset[] = [];
  let page = 1;
  let total = 0;
  let maxBytes = MAX_IMAGE_BYTES;
  let uploaded: string | undefined;
  let uploading = false;
  let preview: string | undefined;
  let pickOne: (item: AssetSelection) => void;

  function selection() {
    if (!multi) return;
    field('count').textContent = selected.size
      ? `已选 ${selected.size} 张 · 按勾选顺序插入`
      : '可以多选，插入顺序与勾选顺序一致';
    button('clear').disabled = selected.size === 0;
    button('insert').disabled = selected.size === 0;
    button('insert').textContent = selected.size ? `插入 ${selected.size} 张` : '插入';
    const ordered = [...selected.keys()];
    for (const item of grid.querySelectorAll<HTMLButtonElement>('[data-picker-item]')) {
      const index = ordered.indexOf(item.dataset.pickerItem!);
      item.setAttribute('aria-checked', String(index >= 0));
      if (index >= 0) item.dataset.checked = 'true';
      else delete item.dataset.checked;
      item.querySelector('.asset-pick-order')!.textContent = index >= 0 ? String(index + 1) : '';
    }
  }

  function card(
    src: string,
    thumbnail: string,
    filename: string,
    alt: string | null,
    fresh = false,
  ) {
    const li = node('li', '');
    const pick = node('button', 'asset-pick');
    pick.type = 'button';
    pick.title = filename;
    pick.dataset.pickerItem = src;
    if (multi) pick.setAttribute('role', 'checkbox');
    pick.setAttribute('aria-label', filename);
    const thumb = node('span', 'asset-pick-thumb');
    const image = node('img', '');
    image.src = thumbnail;
    image.alt = '';
    image.loading = 'lazy';
    const order = node('span', 'asset-pick-order');
    order.setAttribute('aria-hidden', 'true');
    thumb.append(image);
    if (multi) thumb.append(order);
    if (fresh) thumb.append(node('span', 'asset-pick-fresh', '刚上传'));
    pick.append(thumb, node('span', 'asset-pick-name', filename));
    li.append(pick);
    pick.addEventListener('click', () => {
      if (!multi) {
        pickOne(alt === null ? { src } : { src, alt });
        return;
      }
      if (!selected.delete(src)) selected.set(src, alt === null ? { src } : { src, alt });
      selection();
    });
    return li;
  }

  function render() {
    const hasItems = assets.length > 0 || uploaded || uploading;
    grid.hidden = Boolean(error || !hasItems);
    status.hidden = Boolean(!error && hasItems);
    status.className = error ? 'asset-modal-error' : 'asset-modal-empty';
    status.setAttribute('role', error ? 'alert' : 'status');
    status.textContent = error || (loading ? '正在读取素材…' : '素材库还是空的，先上传一张图片。');
    for (const region of [field('body'), field('pager')]) {
      if (loading) region.setAttribute('aria-busy', 'true');
      else region.removeAttribute('aria-busy');
    }
    const pages = Math.max(1, Math.ceil(total / PAGE_SIZE));
    field('pager').hidden = pages <= 1;
    field('range').textContent =
      `第 ${(page - 1) * PAGE_SIZE + 1}–${Math.min(page * PAGE_SIZE, total)} 张，共 ${total} 张`;
    field('page').textContent = `${page} / ${pages}`;
    button('previous').disabled = loading || page <= 1;
    button('next').disabled = loading || page >= pages;
    file.disabled = uploading;
    field('upload-label').textContent = uploading ? '上传中…' : '上传新图片';
    if (uploading) file.parentElement?.setAttribute('aria-disabled', 'true');
    else file.parentElement?.removeAttribute('aria-disabled');
    selection();
  }

  function renderGrid() {
    const fragment = document.createDocumentFragment();
    if (uploading) {
      const item = node('li', 'asset-pick');
      item.dataset.uploading = 'true';
      item.setAttribute('aria-label', '正在上传图片');
      item.setAttribute('aria-live', 'polite');
      const thumb = node('span', 'asset-pick-thumb');
      if (preview) {
        const image = node('img', '');
        image.src = preview;
        image.alt = '';
        thumb.append(image);
      }
      thumb.append(node('span', 'asset-pick-progress', '上传中'));
      item.append(thumb, node('span', 'asset-pick-name', '新图片'));
      fragment.append(item);
    }
    if (uploaded && !assets.some((asset) => `/uploads/${asset.path}` === uploaded)) {
      fragment.append(card(uploaded, uploaded, '新上传图片', null, true));
    }
    for (const asset of assets) {
      const src = `/uploads/${asset.path}`;
      fragment.append(card(src, `${src}?thumb=300x300`, asset.filename, asset.alt));
    }
    grid.replaceChildren(fragment);
    render();
  }

  async function load(next: number) {
    pending?.abort();
    const request = new AbortController();
    pending = request;
    loading = true;
    error = '';
    render();
    try {
      const result = await notesRpc<PickerPage>(
        'list_picker_assets',
        { query: query.value, page: next },
        request.signal,
      );
      if (request.signal.aborted) return;
      const last = Math.max(1, Math.ceil(result.total / PAGE_SIZE));
      if (!result.assets.length && next > last) {
        void load(last);
        return;
      }
      page = next;
      total = result.total;
      if (result.max_file_size_mb !== undefined) {
        maxBytes = parseMaxImageBytes(result.max_file_size_mb);
      }
      assets = result.assets;
      renderGrid();
    } catch (reason) {
      if (!request.signal.aborted) error = editorFailure('素材加载失败', reason);
    } finally {
      if (!request.signal.aborted) {
        loading = false;
        render();
      }
    }
  }

  bindDebouncedSearch(query, lifetime.signal, () => void load(1), {
    commitOnEnter: false,
    clearOnEscape: false,
    onInput: () => pending?.abort(),
  });
  file.addEventListener('change', async () => {
    const upload = file.files?.[0];
    file.value = '';
    if (!upload || uploading) return;
    const invalid = validateImageFile(upload, maxBytes);
    if (invalid) {
      error = `上传失败：${invalid}`;
    } else {
      error = '';
      uploading = true;
      onUploading(true);
      preview = URL.createObjectURL(upload);
      renderGrid();
      try {
        uploaded = await uploadNoteEditorImage('/api/upload', upload, lifetime.signal);
        if (multi && !selected.delete(uploaded)) selected.set(uploaded, { src: uploaded });
      } catch (reason) {
        error = editorFailure('上传失败', reason);
      } finally {
        onUploading(false);
        if (preview) URL.revokeObjectURL(preview);
        preview = undefined;
        uploading = false;
      }
    }
    if (!lifetime.signal.aborted) renderGrid();
  });

  return new Promise((complete) => {
    let result: AssetSelection[] = [];
    const finish = () => {
      lifetime.abort();
      pending?.abort();
      signal.removeEventListener('abort', finish);
      complete(result);
    };
    signal.addEventListener('abort', finish, { once: true });
    const close = mountModal(dialog, parent, signal, finish, before);
    pickOne = (item) => {
      result = [item];
      close();
    };
    button('close').addEventListener('click', close);
    button('clear').addEventListener('click', () => {
      selected.clear();
      selection();
    });
    button('previous').addEventListener('click', () => void load(page - 1));
    button('next').addEventListener('click', () => void load(page + 1));
    button('insert').addEventListener('click', () => {
      result = [...selected.values()];
      close();
    });
    void load(1);
  });
}

import { assetUrl } from '@yggdrasil/shared';
import { showNoteToast } from '../../shared/editor/notes-editor-settings';
import { notesRpc } from '../../shared/editor/notes-editor-state';
import { editorFailure } from '../../shared/editor/notes-editor-transport';
import { mountModal } from '../../shared/ui/modal';
import { bindSelect } from '../shared/admin-controls';
import { openFloatingMenu } from '../shared/admin-floating-menu';
import { assetUploader, formatAssetBytes } from './admin-asset-upload';

interface Outcome {
  success: boolean;
  message: string;
}
interface Removed extends Outcome {
  deleted_count: number;
  freed_bytes: number;
  failures: number;
}

const root = document.querySelector<HTMLElement>('[data-admin-assets]')!;
const field = <T extends HTMLElement>(selector: string) => root.querySelector<T>(selector)!;
const data = <T extends HTMLElement>(name: string) => field<T>(`[data-asset-${name}]`);
const template = (name: string) => data<HTMLTemplateElement>(name);
const clone = (name: string) =>
  template(name).content.firstElementChild!.cloneNode(true) as HTMLElement;
const action = (name: string) => data<HTMLButtonElement>(`action="${name}"`);
const alive = new AbortController();
const { signal } = alive;
const tabs = data('tabs');
const thumb = tabs.querySelector<HTMLElement>('.segmented-thumb')!;
const choices = [...tabs.querySelectorAll<HTMLButtonElement>('[data-asset-filter]')];
const search = data<HTMLInputElement>('search');
const slot = data('slot');
const batch = data('batch');
const selection = new Set<string>();
const docked = () => matchMedia('(min-width:1100px)').matches;
let list = data('list');
let active: string | undefined;
let page = 1;
let filter = 'all';
let order = 'created';
let query = '';
let debounce = 0;
let busy = false;
let listRequest: AbortController | undefined;
let detailRequest: AbortController | undefined;
let closeMenu: ((focus?: boolean) => void) | undefined;
let closeConfirm: (() => void) | undefined;
let lightbox: Promise<void> | undefined;

const upload = assetUploader(root, signal, () => void load());
const sort = bindSelect(
  field('#admin-assets-sort').closest<HTMLElement>('[data-native-select]')!,
  (value) => {
    order = value;
    page = 1;
    void load();
  },
);

function activeChoice() {
  return Math.max(
    0,
    choices.findIndex((choice) => choice.dataset.assetFilter === filter),
  );
}

function measureThumb() {
  const item = choices[activeChoice()];
  thumb.style.transform = `translate(${item.offsetLeft}px, ${item.offsetTop}px)`;
  thumb.style.width = `${item.offsetWidth}px`;
  thumb.style.height = `${item.offsetHeight}px`;
  thumb.style.opacity = '1';
  tabs.dataset.ready = 'true';
}

function markTabs() {
  const current = choices[activeChoice()];
  for (const choice of choices) {
    const selected = choice === current;
    choice.tabIndex = selected ? 0 : -1;
    choice.setAttribute('aria-selected', String(selected));
    if (selected) choice.dataset.active = 'true';
    else delete choice.dataset.active;
  }
  measureThumb();
}

const resize = new ResizeObserver(measureThumb);
resize.observe(tabs);

function mark() {
  for (const tile of list.querySelectorAll<HTMLElement>('[data-asset-id]')) {
    const id = tile.dataset.assetId!;
    if (id === active) tile.dataset.active = 'true';
    else delete tile.dataset.active;
    tile.querySelector('.asset-tile-open')!.setAttribute('aria-pressed', String(id === active));
    const checked = selection.has(id);
    if (checked) tile.dataset.checked = 'true';
    else delete tile.dataset.checked;
    const box = tile.querySelector('input');
    if (box) {
      box.checked = checked;
      box.parentElement!.title = checked ? '取消选择' : '选择';
    }
  }
  batch.hidden = !selection.size;
  batch.querySelector('.batch-bar-count')!.textContent = `已选 ${selection.size} 张`;
  action('batch-delete').disabled = busy;
}

function listStats(next: HTMLElement) {
  const summary = next.querySelector<HTMLTemplateElement>('[data-asset-list-summary]')?.content;
  if (!summary) return;
  data('summary').textContent = summary.querySelector('[data-summary]')!.textContent;
  for (const tab of choices) {
    const count = tab.querySelector<HTMLElement>('[data-asset-tab-count]')!;
    count.textContent = summary.querySelector(
      `[data-count-${tab.dataset.assetFilter}]`,
    )!.textContent;
    count.hidden = false;
  }
  measureThumb();
}

function bindLightbox() {
  if (window.__initLightbox) {
    window.__initLightbox('.assets-lightbox');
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
    () => window.__initLightbox?.('.assets-lightbox'),
    () => {
      lightbox = undefined;
    },
  );
}

function showDetail(next: HTMLElement) {
  const current = slot.querySelector<HTMLElement>('[data-asset-detail]');
  if (
    current &&
    current.dataset.assetDetail === next.dataset.assetDetail &&
    current.contains(document.activeElement)
  ) {
    return;
  }
  window.__closeLightboxFor?.('.assets-lightbox');
  slot.replaceChildren(next);
  slot.hidden = false;
  root.dataset.detail = 'true';
  bindLightbox();
}

function hideDetail() {
  detailRequest?.abort();
  window.__closeLightboxFor?.('.assets-lightbox');
  active = undefined;
  slot.replaceChildren();
  slot.hidden = true;
  delete root.dataset.detail;
  mark();
}

async function htmlPart(url: string, selector: string, request: AbortController) {
  const response = await fetch(url, { signal: request.signal, cache: 'no-store' });
  if (!response.ok || response.redirected) throw new Error('服务暂时不可用');
  const holder = document.createElement('template');
  holder.innerHTML = await response.text();
  const content = holder.content.querySelector<HTMLElement>(selector);
  if (!content) throw new Error('服务暂时不可用');
  request.signal.throwIfAborted();
  return content;
}

async function openDetail(id: string) {
  const current = slot.querySelector<HTMLElement>('[data-asset-detail]');
  if (active === id && current?.dataset.assetDetail === id) return;
  detailRequest?.abort();
  const request = new AbortController();
  detailRequest = request;
  active = id;
  mark();
  try {
    const next = await htmlPart(
      `/admin/fragments/assets/${encodeURIComponent(id)}`,
      '[data-asset-detail]',
      request,
    );
    if (!request.signal.aborted && active === id) showDetail(next);
  } catch {
    if (request.signal.aborted) return;
    slot.replaceChildren(clone('detail-error'));
    slot.hidden = false;
    root.dataset.detail = 'true';
  } finally {
    if (detailRequest === request) detailRequest = undefined;
  }
}

function updateDetail(next: HTMLElement) {
  const valid = Boolean(active && next.querySelector(`[data-asset-id="${CSS.escape(active)}"]`));
  const initial = next.querySelector<HTMLTemplateElement>('[data-asset-list-detail]')?.content
    .firstElementChild;
  const candidate = initial instanceof HTMLElement ? initial : undefined;
  if (candidate && (candidate.dataset.assetDetail === active || (!valid && docked()))) {
    detailRequest?.abort();
    active = candidate.dataset.assetDetail;
    showDetail(candidate.cloneNode(true) as HTMLElement);
  } else if (!valid) {
    const first = next.querySelector<HTMLElement>('[data-asset-id]');
    if (first && docked()) void openDetail(first.dataset.assetId!);
    else hideDetail();
  }
}

async function load() {
  listRequest?.abort();
  closeMenu?.();
  const request = new AbortController();
  listRequest = request;
  const oldGrid = list.querySelector('.asset-grid');
  oldGrid?.setAttribute('aria-busy', 'true');
  let timer: number | undefined;
  if (!oldGrid) {
    list.replaceChildren();
    timer = window.setTimeout(() => {
      if (listRequest === request) list.append(clone('loading'));
    }, 180);
  }
  const params = new URLSearchParams({
    page: String(page),
    filter,
    sort: order,
    q: query,
    dock: String(docked()),
  });
  if (active) params.set('active', active);
  try {
    const next = await htmlPart(`/admin/fragments/assets?${params}`, '[data-asset-list]', request);
    const focused = document.activeElement;
    const focusId =
      focused instanceof HTMLElement
        ? focused.closest<HTMLElement>('[data-asset-id]')?.dataset.assetId
        : undefined;
    list.replaceWith(next);
    list = next;
    listStats(next);
    if (next.querySelector('[data-asset-list-summary]')) updateDetail(next);
    mark();
    if (focusId) {
      const row = next.querySelector(`[data-asset-id="${CSS.escape(focusId)}"]`);
      row
        ?.querySelector<HTMLElement>(focused instanceof HTMLInputElement ? 'input' : 'button')
        ?.focus({ preventScroll: true });
    }
  } catch {
    if (request.signal.aborted) return;
    const fallback = clone('load-error');
    list.replaceWith(fallback);
    list = fallback;
  } finally {
    clearTimeout(timer);
    oldGrid?.removeAttribute('aria-busy');
    if (listRequest === request) listRequest = undefined;
  }
}

async function saveAlt(input: HTMLInputElement) {
  const id = input.closest<HTMLElement>('[data-asset-detail]')?.dataset.assetDetail;
  const next = input.value.trim();
  if (!id || input.disabled || next === input.defaultValue.trim()) return;
  input.disabled = true;
  try {
    const result = await notesRpc<Outcome>('update_asset_alt', { id, alt: next }, signal);
    if (!result.success) throw new Error(result.message);
    showNoteToast('替代文本已保存');
    if (input.isConnected) {
      input.defaultValue = next;
      const preview = slot.querySelector<HTMLImageElement>('.asset-detail-preview img')!;
      preview.alt = next;
      slot.querySelector<HTMLElement>('.asset-detail-warn')!.hidden = Boolean(next);
    }
    await load();
  } catch (error) {
    if (!signal.aborted) showNoteToast(editorFailure('保存失败', error), 'danger');
  } finally {
    input.disabled = false;
  }
}

async function copy() {
  const path = slot.querySelector('.asset-detail-path')?.textContent;
  if (!path) return;
  const value = `${location.origin}${path}`;
  try {
    await navigator.clipboard.writeText(value);
    showNoteToast('已复制图片链接');
  } catch {
    const current = document.activeElement;
    const text = document.createElement('textarea');
    text.value = value;
    text.style.position = 'fixed';
    text.style.opacity = '0';
    root.append(text);
    text.select();
    const copied = document.execCommand('copy');
    text.remove();
    if (current instanceof HTMLElement) current.focus({ preventScroll: true });
    showNoteToast(
      copied ? '已复制图片链接' : '复制失败，请手动复制路径',
      copied ? 'success' : 'danger',
    );
  }
}

function menu(last = false) {
  if (closeMenu) {
    closeMenu();
    return;
  }
  const panel = clone('menu');
  if (!Number(list.dataset.purgeable)) {
    const purge = panel.querySelector('[data-asset-action="purge"]')!;
    purge.setAttribute('aria-disabled', 'true');
    purge.setAttribute('title', '没有上传满 7 天的未引用素材');
  }
  closeMenu = openFloatingMenu(
    action('more'),
    panel,
    () => {
      closeMenu = undefined;
    },
    last,
  );
}

async function mutate(kind: 'rebuild' | 'purge' | 'batch-delete' | 'delete', id?: string) {
  if (busy) return;
  busy = true;
  mark();
  const prefix = {
    rebuild: '重建失败',
    purge: '清理失败',
    'batch-delete': '批量删除失败',
    delete: '删除失败',
  }[kind];
  try {
    if (kind === 'purge' || kind === 'batch-delete') {
      const result =
        kind === 'purge'
          ? await notesRpc<Removed>('purge_orphan_assets', {}, signal)
          : await notesRpc<Removed>('batch_delete_assets', { ids: [...selection] }, signal);
      let message =
        kind === 'purge'
          ? `已清理 ${result.deleted_count} 张未引用素材，释放 ${formatAssetBytes(result.freed_bytes)}`
          : result.message;
      if (kind === 'batch-delete' && result.freed_bytes > 0)
        message += `，释放 ${formatAssetBytes(result.freed_bytes)}`;
      if (result.failures > 0)
        message +=
          kind === 'purge'
            ? `（${result.failures} 个文件删除失败）`
            : `（${result.failures} 项失败）`;
      showNoteToast(message, kind === 'batch-delete' && result.failures > 0 ? 'danger' : 'success');
      if (kind === 'batch-delete') selection.clear();
    } else {
      const result =
        kind === 'delete'
          ? await notesRpc<Outcome>('delete_asset', { id }, signal)
          : await notesRpc<Outcome>('rebuild_assets_index', {}, signal);
      if (kind === 'delete' && !result.success) {
        showNoteToast(result.message, 'danger');
        return;
      }
      showNoteToast(result.message);
      if (kind === 'delete' && id) {
        selection.delete(id);
        if (active === id) hideDetail();
      }
    }
    await load();
  } catch (error) {
    if (!signal.aborted) showNoteToast(editorFailure(prefix, error), 'danger');
  } finally {
    busy = false;
    mark();
  }
}

function confirmMutation(kind: 'purge' | 'batch-delete' | 'delete') {
  if (closeConfirm || busy || (kind === 'delete' && !active)) return;
  const [title, description, verb] =
    kind === 'purge'
      ? [
          '清理未引用的素材？',
          template('list-summary').content.querySelector('[data-purge-copy]')!.textContent!,
          '清理',
        ]
      : kind === 'batch-delete'
        ? [
            '删除所选图片？',
            `${selection.size} 张未引用的图片会从素材库和磁盘上删除，无法恢复。`,
            '删除',
          ]
        : [
            '删除这张图片？',
            `「${slot.querySelector('.asset-detail-name')!.textContent}」会从素材库和磁盘上删除，无法恢复。`,
            '删除',
          ];
  const overlay = clone('confirm');
  overlay.querySelector('h2')!.textContent = title;
  overlay.querySelector('p')!.textContent = description;
  const apply = overlay.querySelector('[data-asset-confirm-apply]')!;
  apply.textContent = verb;
  const target = active;
  const close = mountModal(overlay, root, signal, () => {
    closeConfirm = undefined;
  });
  closeConfirm = close;
  overlay.querySelector('[data-asset-confirm-cancel]')!.addEventListener('click', close);
  apply.addEventListener('click', () => {
    close();
    void mutate(kind, target);
  });
}

function commitSearch() {
  clearTimeout(debounce);
  const next = search.value;
  if (query === next) return;
  query = next;
  page = 1;
  void load();
}

search.addEventListener(
  'input',
  () => {
    clearTimeout(debounce);
    debounce = window.setTimeout(commitSearch, 300);
  },
  { signal },
);
search.addEventListener(
  'keydown',
  (event) => {
    if (event.key === 'Escape' && search.value) {
      event.preventDefault();
      search.value = '';
      clearTimeout(debounce);
      debounce = window.setTimeout(commitSearch, 300);
    }
  },
  { signal },
);
tabs.addEventListener(
  'keydown',
  (event) => {
    const index = activeChoice();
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
    choices[next].click();
  },
  { signal },
);
action('more').addEventListener(
  'keydown',
  (event) => {
    if (closeMenu || !['ArrowDown', 'ArrowUp'].includes(event.key)) return;
    event.preventDefault();
    menu(event.key === 'ArrowUp');
  },
  { signal },
);
slot.addEventListener(
  'focusout',
  (event) => {
    if (event.target instanceof HTMLInputElement && event.target.id === 'asset-alt')
      void saveAlt(event.target);
  },
  { signal },
);
slot.addEventListener(
  'keydown',
  (event) => {
    if (event.key !== 'Enter' || event.isComposing) return;
    if (event.target instanceof HTMLInputElement && event.target.id === 'asset-alt') {
      event.preventDefault();
      void saveAlt(event.target);
    }
  },
  { signal },
);
root.addEventListener(
  'change',
  (event) => {
    const input = event.target;
    if (!(input instanceof HTMLInputElement) || input.type !== 'checkbox') return;
    const id = input.closest<HTMLElement>('[data-asset-id]')?.dataset.assetId;
    if (!id) return;
    if (input.checked) selection.add(id);
    else selection.delete(id);
    mark();
  },
  { signal },
);
root.addEventListener(
  'click',
  (event) => {
    const target = (event.target as Element).closest<HTMLButtonElement>('button');
    if (!target || target.disabled) return;
    const picked = target.dataset.assetFilter;
    if (picked && picked !== filter) {
      filter = picked;
      page = 1;
      markTabs();
      void load();
      return;
    }
    if (target.hasAttribute('data-retry')) {
      if (slot.contains(target) && active) void openDetail(active);
      else void load();
      return;
    }
    const name = target.dataset.assetAction;
    switch (name) {
      case 'upload':
        upload();
        break;
      case 'open': {
        const id = target.closest<HTMLElement>('[data-asset-id]')!.dataset.assetId!;
        void openDetail(id);
        break;
      }
      case 'close':
        hideDetail();
        break;
      case 'previous':
      case 'next':
        page += name === 'next' ? 1 : -1;
        void load();
        break;
      case 'reset':
        search.value = '';
        commitSearch();
        break;
      case 'more':
        menu();
        break;
      case 'copy':
        void copy();
        break;
      case 'purge':
      case 'delete':
      case 'batch-delete':
        if (target.getAttribute('aria-disabled') === 'true') return;
        closeMenu?.(true);
        confirmMutation(name);
        break;
      case 'rebuild':
        closeMenu?.(true);
        void mutate('rebuild');
        break;
      case 'cancel-selection':
        selection.clear();
        mark();
        break;
    }
  },
  { signal },
);

sort.set(order);
markTabs();
if (docked()) updateDetail(list);
mark();
window.addEventListener(
  'pagehide',
  (event) => {
    if (event.persisted) return;
    clearTimeout(debounce);
    resize.disconnect();
    listRequest?.abort();
    detailRequest?.abort();
    alive.abort();
  },
  { signal },
);

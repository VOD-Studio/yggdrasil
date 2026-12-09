import { assetUrl } from '@yggdrasil/shared';
import type { pickAssets } from '../../shared/assets/notes-asset-picker';
import { showNoteToast } from '../../shared/editor/notes-editor-settings';
import { notesRpc } from '../../shared/editor/notes-editor-state';
import { editorFailure } from '../../shared/editor/notes-editor-transport';
import { clearFriendWrite, rememberFriendWrite } from '../../shared/friends/friend-write-feedback';
import { mountModal } from '../../shared/ui/modal';

interface FriendValues {
  name: string;
  url: string;
  avatar_url: string | null;
  description: string;
  sort_order: number;
  is_active: boolean;
}

const root = document.querySelector<HTMLElement>('.admin-friends')!;
const form = root.querySelector<HTMLFormElement>('.admin-friend-form')!;
const list = () => root.querySelector<HTMLElement>('[data-friend-list]')!;
const field = (key: string) => form.querySelector<HTMLInputElement>(`#friend-${key}`)!;
const name = field('name');
const url = field('url');
const avatar = field('avatar');
const description = form.querySelector('textarea')!;
const order = field('order');
const preview = form.querySelector<HTMLElement>('[data-friend-avatar-preview]')!;
const button = (action: string) =>
  form.querySelector<HTMLButtonElement>(`[data-friend-action="${action}"]`)!;
const active = button('active');
const submit = form.querySelector<HTMLButtonElement>('[type="submit"]')!;
const image = document.createElement('img');
image.alt = '';
const lifetime = new AbortController();
const { signal } = lifetime;
let selected: number | null = null;
let busy = false;
let dragging: HTMLElement | null = null;
let dropTarget: HTMLElement | null = null;
let reordering = false;
let picking = false;
let pickerModule: Promise<typeof pickAssets> | undefined;
let dismissDelete: (() => void) | undefined;
let failedAvatar = '';
let previewUrl = '';

const nextOrder = () => list().dataset.nextOrder ?? '10';
const rows = () => Array.from(list().querySelectorAll<HTMLElement>('.admin-friend'));

function initial() {
  preview.textContent = Array.from(name.value.trim())[0]?.toUpperCase() ?? '?';
}

function updateAvatar() {
  const next = avatar.value.trim();
  if (!next || next === failedAvatar) {
    initial();
  } else if (previewUrl !== next || !image.isConnected) {
    previewUrl = next;
    image.src = next;
    preview.replaceChildren(image);
  }
}

image.addEventListener('error', () => {
  failedAvatar = previewUrl;
  initial();
});

function integer(): number | undefined {
  const raw = order.value.trim();
  if (!/^[+-]?\d+$/.test(raw)) return undefined;
  const value = Number(raw);
  return value >= -2_147_483_648 && value <= 2_147_483_647 ? value : undefined;
}

function render() {
  const editing = selected !== null;
  const valid = integer() !== undefined;
  order.toggleAttribute('data-invalid', !valid);
  if (valid) order.removeAttribute('aria-invalid');
  else order.setAttribute('aria-invalid', 'true');
  form.querySelector<HTMLElement>('[data-friend-order-error]')!.hidden = valid;
  submit.disabled = busy || !name.value.trim() || !url.value.trim() || !valid;
  submit.textContent = busy ? '保存中…' : editing ? '保存修改' : '添加';
  button('delete').hidden = !editing;
  button('delete').disabled = busy;
  button('new').hidden = !editing;
}

function values(row: HTMLElement): FriendValues {
  return {
    name: row.dataset.name ?? '',
    url: row.dataset.url ?? '',
    avatar_url: row.dataset.avatar ?? null,
    description: row.dataset.desc ?? '',
    sort_order: Number(row.dataset.sort),
    is_active: row.dataset.active === 'true',
  };
}

function markSelected() {
  for (const row of rows()) {
    const editing = Number(row.dataset.friendId) === selected;
    if (editing) row.dataset.editing = 'true';
    else delete row.dataset.editing;
    row.querySelector<HTMLElement>('[data-friend-editing]')!.hidden = !editing;
  }
}

function edit(row?: HTMLElement) {
  selected = row ? Number(row.dataset.friendId) : null;
  const data = row ? values(row) : undefined;
  name.value = data?.name ?? '';
  url.value = data?.url ?? '';
  avatar.value = data?.avatar_url ?? '';
  description.value = data?.description ?? '';
  order.value = data ? String(data.sort_order) : nextOrder();
  active.setAttribute('aria-checked', String(data?.is_active ?? true));
  form.querySelector('h2')!.textContent = row ? '编辑友链' : '添加友链';
  failedAvatar = '';
  updateAvatar();
  markSelected();
  render();
}

function showImageFallback(image: HTMLImageElement) {
  if (!image.matches('[data-friend-avatar]')) return;
  image.hidden = true;
  (image.nextElementSibling as HTMLElement).hidden = false;
}
root.addEventListener(
  'error',
  (event) => {
    if (event.target instanceof HTMLImageElement) showImageFallback(event.target);
  },
  { capture: true, signal },
);
for (const image of root.querySelectorAll<HTMLImageElement>('[data-friend-avatar]')) {
  if (image.complete && !image.naturalWidth) showImageFallback(image);
}

async function refresh() {
  const response = await fetch('/admin/fragments/friends', { signal });
  if (!response.ok || response.redirected) throw new Error('友链加载失败');
  const markup = document.createElement('template');
  markup.innerHTML = await response.text();
  const node = markup.content.querySelector('[data-friend-list]');
  if (signal.aborted || !node) return;
  list().replaceWith(node);
  if (selected !== null && !rows().some((row) => Number(row.dataset.friendId) === selected)) edit();
  markSelected();
}

function reportWriteError(action: string, error: unknown, receipt?: string) {
  if (signal.aborted) return;
  if (error instanceof DOMException && error.name === 'NetworkError') {
    // 换页时浏览器可能在 pagehide 之前中止当前文档读取响应。
    // 保留回执，新文档仍能读取已执行的写入结果。
    showNoteToast(editorFailure(action, error), 'danger');
  } else if (clearFriendWrite(receipt)) {
    showNoteToast(editorFailure(action, error), 'danger');
  }
}

async function save(event: Event) {
  event.preventDefault();
  if (submit.disabled || busy) return;
  const sort = integer();
  if (sort === undefined) return;
  busy = true;
  render();
  const data: FriendValues = {
    name: name.value.trim(),
    url: url.value.trim(),
    avatar_url: avatar.value.trim() || null,
    description: description.value.trim(),
    sort_order: sort,
    is_active: active.getAttribute('aria-checked') === 'true',
  };
  const editing = selected !== null;
  const success = editing ? '友链已保存' : '友链已添加';
  const receipt = rememberFriendWrite(success, '保存失败');
  try {
    const id = selected;
    if (id !== null) {
      await notesRpc('update_friend_link', { id, ...data }, receipt ? undefined : signal, receipt);
    } else {
      await notesRpc('create_friend_link', data, receipt ? undefined : signal, receipt);
    }
    if (signal.aborted) return;
    if (clearFriendWrite(receipt)) showNoteToast(success);
    edit();
    const resetOrder = order.value;
    await refresh().catch((error) => {
      if (!signal.aborted) showNoteToast(editorFailure('友链加载失败', error), 'danger');
    });
    if (!selected && order.value === resetOrder) order.value = nextOrder();
  } catch (error) {
    reportWriteError('保存失败', error, receipt);
  } finally {
    busy = false;
    render();
  }
}

async function remove() {
  if (selected === null || busy) return;
  const id = selected;
  const receipt = rememberFriendWrite('友链已删除', '删除失败');
  busy = true;
  render();
  try {
    await notesRpc('delete_friend_link', { id }, receipt ? undefined : signal, receipt);
    if (signal.aborted) return;
    edit();
    if (clearFriendWrite(receipt)) showNoteToast('友链已删除');
    await refresh().catch((error) => {
      if (!signal.aborted) showNoteToast(editorFailure('友链加载失败', error), 'danger');
    });
  } catch (error) {
    reportWriteError('删除失败', error, receipt);
  } finally {
    busy = false;
    render();
  }
}

function confirm() {
  if (dismissDelete || busy) return;
  const template = root.querySelector<HTMLTemplateElement>('[data-friend-confirm]')!;
  const overlay = template.content.firstElementChild!.cloneNode(true) as HTMLElement;
  overlay.querySelector('[data-friend-delete-message]')!.textContent =
    `「${name.value}」会从友链页移除，无法恢复。只想暂时隐藏可以关闭「在前台展示」。`;
  dismissDelete = mountModal(overlay, form.parentElement!, signal, () => {
    dismissDelete = undefined;
  });
}

async function assets() {
  if (picking) return;
  picking = true;
  const id = selected;
  try {
    const url = assetUrl('/yggdrasil-core/yggdrasil-asset-picker.js');
    pickerModule ??= import(/* @vite-ignore */ url).then(
      (module: { pickAssets: typeof pickAssets }) => module.pickAssets,
    );
    const [item] = await (await pickerModule)(
      form.parentElement!,
      signal,
      () => {},
      '选择头像',
      false,
    );
    if (!item || selected !== id || signal.aborted) return;
    avatar.value = item.src;
    failedAvatar = '';
    updateAvatar();
  } catch (error) {
    pickerModule = undefined;
    if (!signal.aborted) showNoteToast(editorFailure('素材库加载失败', error), 'danger');
  } finally {
    picking = false;
  }
}

function stopDrag() {
  if (dragging) delete dragging.dataset.dragging;
  if (dropTarget) delete dropTarget.dataset.drop;
  dragging = null;
  dropTarget = null;
}

async function reorder(from: HTMLElement, to: HTMLElement) {
  if (from === to || reordering) return;
  const container = from.parentElement!;
  const before = rows();
  const target = before.indexOf(to);
  if (before.indexOf(from) < target) to.after(from);
  else to.before(from);
  const changed = rows().flatMap((row, index) => {
    const sort = (index + 1) * 10;
    row
      .querySelector('button')!
      .setAttribute('aria-label', `调整「${row.dataset.name}」的顺序，当前第 ${index + 1} 位`);
    if (Number(row.dataset.sort) === sort) return [];
    row.dataset.sort = String(sort);
    row.querySelector('.admin-friend-order')!.textContent = String(sort);
    return [{ id: Number(row.dataset.friendId), ...values(row) }];
  });
  if (!changed.length) return;
  reordering = true;
  container.setAttribute('aria-busy', 'true');
  try {
    for (const item of changed) {
      await notesRpc('update_friend_link', item, signal);
    }
    if (!signal.aborted) showNoteToast('顺序已保存');
  } catch (error) {
    if (signal.aborted) return;
    showNoteToast(editorFailure('顺序保存失败', error), 'danger');
    await refresh().catch(() => {});
  } finally {
    reordering = false;
    container.removeAttribute('aria-busy');
  }
}

function targetRow(event: Event) {
  return event.target instanceof Element
    ? event.target.closest<HTMLElement>('.admin-friend')
    : null;
}
root.addEventListener(
  'dragstart',
  (event) => {
    dragging = targetRow(event);
    if (!dragging || reordering) return;
    dragging.dataset.dragging = 'true';
    event.dataTransfer?.setData('text/plain', dragging.dataset.friendId!);
  },
  { signal },
);
root.addEventListener(
  'dragover',
  (event) => {
    const row = targetRow(event);
    if (!dragging || !row) return;
    event.preventDefault();
    if (dropTarget) delete dropTarget.dataset.drop;
    dropTarget = row;
    if (row !== dragging) row.dataset.drop = 'true';
  },
  { signal },
);
root.addEventListener(
  'drop',
  (event) => {
    const row = targetRow(event);
    if (!dragging || !row) return;
    event.preventDefault();
    void reorder(dragging, row);
    stopDrag();
  },
  { signal },
);
root.addEventListener('dragend', stopDrag, { signal });
root.addEventListener(
  'keydown',
  (event) => {
    if (!(event.target instanceof Element) || !event.target.matches('.admin-friend-grip')) return;
    const row = targetRow(event);
    const next =
      event.key === 'ArrowUp'
        ? row?.previousElementSibling
        : event.key === 'ArrowDown'
          ? row?.nextElementSibling
          : null;
    if (!row || !(next instanceof HTMLElement)) return;
    event.preventDefault();
    void reorder(row, next);
  },
  { signal },
);

root.addEventListener(
  'click',
  async (event) => {
    if (!(event.target instanceof Element)) return;
    const control = event.target.closest<HTMLButtonElement>('button');
    if (!control || control.disabled) return;
    switch (control.dataset.friendAction) {
      case 'edit': {
        const row = targetRow(event);
        if (row && !busy) edit(row);
        break;
      }
      case 'active':
        active.setAttribute('aria-checked', String(active.getAttribute('aria-checked') !== 'true'));
        break;
      case 'new':
        if (!busy) edit();
        break;
      case 'picker':
        void assets();
        break;
      case 'delete':
        confirm();
        break;
      case 'confirm-delete':
        dismissDelete?.();
        void remove();
        break;
      case 'cancel-delete':
        dismissDelete?.();
        break;
      default:
        if (control.hasAttribute('data-retry')) {
          control.disabled = true;
          try {
            await refresh();
          } catch (error) {
            if (!signal.aborted) showNoteToast(editorFailure('友链加载失败', error), 'danger');
          } finally {
            control.disabled = false;
          }
        }
    }
  },
  { signal },
);
form.addEventListener('submit', (event) => void save(event), { signal });
form.addEventListener(
  'input',
  (event) => {
    if (event.target === avatar) failedAvatar = '';
    if (event.target === name || event.target === avatar) updateAvatar();
    render();
  },
  { signal },
);
window.addEventListener(
  'pagehide',
  (event) => {
    if (!event.persisted) lifetime.abort();
  },
  { signal },
);

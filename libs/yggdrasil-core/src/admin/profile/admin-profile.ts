import { assetUrl } from '@yggdrasil/shared';
import type { pickAssets } from '../../shared/assets/notes-asset-picker';
import { showNoteToast } from '../../shared/editor/notes-editor-settings';
import { notesRpc } from '../../shared/editor/notes-editor-state';
import { editorFailure, uploadNoteEditorImage } from '../../shared/editor/notes-editor-transport';

interface Profile {
  username: string;
  email: string;
  display_name: string | null;
  avatar_url: string | null;
}

const root = document.querySelector<HTMLElement>('.admin-profile')!;
const info = root.querySelector<HTMLFormElement>('[data-profile-info]')!;
const password = root.querySelector<HTMLFormElement>('[data-profile-password]')!;
const lifetime = new AbortController();
const { signal } = lifetime;

bindInfo(info);
bindPassword(password);

function bindInfo(form: HTMLFormElement) {
  const input = (field: string) => form.querySelector<HTMLInputElement>(`#profile-${field}`)!;
  const display = input('display');
  const email = input('email');
  const avatar = form.querySelector<HTMLElement>('[data-profile-avatar]')!;
  const remove = form.querySelector<HTMLButtonElement>('[data-profile-action="remove"]')!;
  const choose = form.querySelector<HTMLButtonElement>('[data-profile-action="select"]')!;
  const submit = form.querySelector<HTMLButtonElement>('[type="submit"]')!;
  const file = form.querySelector<HTMLInputElement>('input[type="file"]')!;
  const uploadText = form.querySelector<HTMLElement>('[data-profile-upload-label]')!;
  const username = form.querySelector<HTMLElement>('.admin-profile-readonly')!.textContent!;
  let currentAvatar = avatar.dataset.avatar ?? null;
  let before = { display: display.value, email: email.value, avatar: currentAvatar };
  let busy = false;
  let uploading = false;
  let choosing = false;
  let failed = false;
  let picker: Promise<typeof pickAssets> | undefined;

  function render() {
    const dirty =
      display.value.trim() !== before.display ||
      email.value.trim() !== before.email ||
      currentAvatar !== before.avatar;
    submit.disabled = busy || !dirty;
    submit.textContent = busy ? '保存中…' : '保存';
    remove.hidden = currentAvatar === null;
    uploadText.textContent = uploading ? '上传中…' : '上传';
    file.disabled = uploading;
    if (uploading) file.parentElement?.setAttribute('aria-disabled', 'true');
    else file.parentElement?.removeAttribute('aria-disabled');
  }

  function renderAvatar() {
    if (!currentAvatar || failed) {
      avatar.textContent = Array.from(display.value.trim() || username)[0]?.toUpperCase() || '';
      return;
    }
    const absolute = new URL(currentAvatar, location.href).href;
    if (avatar.querySelector('img')?.src === absolute) return;
    const image = document.createElement('img');
    image.src = currentAvatar;
    image.alt = '';
    avatar.replaceChildren(image);
  }

  avatar.addEventListener(
    'error',
    () => {
      failed = true;
      renderAvatar();
    },
    { capture: true, signal },
  );
  const prior = avatar.querySelector('img');
  if (prior?.complete && !prior.naturalWidth) {
    failed = true;
    renderAvatar();
  }

  function updateSidebar(user: Profile) {
    const label = user.display_name ?? user.username;
    for (const column of document.querySelectorAll<HTMLElement>('.admin-user-link')) {
      const text = column.querySelector('.admin-user-name');
      if (text) text.textContent = label;
      for (const old of column.querySelectorAll('.admin-user-avatar')) old.remove();
      if (user.avatar_url) {
        const template = root.querySelector<HTMLTemplateElement>('[data-profile-side-avatar]')!;
        const pair = template.content.cloneNode(true) as DocumentFragment;
        const image = pair.querySelector('img')!;
        image.alt = `${label} 的头像`;
        image.src = user.avatar_url;
        pair.querySelector('[role="img"]')?.setAttribute('aria-label', image.alt);
        column.prepend(pair);
      } else {
        const initial = document.createElement('span');
        initial.className = 'admin-user-avatar avatar-initial';
        initial.textContent = Array.from(label)[0]?.toUpperCase() || '?';
        column.prepend(initial);
      }
    }
  }

  function setAvatar(value: string | null) {
    currentAvatar = value;
    failed = false;
    renderAvatar();
    render();
  }

  form.addEventListener(
    'input',
    () => {
      renderAvatar();
      render();
    },
    { signal },
  );
  remove.addEventListener('click', () => setAvatar(null), { signal });
  choose.addEventListener(
    'click',
    async () => {
      if (choosing) return;
      choosing = true;
      try {
        const url = assetUrl('/yggdrasil-core/yggdrasil-asset-picker.js');
        picker ??= import(/* @vite-ignore */ url).then(
          (module: { pickAssets: typeof pickAssets }) => module.pickAssets,
        );
        const [selection] = await (await picker)(
          root,
          signal,
          (value) => {
            uploading = value;
            render();
          },
          '选择头像',
          false,
          password,
        );
        if (selection && !signal.aborted) setAvatar(selection.src);
      } catch (error) {
        picker = undefined;
        if (!signal.aborted) showNoteToast(editorFailure('素材库加载失败', error), 'danger');
      } finally {
        choosing = false;
      }
    },
    { signal },
  );
  file.addEventListener(
    'change',
    async () => {
      const upload = file.files?.[0];
      file.value = '';
      if (!upload || uploading) return;
      if (!['image/jpeg', 'image/png', 'image/gif', 'image/webp'].includes(upload.type)) {
        showNoteToast('不支持的文件类型（仅 JPEG / PNG / GIF / WebP）', 'danger');
        return;
      }
      if (upload.size > 5 * 1024 * 1024) {
        showNoteToast('大小超过 5MB 限制', 'danger');
        return;
      }
      uploading = true;
      render();
      try {
        const url = await uploadNoteEditorImage('/api/upload', upload, signal);
        if (!signal.aborted) setAvatar(url);
      } catch (error) {
        if (!signal.aborted) showNoteToast(editorFailure('上传失败', error), 'danger');
      } finally {
        uploading = false;
        render();
      }
    },
    { signal },
  );
  form.addEventListener(
    'submit',
    async (event) => {
      event.preventDefault();
      if (submit.disabled || busy) return;
      busy = true;
      render();
      try {
        const response = await notesRpc<{ success: boolean; message: string; user?: Profile }>(
          'update_profile',
          {
            email: email.value.trim(),
            display_name: display.value.trim() || null,
            avatar_url: currentAvatar,
          },
          signal,
        );
        if (signal.aborted) return;
        if (response.success) {
          if (response.user) {
            before = {
              display: response.user.display_name ?? '',
              email: response.user.email,
              avatar: response.user.avatar_url,
            };
            updateSidebar(response.user);
          }
          showNoteToast('资料已保存');
        } else showNoteToast(response.message, 'danger');
      } catch (error) {
        if (!signal.aborted) showNoteToast(editorFailure('保存失败', error), 'danger');
      } finally {
        busy = false;
        render();
      }
    },
    { signal },
  );
}

function bindPassword(form: HTMLFormElement) {
  const current = form.querySelector<HTMLInputElement>('#profile-pw0')!;
  const next = form.querySelector<HTMLInputElement>('#profile-pw1')!;
  const confirm = form.querySelector<HTMLInputElement>('#profile-pw2')!;
  const meter = form.querySelector<HTMLElement>('.admin-profile-meter')!;
  const hint = form.querySelector<HTMLElement>('#profile-pw1-hint')!;
  const mismatch = form.querySelector<HTMLElement>('[data-profile-mismatch]')!;
  const revoke = form.querySelector<HTMLInputElement>('[data-revoke-mcp]')!;
  const submit = form.querySelector<HTMLButtonElement>('[type="submit"]')!;
  let busy = false;

  function render() {
    const size = Array.from(next.value).length;
    const level = !size
      ? 0
      : size < 8
        ? 1
        : size < 12
          ? 2
          : /^[A-Za-z0-9]+$/.test(next.value)
            ? 3
            : 4;
    meter.dataset.level = String(level);
    for (const [index, bar] of [...meter.children].entries()) {
      if (index < level) bar.setAttribute('data-on', 'true');
      else bar.removeAttribute('data-on');
    }
    hint.textContent =
      size === 0
        ? '至少 8 位。'
        : size < 8
          ? `还差 ${8 - size} 位。`
          : level === 4
            ? '强度不错。'
            : '可以再长一些，或加入符号。';
    const differs = !!confirm.value && next.value !== confirm.value;
    if (differs) confirm.setAttribute('aria-invalid', 'true');
    else confirm.removeAttribute('aria-invalid');
    mismatch.hidden = !differs;
    submit.disabled = busy || !current.value || size < 8 || next.value !== confirm.value;
    submit.textContent = busy ? '修改中…' : '修改密码';
  }

  form.addEventListener('input', render, { signal });
  form.addEventListener(
    'submit',
    async (event) => {
      event.preventDefault();
      if (submit.disabled || busy) return;
      busy = true;
      render();
      try {
        const result = await notesRpc<{ success: boolean; message: string }>(
          'change_password',
          {
            current_password: current.value,
            new_password: next.value,
            revoke_mcp_tokens: revoke.checked,
          },
          signal,
        );
        if (signal.aborted) return;
        if (result.success) {
          form.reset();
          showNoteToast(result.message);
        } else showNoteToast(result.message, 'danger');
      } catch (error) {
        if (!signal.aborted) showNoteToast(editorFailure('修改失败', error), 'danger');
      } finally {
        busy = false;
        render();
      }
    },
    { signal },
  );
}

window.addEventListener(
  'pagehide',
  (event) => {
    if (!event.persisted) lifetime.abort();
  },
  { signal },
);

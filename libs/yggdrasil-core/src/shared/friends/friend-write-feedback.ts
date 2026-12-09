interface Pending {
  id: string;
  success: string;
  failure: string;
  expires: number;
}

const pendingKey = 'yggPendingFriendWrite';
const successIcon =
  '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="10"/><path d="m9 12 2 2 4-4"/></svg>';
const errorIcon =
  '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="10"/><path d="M12 8v4m0 4h.01"/></svg>';
const closeIcon =
  '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m18 6-12 12M6 6l12 12"/></svg>';

function pending(): Pending | null {
  try {
    return JSON.parse(sessionStorage.getItem(pendingKey) || 'null');
  } catch {
    return null;
  }
}

export function rememberFriendWrite(success: string, failure: string): string | undefined {
  try {
    const id = crypto.randomUUID();
    sessionStorage.setItem(
      pendingKey,
      JSON.stringify({
        id,
        success,
        failure,
        expires: Date.now() + 75_000,
      }),
    );
    return id;
  } catch {
    // 禁止划分存储的浏览器仍可完成本页提交。
    return undefined;
  }
}

export function clearFriendWrite(id?: string): boolean {
  if (!id) return true;
  try {
    if (pending()?.id !== id) return false;
    sessionStorage.removeItem(pendingKey);
    return true;
  } catch {
    return false;
  }
}

function show(message: string, failed: boolean) {
  const region = document.querySelector('.toast-region');
  if (!region) return;
  const node = document.createElement('div');
  node.className = 'toast';
  node.setAttribute('role', failed ? 'alert' : 'status');
  node.dataset.tone = failed ? 'danger' : 'success';
  node.innerHTML =
    '<span class="toast-icon"></span><span class="toast-message"></span><button class="btn btn-xs btn-ghost btn-icon" type="button" aria-label="关闭提示"></button>';
  node.querySelector('.toast-icon')!.innerHTML = failed ? errorIcon : successIcon;
  node.querySelector('.toast-message')!.textContent = message;
  const close = node.querySelector('button')!;
  close.innerHTML = closeIcon;
  const hide = () => {
    node.dataset.closing = 'true';
    window.setTimeout(() => node.remove(), 200);
  };
  close.addEventListener('click', hide);
  window.setTimeout(hide, failed ? 6000 : 3600);
  region.append(node);
}

export function recoverFriendWrite() {
  const task = pending();
  if (!task) return;
  async function check() {
    if (pending()?.id !== task?.id || !task) return;
    if (Date.now() > task.expires) {
      clearFriendWrite(task.id);
      return;
    }
    try {
      const response = await fetch(`/api/friend-write-status/${encodeURIComponent(task.id)}`);
      if (response.status === 401) clearFriendWrite(task.id);
      else if (response.status === 200) {
        const reply = (await response.json()) as { ok: boolean; reason: string };
        if (clearFriendWrite(task.id)) {
          show(
            reply.ok
              ? task.success
              : reply.reason
                ? `${task.failure}：${reply.reason}`
                : task.failure,
            !reply.ok,
          );
        }
      } else window.setTimeout(check, 500);
    } catch {
      window.setTimeout(check, 500);
    }
  }
  void check();
}

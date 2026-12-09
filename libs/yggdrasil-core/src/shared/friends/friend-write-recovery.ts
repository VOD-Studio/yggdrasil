import { assetUrl } from '@yggdrasil/shared';

export function resumeFriendWrite() {
  try {
    if (!sessionStorage.getItem('yggPendingFriendWrite')) return;
    const url = assetUrl('/yggdrasil-core/yggdrasil-friend-write-feedback.js');
    void import(/* @vite-ignore */ url)
      .then((module: typeof import('./friend-write-feedback')) => module.recoverFriendWrite())
      .catch(() => {});
  } catch {
    // 禁用存储的窗口没有跨页反馈。
  }
}

export {};

const page = document.querySelector<HTMLElement>('.friends')!;

function updateAvatar(event: Event) {
  const image = event.target;
  if (image instanceof HTMLImageElement && image.classList.contains('friend-avatar-image')) {
    image.classList.toggle('is-loaded', event.type === 'load');
  }
}

function checkCachedAvatars() {
  for (const image of page.querySelectorAll<HTMLImageElement>('.friend-avatar-image')) {
    if (image.complete && image.naturalWidth > 0) image.classList.add('is-loaded');
  }
}

page.addEventListener('load', updateAvatar, true);
page.addEventListener('error', updateAvatar, true);
checkCachedAvatars();

for (const button of page.querySelectorAll<HTMLButtonElement>('.friends-swap-copy')) {
  const row = button.parentElement!;
  const label = row.querySelector('dt')!.textContent;
  const value = row.querySelector('dd')!;
  const status = row.querySelector('[role="status"]')!;
  let reset: ReturnType<typeof setTimeout> | undefined;
  button.addEventListener('click', async () => {
    try {
      await navigator.clipboard.writeText(value.textContent ?? '');
      delete value.dataset.selectable;
      button.dataset.state = 'copied';
      button.textContent = '已复制';
      status.textContent = `已复制${label}`;
      clearTimeout(reset);
      reset = setTimeout(() => {
        button.dataset.state = 'idle';
        button.textContent = '复制';
        status.textContent = '';
      }, 1600);
    } catch {
      clearTimeout(reset);
      value.dataset.selectable = 'true';
      button.dataset.state = 'failed';
      button.textContent = '手动复制';
      status.textContent = `复制失败，请手动选择${label}复制`;
    }
  });
}

const retry = page.querySelector<HTMLButtonElement>('[data-friends-retry]');
if (retry) {
  const error = retry.closest('.friends-error')!;
  const status = error.querySelector<HTMLElement>('[role="status"]')!;
  const message = status.firstElementChild!;
  const loading = status.querySelector<HTMLElement>('.sr-only')!;
  const spinner = retry.querySelector<HTMLTemplateElement>('template')!;
  retry.addEventListener('click', async () => {
    retry.disabled = true;
    retry.setAttribute('aria-busy', 'true');
    retry.append(spinner.content.cloneNode(true));
    message.textContent = '网络或服务出了点问题，稍后再试一次。';
    loading.hidden = false;
    try {
      const response = await fetch(retry.dataset.friendsRetry!);
      if (!response.ok) throw new Error('友链加载失败');
      const fragment = document.createElement('template');
      fragment.innerHTML = await response.text();
      const header = fragment.content.querySelector('.friends-header');
      if (!header) throw new Error('友链列表响应无效');
      page.querySelector('.friends-header')!.replaceWith(header);
      error.replaceWith(fragment.content);
      checkCachedAvatars();
    } catch {
      message.textContent = '这次仍未加载成功，稍后再试一次吧。';
      loading.hidden = true;
      retry.querySelector('.btn-spinner')?.remove();
      retry.removeAttribute('aria-busy');
      retry.disabled = false;
    }
  });
}

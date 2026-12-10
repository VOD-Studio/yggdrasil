import { onPageActivate } from '../../shared/navigation/prerender';
import { rememberHomeOrigin, takeHomeReturn } from './home-history';

const home = document.querySelector<HTMLElement>('.home[data-home-page]')!;
const form = home.querySelector<HTMLFormElement>('.home-search');
const field = form?.querySelector<HTMLInputElement>('[name="q"]');
if (form && field) {
  form.addEventListener('submit', (event) => {
    if (event.defaultPrevented) return;
    event.preventDefault();
    const q = field.value.trim();
    location.assign(q ? `/search?q=${encodeURIComponent(q)}` : '/search');
  });
}

home.addEventListener('click', (event) => {
  if (
    event.defaultPrevented ||
    event.button ||
    event.metaKey ||
    event.ctrlKey ||
    event.shiftKey ||
    event.altKey
  )
    return;
  const target = event.target;
  if (!(target instanceof Element)) return;
  const link = target.closest<HTMLAnchorElement>('a[data-vt-post-link]');
  if (!link || link.origin !== location.origin || link.target) return;
  try {
    rememberHomeOrigin(link.pathname);
  } catch {
    // 浏览器可能禁止会话存储，返回仍使用普通链接。
  }
});

const scrollKey = 'yggHomeScroll';
history.scrollRestoration = 'manual';
function restoreScroll() {
  const scroll = history.state?.[scrollKey];
  if (typeof scroll === 'number') scrollTo({ top: scroll, behavior: 'instant' });
}

const navigation = performance.getEntriesByType('navigation')[0] as PerformanceNavigationTiming;
if (navigation?.type === 'back_forward' || navigation?.type === 'reload') restoreScroll();
else {
  onPageActivate(() => {
    try {
      const scroll = takeHomeReturn();
      if (scroll !== undefined) scrollTo({ top: scroll, behavior: 'instant' });
    } catch {
      // 私密浏览环境可能禁用会话存储。
    }
  });
}

let request: AbortController | undefined;
window.addEventListener('pagehide', () => {
  history.replaceState({ ...history.state, [scrollKey]: scrollY }, '');
  request?.abort();
});
window.addEventListener('pageshow', (event) => {
  if (event.persisted) restoreScroll();
});

const retry = home.querySelector<HTMLButtonElement>('[data-retry]');
if (retry) {
  const error = retry.closest('.load-error')!;
  const status = error.querySelector('[role="status"]')!;
  const message = status.firstElementChild!;
  const busy = status.querySelector<HTMLElement>('.sr-only')!;
  const spinner = retry.querySelector<HTMLTemplateElement>('template')!;
  retry.addEventListener('click', async () => {
    const operation = new AbortController();
    request = operation;
    retry.disabled = true;
    retry.setAttribute('aria-busy', 'true');
    retry.append(spinner.content.cloneNode(true));
    message.textContent = '网络或服务出了点问题，稍后再试一次。';
    busy.hidden = false;
    try {
      const url = new URL(home.dataset.homeRetryUrl!, location.origin);
      url.searchParams.set('page', home.dataset.homePage!);
      if (home.dataset.homeOutline) url.searchParams.set('outline', home.dataset.homeOutline);
      const response = await fetch(url, { signal: operation.signal });
      if (!response.ok) throw new Error('文章列表加载失败');
      const result = document.createElement('template');
      result.innerHTML = await response.text();
      if (!result.content.querySelector('#home-posts')) throw new Error('文章列表响应无效');
      const updated = result.content.querySelector<HTMLTemplateElement>(
        '[data-home-updated-status]',
      );
      if (updated) {
        const status = home.querySelector('.home-status')!;
        status.insertBefore(updated.content, status.querySelector('[data-home-tag-separator]'));
        updated.remove();
      }
      home.querySelector('#home-posts')!.replaceWith(result.content);
    } catch {
      if (!operation.signal.aborted) message.textContent = '这次仍未加载成功，稍后再试一次吧。';
    } finally {
      request = undefined;
      retry.disabled = false;
      retry.removeAttribute('aria-busy');
      retry.querySelector('.btn-spinner')?.remove();
      busy.hidden = true;
    }
  });
}

// 首页进入文章后，从面包屑回首页仍使用原来的阅读位置。
const homeOrigin = 'ygg-home-origin';
const homeReturn = 'ygg-home-return';

export function rememberHomeOrigin(path: string) {
  if (location.pathname === '/') {
    sessionStorage.setItem(homeOrigin, JSON.stringify({ path, scroll: scrollY }));
  }
}

export function queueHomeReturn(path: string) {
  if (!document.referrer) return;
  const referrer = new URL(document.referrer);
  if (referrer.origin !== location.origin || referrer.pathname !== '/') return;
  const origin = sessionStorage.getItem(homeOrigin);
  if (!origin) return;
  const entry = JSON.parse(origin) as { path: string; scroll: number };
  if (entry.path === path) sessionStorage.setItem(homeReturn, String(entry.scroll));
}

export function takeHomeReturn(): number | undefined {
  const position = sessionStorage.getItem(homeReturn);
  if (position === null) return undefined;
  sessionStorage.removeItem(homeReturn);
  const scroll = Number(position);
  return Number.isFinite(scroll) ? scroll : undefined;
}

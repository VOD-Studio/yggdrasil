/** 原地切换筛选条件，不为每次输入新增后退记录。 */
export function replaceQueryParam(key: string, value: string, state: unknown = history.state) {
  const url = new URL(location.href);
  if (value) url.searchParams.set(key, value);
  else url.searchParams.delete(key);
  history.replaceState(state, '', url);
  document.querySelector<HTMLElement>('[data-vt-route]')!.dataset.vtRoute =
    url.pathname + url.search;
}

export {};

const page = document.querySelector<HTMLElement>('.archive[data-archive-fragment]')!;
const toggle = page.querySelector<HTMLButtonElement>('.archive-tags-toggle');
const fragmentUrl = page.dataset.archiveFragment!;
const tagState = 'yggArchiveTagsOpen';
const scrollState = 'yggArchiveScroll';
const navigation = performance.getEntriesByType('navigation')[0] as PerformanceNavigationTiming;
let nextPage = 2;
let request: AbortController | undefined;
let originalSummary: string | null = null;

if (toggle) {
  const extras = page.querySelectorAll<HTMLElement>('[data-extra-tag]');
  const closed = toggle.textContent;
  const openedFromSite = document.referrer.startsWith(`${location.origin}/`);
  function setExpanded(expanded: boolean) {
    toggle!.setAttribute('aria-expanded', String(expanded));
    toggle!.textContent = expanded ? '收起' : closed;
    for (const extra of extras) extra.hidden = !expanded;
  }

  const restore = () => setExpanded(openedFromSite && history.state?.[tagState] === true);
  if (navigation?.type === 'back_forward') restore();
  else if (history.state?.[tagState])
    history.replaceState({ ...history.state, [tagState]: false }, '');
  window.addEventListener('pageshow', (event) => {
    if (event.persisted) restore();
  });
  toggle.addEventListener('click', () => {
    const expanded = toggle.getAttribute('aria-expanded') !== 'true';
    setExpanded(expanded);
    if (openedFromSite) history.replaceState({ ...history.state, [tagState]: expanded }, '');
  });
}

// 标签展开与分页复位都会改变页面高度，按离开时的像素位置恢复滚动。
history.scrollRestoration = 'manual';
function restoreScroll() {
  const saved = history.state?.[scrollState];
  if (typeof saved === 'number') window.scrollTo({ top: saved, behavior: 'instant' });
}
if (navigation?.type === 'back_forward' || navigation?.type === 'reload') restoreScroll();

window.addEventListener('pagehide', () => {
  history.replaceState({ ...history.state, [scrollState]: scrollY }, '');
  request?.abort();
});
window.addEventListener('pageshow', (event) => {
  if (!event.persisted) return;
  const failed = page.querySelector<HTMLElement>('.archive-more-error');
  if (failed) failed.hidden = true;
  if (nextPage !== 2) resetOlder();
  restoreScroll();
});

function resetOlder() {
  for (const element of page.querySelectorAll('[data-archive-older]')) element.remove();
  for (const rows of page.querySelectorAll('.archive-rows')) {
    rows.parentElement!.querySelector('.archive-year-count')!.textContent =
      `${rows.childElementCount} 篇`;
  }
  const listing = page.querySelector<HTMLElement>('.archive-years')!;
  listing.dataset.count = String(listing.querySelectorAll('[data-vt-post-link]').length);
  if (originalSummary !== null) {
    page.querySelector('.archive-summary')!.textContent = originalSummary;
    page.querySelector<HTMLElement>('.archive-more')!.hidden = false;
    originalSummary = null;
  }
  nextPage = 2;
}

async function fetchListing(signal: AbortSignal, pageNumber?: number): Promise<DocumentFragment> {
  const url = new URL(fragmentUrl, location.origin);
  if (pageNumber !== undefined) url.searchParams.set('page', String(pageNumber));
  const response = await fetch(url, { signal });
  if (!response.ok) throw new Error('文章列表加载失败');
  const template = document.createElement('template');
  template.innerHTML = await response.text();
  if (!template.content.querySelector('[data-vt-list]')) throw new Error('文章列表响应无效');
  return template.content;
}

async function retry(signal: AbortSignal) {
  const fragment = await fetchListing(signal);
  const summary = fragment.querySelector('.archive-summary')!;
  const listing = page.querySelector('.archive-years')!;
  (page.querySelector('.archive-tags') ?? listing).before(summary);
  listing.replaceWith(fragment);
}

async function loadMore(button: HTMLButtonElement, signal: AbortSignal) {
  const fragment = await fetchListing(signal, nextPage);
  const incoming = fragment.querySelector<HTMLElement>('.archive-years');
  const listing = page.querySelector<HTMLElement>('.archive-years')!;
  const groups = new Map(
    Array.from(listing.querySelectorAll<HTMLElement>('[data-year]'), (group) => [
      group.dataset.year,
      group,
    ]),
  );
  const knownPosts = new Set(
    Array.from(
      listing.querySelectorAll<HTMLElement>('[data-vt-post-link]'),
      (item) => item.dataset.vtPostLink,
    ),
  );
  let count = Number(listing.dataset.count);
  for (const group of incoming?.querySelectorAll<HTMLElement>('[data-year]') ?? []) {
    const year = group.dataset.year;
    const rows = group.querySelector<HTMLOListElement>('.archive-rows')!;
    for (const li of Array.from(rows.children)) {
      const id = (li.firstElementChild as HTMLElement).dataset.vtPostLink;
      if (knownPosts.has(id)) li.remove();
    }
    if (!rows.childElementCount) continue;
    count += rows.childElementCount;
    const existing = groups.get(year);
    if (existing) {
      const list = existing.querySelector<HTMLOListElement>('.archive-rows')!;
      for (const item of Array.from(rows.children)) {
        item.setAttribute('data-archive-older', '');
        list.append(item);
      }
      existing.querySelector('.archive-year-count')!.textContent = `${list.childElementCount} 篇`;
    } else {
      group.dataset.archiveOlder = '';
      group.style.setProperty('--enter-index', String(Math.min(listing.childElementCount, 5)));
      listing.append(group);
    }
  }
  listing.dataset.count = String(count);
  nextPage++;
  const summary = page.querySelector<HTMLElement>('.archive-summary')!;
  const total = Number(summary.dataset.total);
  if (incoming?.dataset.fullPage === 'true' && count < total) return;

  button.closest<HTMLElement>('.archive-more')!.hidden = true;
  originalSummary = summary.textContent;
  const firstYear = (listing.firstElementChild as HTMLElement).dataset.year;
  const lastYear = (listing.lastElementChild as HTMLElement).dataset.year;
  const years = firstYear === lastYear ? firstYear : `${lastYear} — ${firstYear}`;
  summary.textContent = `${total} 篇文章，写于 ${years}。`;
}

page.addEventListener('click', async (event) => {
  if (!(event.target instanceof Element)) return;
  const button = event.target.closest<HTMLButtonElement>(
    '[data-archive-retry], [data-archive-more]',
  );
  if (!button || button.disabled) return;
  const operation = new AbortController();
  request = operation;

  const status = button.closest('.load-error')?.querySelector('[role="status"]');
  const message = status?.firstElementChild;
  const busy = status?.querySelector<HTMLElement>('.sr-only');
  const failure = button
    .closest('.archive-more')
    ?.querySelector<HTMLElement>('.archive-more-error');
  if (message) message.textContent = '网络或服务出了点问题，稍后再试一次。';
  if (busy) busy.hidden = false;
  if (failure) failure.hidden = true;
  button.disabled = true;
  button.setAttribute('aria-busy', 'true');
  const spinner = button.querySelector<HTMLTemplateElement>('template')!;
  button.append(spinner.content.cloneNode(true));
  try {
    if (status) await retry(operation.signal);
    else await loadMore(button, operation.signal);
  } catch {
    if (!operation.signal.aborted) {
      if (message) message.textContent = '这次仍未加载成功，稍后再试一次吧。';
      if (failure) failure.hidden = false;
    }
  } finally {
    if (request === operation) request = undefined;
    if (busy) busy.hidden = true;
    button.querySelector('.btn-spinner')?.remove();
    button.removeAttribute('aria-busy');
    button.disabled = false;
  }
});

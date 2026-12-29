import { replaceQueryParam } from '../../shared/navigation/query';
import { fetchHtmlFragment } from '../../shared/net/fragment';
import { bindSegmented } from '../../shared/ui/segmented';

type Order = 'relevance' | 'latest';

interface SearchHistory {
  field: string;
  order: Order;
  scroll: number;
}

const page = document.querySelector<HTMLElement>('[data-search-fragment]')!;
const form = page.querySelector<HTMLFormElement>('.search-composer')!;
const field = form.querySelector<HTMLInputElement>('#article-search')!;
const clear = form.querySelector<HTMLButtonElement>('.search-clear')!;
const send = form.querySelector<HTMLButtonElement>('.composer-send')!;
const content = page.querySelector<HTMLElement>('.search-content')!;
const status = page.querySelector<HTMLElement>('[data-search-status]')!;
const skeleton = page.querySelector<HTMLTemplateElement>('[data-search-loading]')!;
const failed = page.querySelector<HTMLTemplateElement>('[data-search-error]')!;
const fragmentUrl = page.dataset.searchFragment!;

let submitted = page.dataset.submitted ?? '';
let order: Order = 'relevance';
let composing = false;
let debounce = 0;
let loading = 0;
let request: AbortController | undefined;
let suggestions = submitted ? undefined : content.innerHTML;

function refreshInput() {
  clear.hidden = !field.value;
  send.disabled = !field.value.trim();
}

function markBusy(busy: boolean) {
  content.setAttribute('aria-busy', String(busy));
  if (busy) delete content.dataset.vtList;
  else content.dataset.vtList = 'true';
}

let sortLife: AbortController | undefined;

function arrangeResults(list: HTMLOListElement) {
  if (list.dataset.order === order) return;
  const rank = order === 'latest' ? 'latestRank' : 'relevanceRank';
  const rows = [...list.querySelectorAll<HTMLElement>('li')];
  rows.sort((left, right) => Number(left.dataset[rank]) - Number(right.dataset[rank]));
  for (const [index, row] of rows.entries()) {
    row.querySelector('.search-result')!.id = `search-result-${index}`;
    list.append(row);
  }
  list.dataset.order = order;
}

function bindResults() {
  const list = content.querySelector<HTMLOListElement>('.search-results');
  if (!list) return;
  arrangeResults(list);
  sortLife = new AbortController();
  bindSegmented(
    content.querySelector<HTMLElement>('.search-sort .segmented')!,
    sortLife.signal,
    (value) => {
      order = value as Order;
      arrangeResults(list);
    },
    order,
    {
      selector: '[data-order-choice]',
      readValue: (el) => el.dataset.orderChoice!,
      hideWhenHidden: true,
    },
  );
}

function cancelPending() {
  clearTimeout(debounce);
  clearTimeout(loading);
  if (request) {
    request.abort();
    request = undefined;
    submitted = '';
    markBusy(false);
  }
}

async function load(query: string) {
  cancelPending();
  sortLife?.abort();
  replaceQueryParam('q', query);
  submitted = query;
  if (!query && suggestions !== undefined) {
    content.innerHTML = suggestions;
    markBusy(false);
    status.textContent = '';
    return;
  }
  const operation = new AbortController();
  request = operation;
  content.replaceChildren();
  markBusy(!!query);
  status.textContent = query ? `正在查找「${query}」…` : '';
  if (query) {
    loading = window.setTimeout(() => {
      content.replaceChildren(skeleton.content.cloneNode(true));
    }, 200);
  }
  try {
    const url = new URL(fragmentUrl, location.origin);
    if (query) url.searchParams.set('q', query);
    const result = await fetchHtmlFragment<HTMLTemplateElement>(url, '[data-search-response]', {
      signal: operation.signal,
      allowRedirect: true,
      errorMessage: '搜索请求失败',
    });
    if (request !== operation) return;
    if (!query) suggestions = result.innerHTML;
    status.textContent = result.dataset.status ?? '';
    content.replaceChildren(result.content);
    bindResults();
  } catch {
    if (request !== operation) return;
    if (query) {
      status.textContent = '搜索暂时未能完成，请重试';
      content.replaceChildren(failed.content.cloneNode(true));
    }
  } finally {
    if (request === operation) {
      request = undefined;
      clearTimeout(loading);
      markBusy(false);
    }
  }
}

function reset() {
  field.value = '';
  refreshInput();
  void load('');
  field.focus();
}

function scheduleSearch() {
  const pending = !!request;
  cancelPending();
  refreshInput();
  const query = field.value.trim();
  if (!query) {
    void load('');
  } else {
    if (pending) status.textContent = '';
    if (!composing) {
      debounce = window.setTimeout(() => {
        if (query !== submitted || content.querySelector('.load-error')) void load(query);
      }, 350);
    }
  }
}

form.addEventListener('submit', (event) => {
  event.preventDefault();
  const query = field.value.trim();
  if (!composing && query && !(query === submitted && request)) void load(query);
});
field.addEventListener('input', scheduleSearch);
field.addEventListener('compositionstart', () => {
  composing = true;
  scheduleSearch();
});
field.addEventListener('compositionend', () => {
  composing = false;
  scheduleSearch();
});
field.addEventListener('keydown', (event) => {
  if (composing || event.isComposing || event.key === 'Process' || event.keyCode === 229) return;
  if (event.key === 'Escape') {
    event.preventDefault();
    reset();
  } else if (event.key === 'ArrowDown') {
    const first = content.querySelector<HTMLElement>('.search-result');
    if (first) {
      event.preventDefault();
      first.focus();
    }
  }
});
clear.addEventListener('click', reset);

content.addEventListener('click', (event) => {
  if (!(event.target instanceof Element)) return;
  const button = event.target.closest<HTMLButtonElement>('button');
  if (!button) return;
  if (button.dataset.searchTag) {
    field.value = button.dataset.searchTag;
    refreshInput();
    void load(field.value);
  } else if (button.hasAttribute('data-retry')) {
    void load(field.value.trim());
  }
});

content.addEventListener('keydown', (event) => {
  if (!(event.target instanceof HTMLElement)) return;
  if (event.target.matches('.search-result')) {
    const index = Number(event.target.id.slice('search-result-'.length));
    if (event.key === 'ArrowUp' || event.key === 'ArrowDown') {
      event.preventDefault();
      if (event.key === 'ArrowUp' && index === 0) field.focus();
      else {
        const next = event.key === 'ArrowUp' ? index - 1 : index + 1;
        document.getElementById(`search-result-${next}`)?.focus();
      }
    }
  }
});

const navigation = performance.getEntriesByType('navigation')[0] as PerformanceNavigationTiming;
// 关键词由地址传给服务端，返回时只恢复页面交互状态，不序列化已绑定的控件。
const saved: SearchHistory | undefined =
  navigation?.type === 'back_forward' ? history.state?.yggSearch : undefined;
if (saved) {
  field.value = saved.field;
  order = saved.order;
}
refreshInput();
bindResults();
if (saved) scrollTo({ top: saved.scroll, behavior: 'instant' });

window.addEventListener('pagehide', (event) => {
  const state: SearchHistory = { field: field.value, order, scroll: scrollY };
  history.replaceState({ ...history.state, yggSearch: state }, '');
  if (!event.persisted) cancelPending();
});

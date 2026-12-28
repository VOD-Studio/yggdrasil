import { bindSegmented } from '../../shared/ui/segmented';

type Order = 'relevance' | 'latest';

interface SearchHistory {
  field: string;
  submitted: string;
  order: Order;
  status: string;
  results: string;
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

function arrangeResults() {
  const list = content.querySelector<HTMLOListElement>('.search-results');
  if (!list) return;
  if (list.dataset.order !== order) {
    const rank = order === 'latest' ? 'latestRank' : 'relevanceRank';
    const rows = [...list.querySelectorAll<HTMLElement>('li')];
    rows.sort((left, right) => Number(left.dataset[rank]) - Number(right.dataset[rank]));
    for (const [index, row] of rows.entries()) {
      row.querySelector('.search-result')!.id = `search-result-${index}`;
      list.append(row);
    }
    list.dataset.order = order;
  }
  const track = content.querySelector<HTMLElement>('.search-sort .segmented');
  if (!track) return;
  if (!track.dataset.bound) {
    sortLife?.abort();
    sortLife = new AbortController();
    track.dataset.bound = 'true';
    bindSegmented(
      track,
      sortLife.signal,
      (value) => {
        order = value as Order;
        arrangeResults();
      },
      order,
      {
        selector: '[data-order-choice]',
        readValue: (el) => el.dataset.orderChoice!,
        hideWhenHidden: true,
      },
    );
  }
}

function cancelPending() {
  clearTimeout(debounce);
  clearTimeout(loading);
  request?.abort();
  request = undefined;
}

async function load(query: string) {
  cancelPending();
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
    const response = await fetch(url, { signal: operation.signal });
    if (!response.ok) throw new Error('搜索请求失败');
    const wrapper = document.createElement('template');
    wrapper.innerHTML = await response.text();
    if (request !== operation) return;
    const result = wrapper.content.querySelector<HTMLTemplateElement>('[data-search-response]');
    if (!result) throw new Error('搜索结果响应无效');
    if (!query) suggestions = result.innerHTML;
    status.textContent = result.dataset.status ?? '';
    content.replaceChildren(result.content);
    arrangeResults();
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
  if (pending) void load('');
  const query = field.value.trim();
  if (!query) {
    void load('');
  } else if (!composing) {
    debounce = window.setTimeout(() => {
      if (query !== submitted || content.querySelector('.load-error')) void load(query);
    }, 350);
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
const saved = history.state?.yggSearch as SearchHistory | undefined;
if (saved && navigation?.type === 'back_forward' && (!submitted || submitted === saved.submitted)) {
  field.value = saved.field;
  submitted = saved.submitted;
  order = saved.order;
  status.textContent = saved.status;
  content.innerHTML = saved.results;
  scrollTo({ top: saved.scroll, behavior: 'instant' });
}
refreshInput();
arrangeResults();
window.addEventListener('pagehide', () => {
  const busy = content.getAttribute('aria-busy') === 'true';
  const state: SearchHistory = {
    field: field.value,
    submitted: busy ? '' : submitted,
    order,
    status: busy ? '' : status.textContent,
    results: busy ? (suggestions ?? '') : content.innerHTML,
    scroll: scrollY,
  };
  history.replaceState({ ...history.state, yggSearch: state }, '');
  cancelPending();
  if (busy) {
    content.innerHTML = state.results;
    status.textContent = '';
    submitted = '';
    markBusy(false);
  }
});

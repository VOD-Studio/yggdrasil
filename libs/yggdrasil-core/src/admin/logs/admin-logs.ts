import { notesRpc } from '../../shared/editor/notes-editor-state';
import { editorFailure } from '../../shared/editor/notes-editor-transport';
import { fetchHtmlFragment } from '../../shared/net/fragment';
import { showToast as showNoteToast } from '../../shared/ui/toast';
import { bindNumber, bindSelect } from '../shared/admin-controls';

interface LogEntry {
  ts: string;
  level: string;
  target: string;
  message: string;
}
interface Policy {
  retention_days: number;
  max_rows: number;
}

const root = document.querySelector<HTMLElement>('.logs-page')!;
const field = (selector: string) => root.querySelector<HTMLElement>(selector)!;
const action = (name: string) =>
  root.querySelector<HTMLButtonElement>(`[data-logs-action="${name}"]`)!;
const scroll = field('.logs-scroll');
const more = field('.logs-older');
const cleanup = field('.logs-cleanup');
const banner = field('.logs-banner');
const query = root.querySelector<HTMLInputElement>('[data-logs-search]')!;
const badge = field('.logs-live');
const bottomButton = action('bottom');
const skeleton = root.querySelector<HTMLTemplateElement>('[data-logs-skeleton]')!;
const rowTemplate = root.querySelector<HTMLTemplateElement>('[data-logs-row]')!;
const levels = Array.from(root.querySelectorAll<HTMLButtonElement>('.logs-level-toggle'));
const life = new AbortController();
const { signal } = life;
let rows = field('[data-logs-rows]');
let target = '';
let term = '';
let following = true;
let stuck = true;
let pending: AbortController | undefined;
let connection: EventSource | undefined;
let listeners: AbortController | undefined;
let cleanupRequest: AbortController | undefined;
let olderRequest: AbortController | undefined;
let savedPolicy: Policy | undefined;
let savingPolicy = false;
let exporting = false;
type PendingEntry = { kind: 'log'; record: LogEntry } | { kind: 'gap'; text: string };
const MAX_ROWS_PER_FRAME = 10;
const MAX_FRAME_BUDGET_MS = 1.2;
const CHUNK_SIZE = 50;
const MAX_LOG_ROWS = 2000;
const TRIM_TARGET_ROWS = 1500;
const appendQueue: PendingEntry[] = [];
let appendHead = 0;
let appendFrame = 0;
let scrollFrame = 0;
let rowCount = 0;
let cachedTzOffset = Number.NaN;
let cachedTzSuffix = '+00:00';

const targetSelect = bindSelect(field('[data-native-select]'), (next) => {
  if (next !== target) {
    target = next;
    void load();
  }
});

const selectedLevels = () =>
  levels
    .filter((button) => button.getAttribute('aria-pressed') === 'true')
    .map((button) => button.dataset.level!);

function filters() {
  let params = `levels=${selectedLevels().join(',')}`;
  if (target) params += `&target=${encodeURIComponent(target)}`;
  if (term) params += `&q=${encodeURIComponent(term)}`;
  return params;
}

const pad = (value: number, digits = 2) => String(value).padStart(digits, '0');

function tzSuffix(zoneMinutes: number): string {
  if (zoneMinutes !== cachedTzOffset) {
    cachedTzOffset = zoneMinutes;
    const abs = Math.abs(zoneMinutes);
    cachedTzSuffix = `${zoneMinutes < 0 ? '-' : '+'}${pad(Math.floor(abs / 60))}:${pad(abs % 60)}`;
  }
  return cachedTzSuffix;
}

function isoFraction(iso: string): string {
  const dot = iso.indexOf('.');
  if (dot < 0) return '';
  let end = dot + 1;
  while (end < iso.length) {
    const code = iso.charCodeAt(end);
    if (code < 48 || code > 57) break;
    end++;
  }
  return end > dot + 1 ? iso.slice(dot, end) : '';
}

function localize(time: HTMLTimeElement, iso = time.dateTime) {
  const date = new Date(iso);
  if (!Number.isFinite(date.getTime())) return;
  const clock = `${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
  time.textContent = `${clock}.${pad(date.getMilliseconds(), 3)}`;
  const day = `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
  time.title = `${day}T${clock}${isoFraction(iso)}${tzSuffix(-date.getTimezoneOffset())}`;
}

function localizeRows(container: HTMLElement) {
  for (const time of container.querySelectorAll<HTMLTimeElement>('time')) localize(time);
}

function live(connected: boolean) {
  field('[data-logs-connected]').textContent = connected ? '已连接' : '未连接';
  if (connected) badge.dataset.on = 'true';
  else delete badge.dataset.on;
}

function bottom() {
  scroll.scrollTop = scroll.scrollHeight;
}

function updateMeta() {
  const dropped = Number(rows.dataset.dropped ?? 0);
  field('[data-logs-dropped]').textContent = dropped ? `启动以来丢弃 ${dropped} 条。` : '';
  more.hidden = !rows.dataset.cursor;
  field('[data-logs-all]').hidden = selectedLevels().length > 0;
}

function clearAppendQueue() {
  if (appendFrame) {
    cancelAnimationFrame(appendFrame);
    appendFrame = 0;
  }
  appendQueue.length = 0;
  appendHead = 0;
}

function buildRow(entry: PendingEntry): HTMLElement {
  if (entry.kind === 'gap') {
    const text = document.createElement('div');
    text.className = 'logs-gap';
    text.textContent = entry.text;
    return text;
  }
  const { record } = entry;
  const row = rowTemplate.content.firstElementChild!.cloneNode(true) as HTMLElement;
  row.dataset.level = record.level;
  const time = row.children[0] as HTMLTimeElement;
  time.dateTime = record.ts;
  localize(time, record.ts);
  row.children[1].textContent = record.level;
  row.children[2].textContent = record.target;
  row.children[3].textContent = record.message;
  return row;
}

/** 将零散的历史行按 CHUNK_SIZE 分块包进 .logs-chunk，配合 content-visibility: auto 跳过屏外行。 */
function chunkifyContainer(container: HTMLElement): number {
  const items = Array.from(container.children).filter(
    (child) => child.classList.contains('logs-row') || child.classList.contains('logs-gap'),
  );
  if (!items.length) return 0;
  const fragment = document.createDocumentFragment();
  for (let i = 0; i < items.length; i += CHUNK_SIZE) {
    const chunk = document.createElement('div');
    chunk.className = 'logs-chunk';
    for (let j = i; j < Math.min(i + CHUNK_SIZE, items.length); j++) {
      chunk.append(items[j]);
    }
    fragment.append(chunk);
  }
  container.replaceChildren(fragment);
  return items.length;
}

function activeTailChunk(): HTMLElement {
  const last = rows.lastElementChild as HTMLElement | null;
  if (last?.classList.contains('logs-chunk') && last.childElementCount < CHUNK_SIZE) {
    return last;
  }
  const chunk = document.createElement('div');
  chunk.className = 'logs-chunk';
  rows.append(chunk);
  return chunk;
}

function trimExcessChunks() {
  if (rowCount <= MAX_LOG_ROWS) return;
  while (rowCount > TRIM_TARGET_ROWS) {
    const first = rows.firstElementChild as HTMLElement | null;
    if (!first) break;
    if (first.classList.contains('logs-chunk')) {
      rowCount -= first.childElementCount;
      first.remove();
    } else {
      rowCount = Math.max(0, rowCount - 1);
      first.remove();
    }
  }
}

/**
 * 按帧时间预算分片消化 SSE 突发日志：每帧最多写入 MAX_ROWS_PER_FRAME 条或 1.8ms，
 * 按 50 行装入 .logs-chunk 尾块并单次滚底，防止高突发日志流阻塞主线程掉帧。
 */
function flushAppendQueue() {
  appendFrame = 0;
  const total = appendQueue.length;
  if (appendHead >= total) {
    appendQueue.length = 0;
    appendHead = 0;
    return;
  }
  rows.querySelector('.logs-empty')?.remove();
  let tail = activeTailChunk();
  let tailSpace = CHUNK_SIZE - tail.childElementCount;
  let fragment = document.createDocumentFragment();
  const start = performance.now();
  let count = 0;
  while (appendHead < total && count < MAX_ROWS_PER_FRAME) {
    if (tailSpace === 0) {
      tail.append(fragment);
      fragment = document.createDocumentFragment();
      tail = document.createElement('div');
      tail.className = 'logs-chunk';
      rows.append(tail);
      tailSpace = CHUNK_SIZE;
    }
    fragment.append(buildRow(appendQueue[appendHead++]));
    tailSpace--;
    count++;
    rowCount++;
    if (count >= 6 && performance.now() - start >= MAX_FRAME_BUDGET_MS) break;
  }
  if (fragment.childElementCount) tail.append(fragment);
  if (appendHead >= total) {
    appendQueue.length = 0;
    appendHead = 0;
  } else if (appendHead > 256) {
    appendQueue.splice(0, appendHead);
    appendHead = 0;
  }
  trimExcessChunks();
  if (following && stuck) bottom();
  if (appendHead < appendQueue.length) {
    appendFrame = requestAnimationFrame(flushAppendQueue);
  }
}

function enqueue(entry: PendingEntry) {
  appendQueue.push(entry);
  if (!appendFrame) appendFrame = requestAnimationFrame(flushAppendQueue);
}

function disconnect() {
  clearAppendQueue();
  listeners?.abort();
  connection?.close();
  listeners = undefined;
  connection = undefined;
  live(false);
}

function connect() {
  disconnect();
  try {
    const events = new AbortController();
    const stream = new EventSource(`/api/logs/stream?${filters()}`);
    listeners = events;
    connection = stream;
    banner.hidden = true;
    stream.addEventListener('open', () => live(true), { signal: events.signal });
    stream.addEventListener('error', () => live(false), { signal: events.signal });
    stream.addEventListener(
      'log',
      (event) => {
        try {
          const record = JSON.parse(event.data) as LogEntry;
          if (
            typeof record.ts !== 'string' ||
            typeof record.level !== 'string' ||
            typeof record.target !== 'string' ||
            typeof record.message !== 'string'
          )
            return;
          enqueue({ kind: 'log', record });
        } catch {
          // 丢弃服务端损坏的一条增量，下一条正常追加。
        }
      },
      { signal: events.signal },
    );
    stream.addEventListener(
      'gap',
      (event) => {
        const missed = /^missed (\d+)/.exec(event.data)?.[1];
        enqueue({
          kind: 'gap',
          text: missed ? `…部分日志已跳过（${missed} 条）…` : '…部分日志已跳过…',
        });
      },
      { signal: events.signal },
    );
  } catch {
    banner.hidden = false;
  }
}

function history(request: AbortSignal, cursor?: string) {
  const address = `/admin/fragments/logs?${filters()}${cursor ? `&before=${cursor}` : ''}`;
  return fetchHtmlFragment(address, '[data-logs-rows]', {
    signal: request,
    errorMessage: '历史日志加载失败',
  });
}

async function load() {
  pending?.abort();
  olderRequest?.abort();
  const request = new AbortController();
  pending = request;
  disconnect();
  updateMeta();
  more.hidden = true;
  rows.replaceChildren();
  const timer = window.setTimeout(() => {
    if (pending === request) rows.append(skeleton.content.cloneNode(true));
  }, 150);
  try {
    const page = await history(request.signal);
    if (request.signal.aborted) return;
    rows.replaceWith(page);
    rows = page;
    localizeRows(rows);
    rowCount = chunkifyContainer(rows);
  } catch {
    if (request.signal.aborted) return;
    const message = document.createElement('p');
    message.className = 'logs-empty';
    message.dataset.error = 'true';
    message.textContent = '历史日志加载失败，请调整筛选后重试。';
    rows.replaceChildren(message);
    delete rows.dataset.cursor;
  } finally {
    clearTimeout(timer);
    if (pending === request) pending = undefined;
  }
  if (request.signal.aborted) return;
  stuck = true;
  updateMeta();
  if (following) bottom();
  connect();
}

async function loadOlder() {
  const cursor = rows.dataset.cursor;
  if (!cursor || olderRequest) return;
  const request = new AbortController();
  olderRequest = request;
  const button = action('older');
  button.disabled = true;
  button.textContent = '加载中…';
  try {
    const page = await history(request.signal, cursor);
    if (request.signal.aborted || page.dataset.failed === 'true') return;
    localizeRows(page);
    const prior = scroll.scrollHeight;
    const offset = scroll.scrollTop;
    const ids = new Set(
      Array.from(rows.querySelectorAll<HTMLElement>('[data-id]'), (entry) => entry.dataset.id),
    );
    const fresh = Array.from(page.querySelectorAll<HTMLElement>('[data-id]')).filter(
      (entry) => !ids.has(entry.dataset.id),
    );
    if (fresh.length) {
      const fragment = document.createDocumentFragment();
      for (let i = 0; i < fresh.length; i += CHUNK_SIZE) {
        const chunk = document.createElement('div');
        chunk.className = 'logs-chunk';
        for (let j = i; j < Math.min(i + CHUNK_SIZE, fresh.length); j++) {
          chunk.append(fresh[j]);
        }
        fragment.append(chunk);
      }
      rows.prepend(fragment);
      rowCount += fresh.length;
    }
    if (page.dataset.cursor) rows.dataset.cursor = page.dataset.cursor;
    else delete rows.dataset.cursor;
    updateMeta();
    scroll.scrollTop = offset + Math.max(0, scroll.scrollHeight - prior);
  } catch {
    // 读取失败仍可重试同一个游标。
  } finally {
    if (olderRequest === request) olderRequest = undefined;
    button.textContent = '加载更早';
    button.disabled = false;
  }
}

function updateCleanup() {
  const dirty =
    savedPolicy &&
    (savedPolicy.retention_days !== days.get() || savedPolicy.max_rows !== count.get());
  const save = action('save');
  save.disabled = savingPolicy || !dirty;
  save.textContent = savingPolicy ? '保存中…' : '保存';
}

const days = bindNumber(root.querySelector<HTMLInputElement>('#logs-days')!, updateCleanup);
const count = bindNumber(root.querySelector<HTMLInputElement>('#logs-rows')!, updateCleanup);

function renderPolicy(settings: Policy) {
  savedPolicy = settings;
  days.set(settings.retention_days);
  count.set(settings.max_rows);
  updateCleanup();
}

async function setCleanup(open: boolean) {
  cleanup.hidden = !open;
  action('cleanup').setAttribute('aria-expanded', String(open));
  cleanupRequest?.abort();
  if (!open) return;
  const request = new AbortController();
  cleanupRequest = request;
  savedPolicy = undefined;
  days.set(7);
  count.set(100000);
  updateCleanup();
  try {
    const settings = await notesRpc<Policy>('get_log_settings', {}, request.signal);
    if (!request.signal.aborted) renderPolicy(settings);
  } catch {
    // 读取失败时保留默认值。
  }
}

async function savePolicy() {
  savingPolicy = true;
  updateCleanup();
  try {
    const settings = await notesRpc<Policy>(
      'update_log_settings',
      {
        retention_days: days.get(),
        max_rows: count.get(),
      },
      signal,
    );
    if (!signal.aborted) {
      renderPolicy(settings);
      showNoteToast('清理策略已保存');
    }
  } catch (error) {
    if (!signal.aborted) showNoteToast(editorFailure('保存失败', error), 'danger');
  } finally {
    savingPolicy = false;
    updateCleanup();
  }
}

async function exportLogs() {
  if (exporting) return;
  exporting = true;
  const button = action('export');
  const label = button.querySelector('span')!;
  label.textContent = '导出中…';
  button.disabled = true;
  try {
    const text = await notesRpc<string>(
      'export_logs',
      {
        levels: selectedLevels(),
        target: target || null,
        query: term || null,
      },
      signal,
    );
    if (signal.aborted) return;
    const url = URL.createObjectURL(new Blob([text], { type: 'text/plain;charset=utf-8' }));
    const link = document.createElement('a');
    link.href = url;
    link.download = `yggdrasil-logs-${new Date().toISOString().slice(0, 10)}.log`;
    link.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
    const lines = text.length ? text.replace(/\n$/, '').split('\n').length : 0;
    showNoteToast(`已导出 ${lines} 条日志`);
  } catch {
    if (!signal.aborted) showNoteToast('日志导出失败，请重试', 'danger');
  } finally {
    exporting = false;
    label.textContent = '导出日志';
    button.disabled = false;
  }
}

for (const level of levels) {
  level.addEventListener(
    'click',
    () => {
      level.setAttribute('aria-pressed', String(level.getAttribute('aria-pressed') !== 'true'));
      void load();
    },
    { signal },
  );
}
query.addEventListener(
  'input',
  () => {
    if (term && !query.value) {
      term = '';
      void load();
    }
  },
  { signal },
);
query.addEventListener(
  'keydown',
  (event) => {
    if (
      event.key === 'Enter' &&
      !event.isComposing &&
      event.keyCode !== 229 &&
      term !== query.value
    ) {
      term = query.value;
      void load();
    }
  },
  { signal },
);
scroll.addEventListener(
  'scroll',
  () => {
    if (scrollFrame) return;
    scrollFrame = requestAnimationFrame(() => {
      scrollFrame = 0;
      const nextStuck = scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight < 48;
      if (nextStuck !== stuck) {
        stuck = nextStuck;
        bottomButton.hidden = stuck;
      }
    });
  },
  { passive: true, signal },
);
root.addEventListener(
  'click',
  (event) => {
    if (!(event.target instanceof Element)) return;
    const button = event.target.closest<HTMLButtonElement>('button');
    if (!button || button.disabled) return;
    if (button.classList.contains('logs-target')) {
      const selected = button.textContent ?? '';
      if (selected !== target) {
        target = selected;
        targetSelect.set(target);
        void load();
      }
    }
    switch (button.dataset.logsAction) {
      case 'cleanup':
        void setCleanup(cleanup.hidden === true);
        break;
      case 'close-cleanup':
        void setCleanup(false);
        break;
      case 'save':
        void savePolicy();
        break;
      case 'export':
        void exportLogs();
        break;
      case 'older':
        void loadOlder();
        break;
      case 'bottom':
        bottom();
        stuck = true;
        button.hidden = true;
        break;
      case 'follow':
        following = !following;
        button.setAttribute('aria-checked', String(following));
        if (following && stuck) bottom();
        break;
    }
  },
  { signal },
);
window.addEventListener(
  'pagehide',
  (event) => {
    disconnect();
    if (scrollFrame) {
      cancelAnimationFrame(scrollFrame);
      scrollFrame = 0;
    }
    pending?.abort();
    olderRequest?.abort();
    cleanupRequest?.abort();
    if (!event.persisted) life.abort();
  },
  { signal },
);
window.addEventListener(
  'pageshow',
  (event) => {
    if (event.persisted) connect();
  },
  { signal },
);

localizeRows(rows);
rowCount = chunkifyContainer(rows);
updateMeta();
bottom();
connect();

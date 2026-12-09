import { showNoteToast } from '../../shared/editor/notes-editor-settings';
import { notesRpc } from '../../shared/editor/notes-editor-state';
import { editorFailure } from '../../shared/editor/notes-editor-transport';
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

function localize(time: HTMLTimeElement) {
  const iso = time.dateTime;
  const date = new Date(iso);
  if (!Number.isFinite(date.getTime())) return;
  const clock = `${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
  time.textContent = `${clock}.${pad(date.getMilliseconds(), 3)}`;
  const zone = -date.getTimezoneOffset();
  const year = date.getFullYear();
  const day = `${year}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
  const fraction = iso.match(/\.\d+(?=Z|[+-]\d\d:\d\d$)/)?.[0] ?? '';
  time.title = `${day}T${clock}${fraction}${zone < 0 ? '-' : '+'}${pad(Math.floor(Math.abs(zone) / 60))}:${pad(Math.abs(zone) % 60)}`;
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

function append(element: HTMLElement) {
  rows.querySelector('.logs-empty')?.remove();
  rows.append(element);
  if (rows.childElementCount > 2000) {
    const discard = Array.from(rows.children).slice(0, 500);
    for (const old of discard) old.remove();
  }
  if (following && stuck) bottom();
}

function disconnect() {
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
          const row = rowTemplate.content.firstElementChild!.cloneNode(true) as HTMLElement;
          row.dataset.level = record.level;
          const time = row.querySelector('time')!;
          time.dateTime = record.ts;
          localize(time);
          row.querySelector('.logs-level')!.textContent = record.level;
          row.querySelector('.logs-target')!.textContent = record.target;
          row.querySelector('.logs-message')!.textContent = record.message;
          append(row);
        } catch {
          // 丢弃服务端损坏的一条增量，下一条正常追加。
        }
      },
      { signal: events.signal },
    );
    stream.addEventListener(
      'gap',
      (event) => {
        const text = document.createElement('div');
        const missed = /^missed (\d+)/.exec(event.data)?.[1];
        text.className = 'logs-gap';
        text.textContent = missed ? `…部分日志已跳过（${missed} 条）…` : '…部分日志已跳过…';
        append(text);
      },
      { signal: events.signal },
    );
  } catch {
    banner.hidden = false;
  }
}

async function history(request: AbortSignal, cursor?: string) {
  const address = `/admin/fragments/logs?${filters()}${cursor ? `&before=${cursor}` : ''}`;
  const response = await fetch(address, { signal: request });
  if (!response.ok || response.redirected) throw new Error('历史日志加载失败');
  const fragment = document.createElement('template');
  fragment.innerHTML = await response.text();
  const page = fragment.content.querySelector<HTMLElement>('[data-logs-rows]');
  if (!page) throw new Error('历史日志响应无效');
  return page;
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
    rows.prepend(
      ...Array.from(page.querySelectorAll<HTMLElement>('[data-id]')).filter(
        (entry) => !ids.has(entry.dataset.id),
      ),
    );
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
    stuck = scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight < 48;
    action('bottom').hidden = stuck;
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
updateMeta();
bottom();
connect();

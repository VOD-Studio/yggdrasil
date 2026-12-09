import { bindSegmented } from '../../shared/ui/segmented';
import { bindSelect, encodePathComponent } from '../shared/admin-controls';
import { bindSystemBackup } from './admin-system-backup';
import { bindSystemSql } from './admin-system-sql';

const root = document.querySelector<HTMLElement>('[data-admin-system]')!;
const panel = root.querySelector<HTMLElement>('[data-sys-tab]')!;
const lifetime = new AbortController();
let tabLifetime = new AbortController();
let active = 'server_status';

function template(tab: string) {
  return root.querySelector<HTMLTemplateElement>(`[data-sys-${tab}]`)!.content.cloneNode(true);
}

function switchTab(tab: string) {
  if (active === tab) return;
  active = tab;
  tabLifetime.abort();
  tabLifetime = new AbortController();
  panel.replaceChildren(template(tab));
  const { signal } = tabLifetime;
  if (tab === 'server_status' || tab === 'db_status') bindStatus(tab, signal, true);
  else if (tab === 'backup') bindSystemBackup(panel, signal);
  else if (tab === 'sql_console') bindSystemSql(panel, signal);
  else bindExport(signal);
}

function bindStatus(tab: string, signal: AbortSignal, initial: boolean) {
  const refresh = panel.querySelector<HTMLButtonElement>('[data-sys-refresh]')!;
  const caption = refresh.querySelector('span')!;
  const live = panel.querySelector<HTMLElement>('.sys-live')!;
  let timer = 0;
  let issued = 0;
  let applied = 0;
  let interval = tab === 'server_status' ? 10000 : 0;
  const select = bindSelect(panel.querySelector<HTMLElement>('[data-native-select]')!, (value) => {
    interval = Number(value);
    if (interval) live.dataset.on = 'true';
    else delete live.dataset.on;
    schedule();
  });
  select.set(String(interval));

  function schedule() {
    clearInterval(timer);
    if (interval) timer = window.setInterval(reload, interval);
  }

  function apply(next: HTMLElement) {
    const previous = panel.querySelector<HTMLElement>('[data-sys-status]')!;
    const currentMetrics = previous.querySelector('.sys-metrics:not([aria-hidden])');
    const newMetrics = next.querySelector('.sys-metrics');
    if (!newMetrics && currentMetrics) return;
    if (!currentMetrics || !newMetrics) {
      previous.replaceWith(next);
      return;
    }

    // 指标、占用条和滚动区沿用原节点，持续更新时保留过渡和横向滚动。
    for (const [index, metric] of [...currentMetrics.children].entries()) {
      const updated = newMetrics.children[index];
      const value = metric.querySelector<HTMLElement>('.sys-metric-value')!;
      const newValue = updated.querySelector<HTMLElement>('.sys-metric-value')!;
      value.textContent = newValue.textContent;
      value.title = newValue.title;
      const meta = metric.querySelector<HTMLElement>('.sys-metric-meta')!;
      const newMeta = updated.querySelector<HTMLElement>('.sys-metric-meta')!;
      meta.textContent = newMeta.textContent;
      meta.hidden = newMeta.hidden;
      const meter = metric.querySelector<HTMLElement>('.sys-meter');
      const newMeter = updated.querySelector<HTMLElement>('.sys-meter');
      if (!meter || !newMeter) continue;
      if (newMeter.dataset.warn) meter.dataset.warn = 'true';
      else delete meter.dataset.warn;
      (meter.firstElementChild as HTMLElement).style.width = (
        newMeter.firstElementChild as HTMLElement
      ).style.width;
    }
    for (const section of [...previous.querySelectorAll<HTMLElement>('.sys-section')]) {
      const updated = [...next.querySelectorAll<HTMLElement>('.sys-section')].find(
        (item) => item.getAttribute('aria-labelledby') === section.getAttribute('aria-labelledby'),
      );
      if (!updated) {
        section.remove();
        continue;
      }
      const header = updated.querySelector('.sys-section-head');
      const rows = updated.querySelector('tbody');
      if (header) section.querySelector('.sys-section-head')?.replaceWith(header);
      if (rows) section.querySelector('tbody')?.replaceWith(rows);
      updated.remove();
    }
    const index = next.querySelector('[aria-labelledby="sys-index-h"]');
    if (index) previous.querySelector('[aria-labelledby="sys-conn-h"]')?.before(index);
  }

  async function reload() {
    const sequence = ++issued;
    refresh.disabled = true;
    caption.textContent = '刷新中…';
    const retry = panel.querySelector<HTMLButtonElement>('[data-retry]');
    if (retry) retry.disabled = true;
    let next: HTMLElement;
    try {
      const response = await fetch(`/admin/fragments/system/${tab}`, { signal });
      if (!response.ok) throw new Error();
      const result = document.createElement('template');
      result.innerHTML = await response.text();
      next = result.content.querySelector<HTMLElement>('[data-sys-status]')!;
      if (!next) throw new Error();
    } catch {
      const result = template(`error-${tab}`) as DocumentFragment;
      next = result.firstElementChild as HTMLElement;
    }
    if (signal.aborted) return;
    if (sequence > applied) {
      applied = sequence;
      apply(next);
    }
    if (sequence === issued) {
      refresh.disabled = false;
      caption.textContent = '立即刷新';
    }
  }

  panel.addEventListener(
    'click',
    (event) => {
      if ((event.target as HTMLElement).closest('[data-sys-refresh], [data-retry]')) void reload();
    },
    { signal },
  );
  signal.addEventListener('abort', () => clearInterval(timer), { once: true });
  schedule();
  if (initial) void reload();
}

function bindExport(signal: AbortSignal) {
  const name = panel.querySelector<HTMLInputElement>('#export-table')!;
  const query = panel.querySelector<HTMLTextAreaElement>('#export-query')!;
  const button = panel.querySelector<HTMLButtonElement>('[data-sys-export]')!;
  const columns = panel.querySelector<HTMLButtonElement>('[role="switch"]')!;
  let table = true;
  let format = 'csv';

  function update() {
    button.disabled = !(table ? name.value : query.value).trim();
  }

  bindSegmented(panel.querySelector<HTMLElement>('[data-sys-export-mode]')!, signal, (mode) => {
    table = mode === 'table';
    panel.querySelector<HTMLElement>('[data-sys-export-table]')!.hidden = !table;
    panel.querySelector<HTMLElement>('[data-sys-export-query]')!.hidden = table;
    update();
  });
  bindSegmented(panel.querySelector<HTMLElement>('[data-sys-export-format]')!, signal, (value) => {
    format = value;
  });
  panel.addEventListener('input', update, { signal });
  columns.addEventListener(
    'click',
    () => {
      columns.setAttribute('aria-checked', String(columns.getAttribute('aria-checked') !== 'true'));
    },
    { signal },
  );
  button.addEventListener(
    'click',
    () => {
      const source = table ? `table:${name.value.trim()}` : `query:${query.value}`;
      window.open(
        `/api/database/export?source=${encodePathComponent(source)}&format=${format}&include_columns=${columns.getAttribute('aria-checked')}`,
      );
    },
    { signal },
  );
}

bindSegmented(root.querySelector<HTMLElement>('[data-sys-tabs]')!, lifetime.signal, switchTab);
bindStatus(active, tabLifetime.signal, false);
window.addEventListener(
  'pagehide',
  (event) => {
    if (event.persisted) return;
    tabLifetime.abort();
    lifetime.abort();
  },
  { signal: lifetime.signal },
);

import type { ThemeName } from '@yggdrasil/shared';
import { loadBrowserLibrary } from '../../shared/browser-library';
import { notesRpc } from '../../shared/editor/notes-editor-state';

const WRITE_SQL_RE = /\b(?:update|delete|insert|alter|drop|truncate|create)\b/i;

/** 判断 SQL 是否可能包含写操作，使用词边界匹配避免 updated_at / created_at 等列名误报。 */
export function isWriteSql(sql: string): boolean {
  return WRITE_SQL_RE.test(sql);
}

export function bindSystemSql(panel: HTMLElement, signal: AbortSignal) {
  const host = panel.querySelector<HTMLElement>('.sys-sql-editor')!;
  const run = panel.querySelector<HTMLButtonElement>('.sys-sql-run')!;
  const caption = run.querySelector('span')!;
  const failure = panel.querySelector<HTMLElement>('.library-load-failure')!;
  const error = panel.querySelector<HTMLElement>('.sys-error')!;
  const result = panel.querySelector<HTMLElement>('[data-sql-result]')!;
  const theme = (): ThemeName =>
    document.documentElement.classList.contains('dark') ? 'dark' : 'light';
  const checked = (name: string) =>
    panel.querySelector<HTMLInputElement>(`input[name="${name}"]`)!.checked;
  let editor: ReturnType<Window['CodeMirrorEditor']['create']> | undefined;
  let busy = false;

  async function execute() {
    if (!editor || busy) return;
    const sql = editor.getValue();
    const opts = {
      with_explain: checked('with_explain'),
      allow_multi: checked('allow_multi'),
      confirm_dangerous: checked('confirm_dangerous'),
    };
    error.hidden = true;
    if (
      !opts.confirm_dangerous &&
      isWriteSql(sql) &&
      !window.confirm(
        '这是写操作（修改数据/结构），确认执行？\n\n高危操作（DROP/TRUNCATE/ALTER）还需勾选「我了解后果」。',
      )
    )
      return;
    busy = true;
    run.disabled = true;
    caption.textContent = '执行中…';

    try {
      const response = await fetch('/admin/fragments/system/query', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ sql, opts }),
        signal,
      });
      const body = await response.text();
      if (signal.aborted) return;
      if (!response.ok) throw new Error(body);
      const template = document.createElement('template');
      template.innerHTML = body;
      if (!template.content.querySelector('.sys-result')) throw new Error();
      result.replaceChildren(template.content);
      result.hidden = false;
    } catch (failure) {
      if (signal.aborted) return;
      error.textContent = (failure instanceof Error && failure.message) || '执行失败，请稍后再试';
      error.hidden = false;
    } finally {
      busy = false;
      if (!signal.aborted) {
        caption.textContent = '执行';
        run.disabled = false;
      }
    }
  }

  async function load() {
    failure.hidden = true;
    try {
      await loadBrowserLibrary('codemirror');
      if (signal.aborted) return;
      editor = window.CodeMirrorEditor.create(host, {
        value: '',
        language: 'sql',
        theme: theme(),
        vim: true,
        onRunShortcut: () => void execute(),
      });
      run.disabled = false;
      void notesRpc<Parameters<NonNullable<typeof editor>['setSchema']>[0]>(
        'get_db_schema',
        {},
        signal,
      )
        .then((schema) => {
          if (!signal.aborted) editor?.setSchema(schema);
        })
        .catch(() => {});
    } catch {
      if (!signal.aborted) failure.hidden = false;
    }
  }

  const listener = new MutationObserver(() => editor?.setTheme(theme()));
  listener.observe(document.documentElement, { attributes: true, attributeFilter: ['class'] });
  signal.addEventListener(
    'abort',
    () => {
      listener.disconnect();
      editor?.destroy();
    },
    { once: true },
  );
  run.addEventListener('click', () => void execute(), { signal });
  failure.querySelector('button')!.addEventListener('click', () => void load(), { signal });
  bindSqlRows(result, signal);
  void load();
}

export function bindSqlRows(root: HTMLElement, signal: AbortSignal) {
  root.addEventListener(
    'click',
    (event) => {
      const row = (event.target as HTMLElement).closest<HTMLTableRowElement>('tr.sql-row');
      if (!row) return;
      const table = row.closest('table')!;
      const previous = table.querySelector<HTMLElement>('.sql-row[data-expanded="true"]');
      previous?.setAttribute('data-expanded', 'false');
      table.querySelector('.sql-detail')?.remove();
      if (row === previous) return;

      row.dataset.expanded = 'true';
      const detail = document.createElement('tr');
      detail.className = 'sql-detail';
      const cell = detail.insertCell();
      cell.colSpan = row.cells.length;
      const body = document.createElement('div');
      body.className = 'sql-detail-body';
      for (const [index, header] of [...table.rows[0].cells].slice(1).entries()) {
        const item = document.createElement('div');
        item.className = 'sql-detail-row';
        const key = document.createElement('span');
        key.className = 'sql-detail-key';
        key.textContent = header.textContent;
        const data = row.cells[index + 1]?.querySelector('span');
        const value = document.createElement('span');
        const isNull = !data || data.classList.contains('sql-null');
        value.className = isNull ? 'sql-null' : 'sql-detail-value';
        value.textContent = isNull ? 'NULL' : (data?.textContent ?? '');
        item.append(key, value);
        body.append(item);
      }
      cell.append(body);
      row.after(detail);
    },
    { signal },
  );
}

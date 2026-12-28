import { notesRpc } from '../../shared/editor/notes-editor-state';
import { editorFailure } from '../../shared/editor/notes-editor-transport';
import { mountConfirmModal } from '../../shared/ui/modal';
import { formatAssetBytes } from '../assets/admin-asset-upload';
import { encodePathComponent } from '../shared/admin-controls';

interface Backup {
  filename: string;
  size_bytes: number;
  origin: string;
  mode: string;
  uploads_filename: string | null;
  uploads_size_bytes: number | null;
}

interface Progress {
  stage: string;
  percent: number;
  error: string | null;
  detail: string | null;
  status: 'Running' | 'Done' | 'Failed';
}

type Action = 'restore' | 'delete';

const MAX_IMPORT_BYTES = 512 * 1024 * 1024;

export function bindSystemBackup(panel: HTMLElement, signal: AbortSignal) {
  const button = (name: string) => panel.querySelector<HTMLButtonElement>(`[data-backup-${name}]`)!;
  const refreshButton = button('refresh');
  const create = button('create');
  const file = panel.querySelector<HTMLInputElement>('input[type="file"]')!;
  const fileLabel = file.parentElement!;
  const progress = panel.querySelector<HTMLElement>('.sys-progress')!;
  const error = panel.querySelector<HTMLElement>('[role="alert"]')!;
  const table = panel.querySelector<HTMLElement>('[data-backup-list]')!;
  const empty = panel.querySelector<HTMLElement>('[data-backup-empty]')!;
  const body = table.querySelector('tbody')!;
  const model = panel.querySelector<HTMLTemplateElement>('[data-backup-row]')!;
  const rows = new Map<string, { key: string; node: HTMLTableRowElement }>();
  let busy = false;
  let importing = false;
  let loading = false;
  let sequence = 0;
  let timer = 0;
  let closeConfirm: (() => void) | undefined;

  function update() {
    refreshButton.disabled = loading || busy;
    create.disabled = busy;
    create.textContent = busy ? '处理中…' : '创建备份';
    file.disabled = busy;
    if (busy) fileLabel.setAttribute('aria-disabled', 'true');
    else fileLabel.removeAttribute('aria-disabled');
    fileLabel.querySelector('span')!.textContent = importing ? '导入中…' : '导入备份';
    for (const { node } of rows.values()) {
      node.querySelector<HTMLButtonElement>('[data-backup-restore]')!.disabled =
        busy || node.dataset.salvage === 'true';
      node.querySelector<HTMLButtonElement>('[data-backup-delete]')!.disabled = busy;
    }
    table.hidden = !rows.size;
    empty.hidden = rows.size > 0 || loading;
  }

  function setError(message = '') {
    error.textContent = message;
    error.hidden = !message;
  }

  function showProgress(task: Progress) {
    progress.querySelector('.sys-progress-stage')!.textContent = task.stage;
    progress.querySelector('.sys-progress-pct')!.textContent = `${task.percent}%`;
    progress.querySelector<HTMLElement>('.sys-progress-bar > div')!.style.transform =
      `scaleX(${Math.max(0, Math.min(1, task.percent / 100))})`;
    const detail = progress.querySelector<HTMLElement>('[data-backup-detail]')!;
    const failure = progress.querySelector<HTMLElement>('[data-backup-task-error]')!;
    detail.textContent = task.detail;
    detail.hidden = task.detail === null;
    failure.textContent = task.error === null ? '' : `错误：${task.error}`;
    failure.hidden = task.error === null;
    progress.hidden = false;
  }

  function addRow(backup: Backup) {
    const row = model.content.firstElementChild!.cloneNode(true) as HTMLTableRowElement;
    const field = (name: string) => row.querySelector<HTMLElement>(`[data-backup-${name}]`)!;
    const link = (name: string) => row.querySelector<HTMLAnchorElement>(`[data-backup-${name}]`)!;
    const salvage =
      backup.mode === 'sql-fallback' ||
      (backup.mode === 'unknown' && backup.filename.endsWith('_sqlfallback.sql'));
    row.dataset.backupId = backup.filename;
    row.dataset.salvage = String(salvage);
    field('filename').textContent = backup.filename;
    field('mode').textContent = backup.mode;
    field('size').textContent = formatAssetBytes(backup.size_bytes);
    if (salvage) field('salvage').hidden = false;
    else field('salvage').remove();
    const origin = row.querySelector<HTMLElement>('.status-dot')!;
    origin.textContent = backup.origin === 'auto' ? '自动' : '手动';
    origin.dataset.tone = backup.origin === 'auto' ? 'clay' : 'muted';
    link('download').href = `/api/database/backups/${encodePathComponent(backup.filename)}`;
    if (backup.uploads_filename) {
      const uploads = link('uploads');
      uploads.href = `/api/database/backups/${encodePathComponent(backup.uploads_filename)}`;
      uploads.hidden = false;
      const size = field('uploads-size');
      size.textContent = `素材 ${formatAssetBytes(backup.uploads_size_bytes ?? 0)}`;
      size.hidden = false;
    } else {
      link('uploads').remove();
      field('uploads-size').remove();
    }
    return row;
  }

  function setRows(backups: Backup[]) {
    const ids = new Set(backups.map((backup) => backup.filename));
    for (const [id, row] of rows) {
      if (ids.has(id)) continue;
      row.node.remove();
      rows.delete(id);
    }
    for (const [index, backup] of backups.entries()) {
      const key = JSON.stringify(backup);
      let row = rows.get(backup.filename);
      if (row?.key !== key) {
        row?.node.remove();
        row = { key, node: addRow(backup) };
        rows.set(backup.filename, row);
      }
      const current = body.children[index] ?? null;
      if (row.node !== current) body.insertBefore(row.node, current);
    }
  }

  async function refresh() {
    const current = ++sequence;
    loading = true;
    setError();
    update();
    try {
      const backups = await notesRpc<Backup[]>('list_backups', {}, signal);
      if (!signal.aborted && current === sequence) setRows(backups);
    } catch (failure) {
      if (!signal.aborted && current === sequence)
        setError(editorFailure('读取备份列表失败', failure));
    } finally {
      if (!signal.aborted && current === sequence) {
        loading = false;
        update();
      }
    }
  }

  function finish() {
    if (signal.aborted) return;
    importing = false;
    busy = false;
    update();
  }

  function poll(id: string) {
    timer = window.setTimeout(async () => {
      try {
        const task = await notesRpc<Progress>('get_task_progress', { task_id: id }, signal);
        if (signal.aborted) return;
        showProgress(task);
        if (task.status === 'Running') poll(id);
        else {
          void refresh();
          finish();
        }
      } catch (failure) {
        if (signal.aborted) return;
        setError(editorFailure('获取备份进度失败', failure));
        finish();
      }
    }, 1500);
  }

  async function start(filename?: string) {
    if (busy) return;
    busy = true;
    setError();
    progress.hidden = true;
    update();
    try {
      const task =
        filename === undefined
          ? await notesRpc<string>('create_backup', {}, signal)
          : await notesRpc<string>('restore_backup', { filename, confirm: true }, signal);
      if (!signal.aborted) poll(task);
    } catch (failure) {
      if (signal.aborted) return;
      setError(editorFailure(filename === undefined ? '备份失败' : '恢复失败', failure));
      finish();
    }
  }

  async function remove(filename: string) {
    if (busy) return;
    busy = true;
    setError();
    update();
    try {
      await notesRpc('delete_backup', { filename }, signal);
      if (!signal.aborted) void refresh();
    } catch (failure) {
      if (!signal.aborted) setError(editorFailure('删除失败', failure));
    } finally {
      finish();
    }
  }

  async function upload(selected: File) {
    if (!selected.name.endsWith('.sql')) {
      setError('仅接受 .sql 备份文件');
      return;
    }
    if (selected.size > MAX_IMPORT_BYTES) {
      setError('文件超过导入上限（512MB）');
      return;
    }
    busy = true;
    importing = true;
    setError();
    update();
    const data = new FormData();
    data.append('file', selected);
    try {
      const response = await fetch('/api/database/backups/import', {
        method: 'POST',
        body: data,
        signal,
      });
      const result: { success?: boolean; error?: string } | null = await response
        .json()
        .catch(() => null);
      if (signal.aborted) return;
      if (result?.success) void refresh();
      else {
        setError(
          result?.error ??
            (response.status === 413
              ? '文件超过服务器允许的大小'
              : `服务器返回了错误（HTTP ${response.status}）`),
        );
      }
    } catch {
      if (!signal.aborted) setError('网络连接中断，请检查网络后重试');
    } finally {
      finish();
    }
  }

  function confirm(action: Action, filename: string) {
    if (busy || closeConfirm) return;
    const template = panel.querySelector<HTMLTemplateElement>(`[data-backup-confirm="${action}"]`)!;
    const overlay = template.content.firstElementChild!.cloneNode(true) as HTMLElement;
    overlay.querySelector('p')!.textContent =
      action === 'restore'
        ? `现有数据会被「${filename}」覆盖。只恢复数据库，素材不随之还原，需要从配对的压缩包手动恢复。`
        : `「${filename}」会从磁盘上删除，无法恢复。`;
    closeConfirm = mountConfirmModal({
      overlay,
      parent: panel,
      signal,
      cancelSelector: '[data-backup-cancel]',
      confirmSelector: '[data-backup-confirmed]',
      onConfirm() {
        if (action === 'restore') void start(filename);
        else void remove(filename);
      },
      onClose: () => {
        closeConfirm = undefined;
      },
    });
  }

  refreshButton.addEventListener('click', () => void refresh(), { signal });
  create.addEventListener('click', () => void start(), { signal });
  file.addEventListener(
    'change',
    () => {
      const selected = file.files?.[0];
      file.value = '';
      if (selected && !busy) void upload(selected);
    },
    { signal },
  );
  body.addEventListener(
    'click',
    (event) => {
      const target = (event.target as HTMLElement).closest('button');
      const row = target?.closest('tr');
      if (!target || !row?.dataset.backupId) return;
      confirm(
        target.hasAttribute('data-backup-restore') ? 'restore' : 'delete',
        row.dataset.backupId,
      );
    },
    { signal },
  );
  signal.addEventListener('abort', () => clearTimeout(timer), { once: true });
  void refresh();
}

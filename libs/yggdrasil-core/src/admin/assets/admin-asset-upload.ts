import { uploadNoteEditorImage } from '../../shared/editor/notes-editor-transport';
import { mountModal } from '../../shared/ui/modal';

type State = 'queued' | 'uploading' | 'done' | 'failed';
interface Item {
  id: number;
  file?: File;
  name: string;
  size: string;
  state: State;
  error: string;
  removing?: true;
}
interface Batch {
  remaining: number;
  uploaded: boolean;
}

const MAX_BYTES = 5 * 1024 * 1024;
const MIME = new Set(['image/jpeg', 'image/png', 'image/gif', 'image/webp']);

export function formatAssetBytes(bytes: number) {
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  let value = bytes;
  let unit = 0;
  while (Math.abs(value) >= 1024 && unit < units.length - 1) {
    unit++;
    value /= 1024;
  }
  return `${unit === 0 ? value : value.toFixed(1)} ${units[unit]}`;
}

export function assetUploader(root: HTMLElement, lifetime: AbortSignal, refreshed: () => void) {
  const modal = root.querySelector<HTMLTemplateElement>('[data-asset-upload-modal]')!;
  const model = root.querySelector<HTMLTemplateElement>('[data-asset-upload-row]')!;
  const concurrency = Math.min(8, Math.max(1, Number(root.dataset.uploadConcurrency) || 3));
  const items = new Map<number, Item>();
  const nodes = new Map<number, HTMLLIElement>();
  const scheduled = new Set<number>();
  let pending: { item: Item; batch: Batch }[] = [];
  let sheet: HTMLElement | undefined;
  let next = 0;
  let workers = 0;

  function delay(task: () => void, interval: number) {
    const timer = window.setTimeout(() => {
      scheduled.delete(timer);
      if (!lifetime.aborted) task();
    }, interval);
    scheduled.add(timer);
  }

  function render() {
    if (!sheet || lifetime.aborted) return;
    const rows = sheet.querySelector<HTMLUListElement>('.asset-upload-rows')!;
    rows.hidden = !items.size;
    let done = 0;
    let ongoing = 0;
    let failed = 0;
    for (const item of items.values()) {
      if (item.state === 'done') done++;
      else if (item.state === 'failed') failed++;
      else ongoing++;
      let row = nodes.get(item.id);
      if (!row) {
        row = model.content.firstElementChild!.cloneNode(true) as HTMLLIElement;
        row.dataset.uploadId = String(item.id);
        const name = row.querySelector<HTMLElement>('.asset-upload-name')!;
        name.textContent = name.title = item.name;
        row.querySelector('.asset-upload-size')!.textContent = item.size;
        nodes.set(item.id, row);
        rows.append(row);
      }
      row.dataset.state = item.state;
      if (item.removing) row.dataset.removing = 'true';
      const visible = (selector: string, show: boolean) => {
        row.querySelector<HTMLElement>(selector)!.hidden = !show;
      };
      visible('[data-upload-wait]', item.state === 'queued');
      visible('[data-upload-live]', item.state === 'uploading');
      visible('[data-upload-done]', item.state === 'done');
      visible('[data-upload-failure]', item.state === 'failed');
      visible('.asset-upload-bar', item.state === 'uploading');
      visible('.asset-upload-size', item.state === 'queued' || item.state === 'done');
      const error = row.querySelector<HTMLElement>('.asset-upload-error')!;
      error.hidden = item.state !== 'failed';
      error.textContent = error.title = item.error;
    }
    const counts = [
      done ? `${done} 张完成` : '',
      ongoing ? `${ongoing} 张上传中` : '',
      failed ? `${failed} 张失败` : '',
    ].filter(Boolean);
    sheet.querySelector('[data-upload-summary]')!.textContent = counts.length
      ? counts.join(' · ')
      : '可以一次选择多张，也可以直接粘贴';
  }

  async function upload(item: Item) {
    if (!item.file || item.removing || lifetime.aborted) return false;
    item.state = 'uploading';
    item.error = '';
    render();
    try {
      await uploadNoteEditorImage('/api/upload', item.file, lifetime);
      if (lifetime.aborted) return false;
      item.state = 'done';
      item.file = undefined;
      return true;
    } catch (cause) {
      item.state = 'failed';
      item.error = cause instanceof Error ? cause.message : '上传失败';
      return false;
    } finally {
      render();
    }
  }

  function pump() {
    if (lifetime.aborted) return;
    while (workers < concurrency && pending.length) {
      const job = pending.shift()!;
      workers++;
      void upload(job.item)
        .then((ok) => {
          job.batch.uploaded ||= ok;
          job.batch.remaining--;
          if (!lifetime.aborted && job.batch.remaining === 0 && job.batch.uploaded) refreshed();
        })
        .finally(() =>
          delay(() => {
            workers--;
            pump();
          }, 500 * concurrency),
        );
    }
  }

  function enqueue(files: FileList | null | undefined) {
    const batch: Batch = { remaining: 0, uploaded: false };
    for (const file of Array.from(files ?? [])) {
      const error = !MIME.has(file.type)
        ? '不支持的文件类型（仅 JPEG / PNG / GIF / WebP）'
        : file.size > MAX_BYTES
          ? '大小超过 5MB 限制'
          : '';
      const item: Item = {
        id: ++next,
        name: file.name,
        size: formatAssetBytes(file.size),
        file: error ? undefined : file,
        state: error ? 'failed' : 'queued',
        error,
      };
      items.set(item.id, item);
      if (!error) {
        batch.remaining++;
        pending.push({ item, batch });
      }
    }
    render();
    pump();
  }

  window.addEventListener(
    'paste',
    (event) => {
      const files = event.clipboardData?.files;
      if (!sheet || !files?.length) return;
      event.preventDefault();
      enqueue(files);
    },
    { signal: lifetime },
  );

  lifetime.addEventListener(
    'abort',
    () => {
      pending = [];
      items.clear();
      nodes.clear();
      for (const timer of scheduled) clearTimeout(timer);
      scheduled.clear();
    },
    { once: true },
  );

  return () => {
    if (sheet || lifetime.aborted) return;
    const dialog = modal.content.firstElementChild!.cloneNode(true) as HTMLElement;
    sheet = dialog;
    const receiver = dialog.querySelector<HTMLElement>('.asset-drop')!;
    const input = receiver.querySelector<HTMLInputElement>('input[type=file]')!;
    const close = mountModal(dialog, root, lifetime, () => {
      sheet = undefined;
      nodes.clear();
    });
    receiver.addEventListener('dragenter', (event) => event.preventDefault());
    receiver.addEventListener('dragover', (event) => {
      event.preventDefault();
      receiver.dataset.drag = 'true';
    });
    receiver.addEventListener('dragleave', () => delete receiver.dataset.drag);
    receiver.addEventListener('drop', (event) => {
      event.preventDefault();
      delete receiver.dataset.drag;
      enqueue(event.dataTransfer?.files);
    });
    input.addEventListener('change', () => {
      enqueue(input.files);
      input.value = '';
    });
    dialog.addEventListener('click', (event) => {
      const button = (event.target as Element).closest<HTMLButtonElement>('[data-upload-action]');
      if (!button) return;
      const action = button.dataset.uploadAction;
      if (action === 'close') {
        close();
        return;
      }
      const row = button.closest<HTMLElement>('[data-upload-id]');
      const item = items.get(Number(row?.dataset.uploadId));
      if (item?.state !== 'failed' || item.removing) return;
      if (action === 'retry') {
        void upload(item).then((ok) => {
          if (ok && !lifetime.aborted) refreshed();
        });
      } else if (action === 'remove') {
        item.removing = true;
        item.file = undefined;
        render();
        delay(() => {
          items.delete(item.id);
          nodes.get(item.id)?.remove();
          nodes.delete(item.id);
          render();
        }, 200);
      }
    });
    render();
  };
}

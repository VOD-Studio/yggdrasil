import { mountModal } from '../../shared/ui/modal';
import { bindDemoTabs, type Fixture, readout } from './showcase-controls';

const alt = [
  '暖白纸面上的一轮陶土色圆',
  '细线网格上连起的几个点',
  '深色背景上层层展开的陶土色弧线',
  '两张叠放的卡片',
  '起伏的等高线',
];

function action(event: Event) {
  const button = (event.target as HTMLElement).closest<HTMLButtonElement>('button');
  if (!button) return;
  return [button, button.getAttribute('aria-label') || button.textContent?.trim() || ''] as const;
}

export function bindShowcasePicker(content: HTMLElement, fixture: Fixture, signal: AbortSignal) {
  const root = content.querySelector<HTMLElement>('.showcase-picker-demo')!;
  const inline = root.querySelector<HTMLElement>('.showcase-picker-panel')!;
  const samples = [
    ...inline.querySelectorAll<HTMLLIElement>('.asset-pick-grid li'),
    ...(fixture('page-2')?.querySelectorAll<HTMLLIElement>('li') ?? []),
  ].map((node, index) => ({
    node: node.cloneNode(true) as HTMLLIElement,
    name: node.querySelector('button')!.getAttribute('aria-label')!,
    url: node.querySelector('img')!.getAttribute('src')!,
    alt: alt[index],
  }));
  let selected = [0, 1];
  let query = '';
  let page = 1;
  let multiple = true;
  let overlay: HTMLElement | undefined;
  let close: (() => void) | undefined;
  let setInline: ((index: number) => void) | undefined;
  let setModal: ((index: number) => void) | undefined;

  function panel() {
    return overlay?.querySelector<HTMLElement>('.asset-picker') ?? inline;
  }

  function render() {
    const scope = panel();
    scope.querySelector<HTMLInputElement>('input')!.value = query;
    const search = query.trim().toLowerCase();
    const found = samples
      .map((item, index) => ({ ...item, index }))
      .filter((item) => item.name.toLowerCase().includes(search) || item.alt?.includes(search));
    const grid = scope.querySelector('.asset-pick-grid')!;
    const offset = (page - 1) * 3;
    const items = found.slice(offset, offset + 3).map((item) => {
      const row = item.node.cloneNode(true) as HTMLLIElement;
      const button = row.querySelector('button')!;
      const order = selected.indexOf(item.index) + 1;
      button.dataset.sampleIndex = String(item.index);
      button.setAttribute('aria-checked', String(order > 0));
      if (order > 0) button.dataset.checked = 'true';
      else delete button.dataset.checked;
      row.querySelector('.asset-pick-order')!.textContent = order ? String(order) : '';
      return row;
    });
    grid.replaceChildren(...items);
    const container = grid.parentElement!;
    container.querySelector('.asset-modal-empty')?.remove();
    if (!items.length) {
      const empty = document.createElement('p');
      empty.className = 'asset-modal-empty';
      empty.textContent = '没有找到匹配的图片';
      container.append(empty);
    }
    const pager = scope.querySelector<HTMLElement>('.asset-modal-pager');
    if (pager) {
      pager.hidden = found.length <= 3;
      pager.querySelector('.table-pager-range')!.textContent =
        `第 ${offset + 1}–${Math.min(offset + 3, found.length)} 张，共 ${found.length} 张`;
      pager.querySelector('.table-pager-page')!.textContent =
        `${page} / ${Math.ceil(found.length / 3)}`;
      const [previous, next] = pager.querySelectorAll<HTMLButtonElement>('button');
      previous.disabled = page <= 1;
      next.disabled = offset + 3 >= found.length;
    }
    const foot = scope.querySelector<HTMLElement>('.asset-modal-foot')!;
    foot.hidden = !multiple;
    foot.querySelector('span')!.textContent = selected.length
      ? `已选 ${selected.length} 张 · 按勾选顺序插入`
      : '可以多选，插入顺序与勾选顺序一致';
    const [clear, apply] = foot.querySelectorAll<HTMLButtonElement>('button');
    clear.disabled = !selected.length;
    apply.disabled = !selected.length;
    apply.textContent = selected.length ? `插入 ${selected.length} 张` : '插入';
    (overlay ? setModal : setInline)?.(multiple ? 1 : 0);
  }

  function decide(indices: number[]) {
    const message = indices.length
      ? `已确认：${indices.map((index) => samples[index].url).join('、')}`
      : '';
    if (root.classList.contains('showcase-picker-detail'))
      readout(root, message, 'showcase-demo-result');
    close?.();
  }

  function mode(index: number) {
    multiple = index === 1;
    selected = [];
    render();
  }

  function open() {
    if (overlay) return;
    const template = fixture('dialog');
    if (!template?.firstElementChild) return;
    selected = [];
    page = 1;
    const node = template.firstElementChild as HTMLElement;
    overlay = node;
    const scope = new AbortController();
    close = mountModal(node, root, signal, () => {
      scope.abort();
      overlay = undefined;
      close = undefined;
      inline.hidden = false;
      render();
    });
    inline.hidden = true;
    setModal = bindDemoTabs(node.querySelector<HTMLElement>('.segmented')!, scope.signal, mode);
    render();
  }

  const tabs = inline.querySelector<HTMLElement>('.segmented');
  if (tabs) setInline = bindDemoTabs(tabs, signal, mode);
  root.addEventListener(
    'input',
    (event) => {
      const input = event.target as HTMLInputElement;
      if (input.type !== 'search') return;
      query = input.value;
      page = 1;
      render();
    },
    { signal },
  );
  root.addEventListener(
    'click',
    (event) => {
      const item = action(event);
      if (!item) return;
      const [button, label] = item;
      if (button.dataset.sampleIndex !== undefined) {
        const index = Number(button.dataset.sampleIndex);
        if (!multiple) {
          decide([index]);
          return;
        }
        selected = selected.includes(index)
          ? selected.filter((value) => value !== index)
          : [...selected, index];
      } else if (label === '打开素材选择弹窗') {
        open();
        return;
      } else if (label === '关闭') {
        close?.();
        return;
      } else if (label === '恢复默认') {
        query = '';
        page = 1;
        multiple = true;
        selected = [0, 1];
        readout(root, '', 'showcase-demo-result');
        close?.();
      } else if (label === '清空') selected = [];
      else if (label.startsWith('插入')) {
        decide(selected);
        return;
      } else if (label === '下一页') page++;
      else if (label === '上一页') page--;
      else return;
      render();
    },
    { signal },
  );
  render();
}

export function bindShowcaseUpload(content: HTMLElement, fixture: Fixture, signal: AbortSignal) {
  const root = content.querySelector<HTMLElement>('.showcase-upload-demo')!;
  const inline = root.querySelector<HTMLElement>('.asset-upload-body')!;
  const initial = inline.querySelector<HTMLUListElement>('ul')!;
  const models = new Map(
    [...initial.querySelectorAll<HTMLLIElement>('li')].map((row) => [
      row.dataset.state!,
      row.cloneNode(true) as HTMLLIElement,
    ]),
  );
  const model = initial.cloneNode(true) as HTMLUListElement;
  model.replaceChildren();
  type Entry = { id: number; name: string; state: string; size?: string };
  const sample: Entry[] = [...initial.querySelectorAll('li')].map((row, index) => ({
    id: index + 1,
    name: row.querySelector('.asset-upload-name')!.textContent!,
    state: row.dataset.state!,
  }));
  let entries = sample.map((entry) => ({ ...entry }));
  let generation = 0;
  let overlay: HTMLElement | undefined;
  let close: (() => void) | undefined;
  const timers = new Set<number>();

  function render() {
    const host = overlay?.querySelector<HTMLElement>('.asset-upload-body') ?? inline;
    const old = host.querySelector('ul');
    if (!entries.length) {
      old?.remove();
      return;
    }
    const list = model.cloneNode(true) as HTMLUListElement;
    for (const entry of entries) {
      const row = models.get(entry.state)!.cloneNode(true) as HTMLLIElement;
      row.dataset.entryId = String(entry.id);
      const name = row.querySelector<HTMLElement>('.asset-upload-name')!;
      name.textContent = entry.name;
      name.title = entry.name;
      const size = row.querySelector('.asset-upload-size');
      if (size && entry.size) size.textContent = entry.size;
      list.append(row);
    }
    if (old) old.replaceWith(list);
    else host.append(list);
  }

  function reset(empty: boolean) {
    generation++;
    entries = empty ? [] : sample.map((entry) => ({ ...entry }));
    render();
  }

  root.addEventListener(
    'click',
    (event) => {
      const item = action(event);
      if (!item) return;
      const [button, label] = item;
      if (label === '打开上传弹窗') {
        if (overlay) return;
        const node = fixture('dialog')?.firstElementChild as HTMLElement | undefined;
        if (!node) return;
        overlay = node;
        close = mountModal(node, root, signal, () => {
          overlay = undefined;
          close = undefined;
          inline.hidden = false;
          render();
        });
        inline.hidden = true;
      } else if (label === '关闭') close?.();
      else if (label === '恢复默认' || label === '代表状态') {
        reset(false);
        close?.();
      } else if (label === '空状态') reset(true);
      else if (label.startsWith('加入示例文件')) {
        const id = Math.max(0, ...entries.map((entry) => entry.id)) + 1;
        entries.push({ id, name: `示例文件-${id}.webp`, state: 'queued', size: '540 KB' });
      } else if (label === '移除' || label === '重试') {
        const entry = entries.find(
          (entry) => String(entry.id) === button.closest('li')?.dataset.entryId,
        );
        if (!entry) return;
        if (label === '移除') entries = entries.filter((item) => item !== entry);
        else {
          const ticket = generation;
          entry.state = 'uploading';
          const timer = window.setTimeout(() => {
            timers.delete(timer);
            if (ticket !== generation || signal.aborted) return;
            entry.state = 'done';
            entry.size = '8.4 MB';
            render();
          }, 350);
          timers.add(timer);
        }
      } else return;
      render();
    },
    { signal },
  );
  signal.addEventListener(
    'abort',
    () => {
      for (const timer of timers) clearTimeout(timer);
    },
    { once: true },
  );
  render();
}

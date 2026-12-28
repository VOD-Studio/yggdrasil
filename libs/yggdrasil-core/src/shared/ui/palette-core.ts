export function makeTextMatch(text: string, query: string) {
  const chars = [...text];
  const lower = chars.map((char) => [...char.toLowerCase()][0]);
  const needle = [...query.toLowerCase()];
  const matchAt = (index: number) =>
    needle.length > 0 && needle.every((char, offset) => lower[index + offset] === char);
  return { chars, matchAt, length: needle.length };
}

export function highlightMatch(element: HTMLElement, text: string, query: string) {
  if (!query) {
    element.textContent = text;
    return;
  }
  const { chars, matchAt, length } = makeTextMatch(text, query);
  let start = 0;
  for (let index = 0; index < chars.length; ) {
    if (!matchAt(index)) {
      index++;
      continue;
    }
    element.append(chars.slice(start, index).join(''));
    const mark = document.createElement('mark');
    mark.textContent = chars.slice(index, index + length).join('');
    element.append(mark);
    index += length;
    start = index;
  }
  element.append(chars.slice(start).join(''));
}

export interface PaletteRowSpec<T> {
  item: T;
  title: string;
  query: string;
  icon: Node;
  summary?: string;
  summaryQuery?: string;
  meta?: string;
  metaClass?: string;
}

export interface PaletteRenderedRow<T> {
  item: T;
  row: HTMLElement;
  enter: HTMLElement;
  meta?: HTMLElement;
}

interface PaletteListState {
  rows: PaletteRenderedRow<unknown>[];
  onHover: (index: number) => void;
  onActivate: (item: unknown, event: MouseEvent) => void;
  lastX: number;
  lastY: number;
}

const listStates = new WeakMap<HTMLElement, PaletteListState>();
const selectedIndices = new WeakMap<PaletteRenderedRow<unknown>[], number>();

function ensureListDelegation(list: HTMLElement, state: PaletteListState): void {
  const existing = listStates.get(list);
  if (existing) {
    existing.rows = state.rows;
    existing.onHover = state.onHover;
    existing.onActivate = state.onActivate;
    return;
  }
  listStates.set(list, state);
  const indexOf = (target: EventTarget | null): number => {
    const row = target instanceof Element ? target.closest<HTMLElement>('.palette-option') : null;
    if (!row) return -1;
    const raw = row.dataset.paletteIndex;
    return raw === undefined ? -1 : Number(raw);
  };
  list.addEventListener('mousemove', (event) => {
    const current = listStates.get(list);
    if (!current) return;
    if (event.clientX === current.lastX && event.clientY === current.lastY) return;
    current.lastX = event.clientX;
    current.lastY = event.clientY;
    const index = indexOf(event.target);
    if (index >= 0) current.onHover(index);
  });
  list.addEventListener('mousedown', (event) => {
    if (indexOf(event.target) >= 0) event.preventDefault();
  });
  list.addEventListener('click', (event) => {
    const current = listStates.get(list);
    if (!current) return;
    const index = indexOf(event.target);
    if (index >= 0 && current.rows[index]) {
      current.onActivate(current.rows[index].item, event);
    }
  });
}

export function renderPaletteGroups<T>(
  list: HTMLElement,
  groups: readonly [label: string, items: PaletteRowSpec<T>[]][],
  options: {
    idPrefix: string;
    onHover: (index: number) => void;
    onActivate: (item: T, event: MouseEvent) => void;
  },
): PaletteRenderedRow<T>[] {
  const fragment = document.createDocumentFragment();
  const rows: PaletteRenderedRow<T>[] = [];
  for (const [label, entries] of groups) {
    if (!entries.length) continue;
    const group = document.createElement('div');
    group.role = 'group';
    group.setAttribute('aria-label', label);
    const heading = document.createElement('p');
    heading.className = 'palette-group-label';
    heading.textContent = label;
    group.append(heading);
    for (const entry of entries) {
      const index = rows.length;
      const row = document.createElement('div');
      row.id = `${options.idPrefix}${index}`;
      row.className = 'palette-option';
      row.role = 'option';
      row.dataset.paletteIndex = String(index);
      row.setAttribute('aria-selected', 'false');
      const tile = document.createElement('span');
      tile.className = 'palette-option-tile';
      tile.append(entry.icon.cloneNode(true));
      const text = document.createElement('span');
      text.className = 'palette-option-text';
      const title = document.createElement('span');
      title.className = 'palette-option-title';
      highlightMatch(title, entry.title, entry.query);
      text.append(title);
      if (entry.summary) {
        const summary = document.createElement('span');
        summary.className = 'palette-option-summary';
        highlightMatch(summary, entry.summary, entry.summaryQuery ?? entry.query);
        text.append(summary);
      }
      const trail = document.createElement('span');
      trail.className = 'palette-option-trail';
      const enter = document.createElement('kbd');
      enter.className = 'palette-enter';
      enter.textContent = '↵';
      enter.setAttribute('aria-hidden', 'true');
      let meta: HTMLElement | undefined;
      if (entry.meta !== undefined) {
        meta = document.createElement('span');
        meta.className = entry.metaClass ?? 'palette-option-meta';
        meta.textContent = entry.meta;
        trail.append(meta);
      }
      trail.append(enter);
      row.append(tile, text, trail);
      group.append(row);
      rows.push({ item: entry.item, row, enter, meta });
    }
    fragment.append(group);
  }
  list.replaceChildren(fragment);
  ensureListDelegation(list, {
    rows: rows as PaletteRenderedRow<unknown>[],
    onHover: options.onHover,
    onActivate: options.onActivate as (item: unknown, event: MouseEvent) => void,
    lastX: Number.NaN,
    lastY: Number.NaN,
  });
  return rows;
}

export function selectPaletteRow<T>(
  rows: PaletteRenderedRow<T>[],
  input: HTMLInputElement,
  index: number,
  scroll = false,
): number {
  const key = rows as PaletteRenderedRow<unknown>[];
  const prev = selectedIndices.get(key) ?? -1;
  if (prev === index) {
    if (rows[index]) {
      input.setAttribute('aria-activedescendant', rows[index].row.id);
      if (scroll) rows[index].row.scrollIntoView({ block: 'nearest' });
    } else {
      input.removeAttribute('aria-activedescendant');
    }
    return index;
  }
  if (prev >= 0 && rows[prev]) {
    rows[prev].row.setAttribute('aria-selected', 'false');
    rows[prev].enter.setAttribute('aria-hidden', 'true');
    if (rows[prev].meta) rows[prev].meta.removeAttribute('aria-hidden');
  }
  if (rows[index]) {
    rows[index].row.setAttribute('aria-selected', 'true');
    rows[index].enter.removeAttribute('aria-hidden');
    if (rows[index].meta) rows[index].meta.setAttribute('aria-hidden', 'true');
    input.setAttribute('aria-activedescendant', rows[index].row.id);
    if (scroll) rows[index].row.scrollIntoView({ block: 'nearest' });
    selectedIndices.set(key, index);
  } else {
    input.removeAttribute('aria-activedescendant');
    selectedIndices.set(key, -1);
  }
  return index;
}

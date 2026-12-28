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
      const enter = document.createElement('kbd');
      enter.className = 'palette-enter';
      enter.textContent = '↵';
      row.append(tile, text, enter);
      let meta: HTMLElement | undefined;
      if (entry.meta !== undefined) {
        meta = document.createElement('span');
        meta.className = entry.metaClass ?? 'palette-option-meta';
        meta.textContent = entry.meta;
        row.append(meta);
      }
      row.addEventListener('mousemove', () => options.onHover(index));
      row.addEventListener('mousedown', (event) => event.preventDefault());
      row.addEventListener('click', (event) => options.onActivate(entry.item, event));
      group.append(row);
      rows.push({ item: entry.item, row, enter, meta });
    }
    fragment.append(group);
  }
  list.replaceChildren(fragment);
  return rows;
}

export function selectPaletteRow<T>(
  rows: PaletteRenderedRow<T>[],
  input: HTMLInputElement,
  index: number,
  scroll = false,
): number {
  for (const [i, entry] of rows.entries()) {
    const selected = i === index;
    entry.row.setAttribute('aria-selected', String(selected));
    entry.enter.hidden = !selected;
    if (entry.meta) entry.meta.hidden = selected;
  }
  if (rows[index]) {
    input.setAttribute('aria-activedescendant', rows[index].row.id);
    if (scroll) rows[index].row.scrollIntoView({ block: 'nearest' });
  } else {
    input.removeAttribute('aria-activedescendant');
  }
  return index;
}

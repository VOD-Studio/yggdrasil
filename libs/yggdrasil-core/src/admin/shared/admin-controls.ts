export function bindSelect(root: HTMLElement, change: (value: string) => void) {
  const trigger = root.querySelector<HTMLButtonElement>('.select-trigger')!;
  const choice = trigger.querySelector<HTMLElement>('.select-value')!;
  const scrim = root.querySelector<HTMLElement>('.floating-scrim')!;
  const panel = root.querySelector<HTMLElement>('.listbox')!;
  const filterRow = root.querySelector<HTMLElement>('.listbox-filter')!;
  const input = filterRow.querySelector('input')!;
  const empty = root.querySelector<HTMLElement>('.listbox-empty')!;
  const items = Array.from(root.querySelectorAll<HTMLElement>('[data-value]'));
  const filterable = !filterRow.hidden;
  let value = items[0]?.dataset.value ?? '';
  let active: HTMLElement | undefined = items[0];

  const visible = () =>
    items.filter((item) => !item.hidden && item.getAttribute('aria-disabled') !== 'true');

  function highlight(item?: HTMLElement, scroll = false) {
    active = item;
    for (const option of items) option.dataset.active = String(option === item);
    const focused = filterable ? input : trigger;
    if (item) {
      focused.setAttribute('aria-activedescendant', item.id);
      if (scroll) item.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    } else focused.removeAttribute('aria-activedescendant');
  }

  function close(focus = false) {
    panel.hidden = true;
    scrim.hidden = true;
    trigger.setAttribute('aria-expanded', 'false');
    trigger.removeAttribute('aria-activedescendant');
    if (focus) trigger.focus({ preventScroll: true });
  }

  function filter() {
    const query = input.value.trim().toLowerCase();
    for (const item of items)
      item.hidden = !item
        .querySelector('.listbox-option-label')!
        .textContent!.toLowerCase()
        .includes(query);
    empty.hidden = items.some((item) => !item.hidden);
  }

  function show() {
    if (!panel.hidden) return;
    input.value = '';
    filter();
    const rect = trigger.getBoundingClientRect();
    const below = innerHeight - rect.bottom;
    const height = Math.min(Math.min(items.length, 9) * 36 + 8, 288);
    panel.dataset.placement = below < height + 14 && rect.top > below ? 'top' : 'bottom';
    panel.hidden = false;
    scrim.hidden = false;
    trigger.setAttribute('aria-expanded', 'true');
    highlight(visible().find((option) => option.dataset.value === value) ?? visible()[0], true);
    if (filterable) input.focus();
  }

  function set(next: string) {
    const selected = items.find((item) => item.dataset.value === next);
    value = next;
    choice.textContent =
      selected?.querySelector('.listbox-option-label')?.textContent ?? items[0]?.textContent ?? '';
    for (const item of items) item.setAttribute('aria-selected', String(item === selected));
  }

  function pick(item: HTMLElement) {
    if (item.getAttribute('aria-disabled') === 'true') return;
    const next = item.dataset.value!;
    const modified = next !== value;
    close(true);
    if (modified) {
      set(next);
      change(next);
    }
  }

  root.addEventListener('keydown', (event) => {
    if (event.isComposing || event.keyCode === 229) return;
    const keys = ['ArrowDown', 'ArrowUp', 'Enter', ' '];
    if (panel.hidden) {
      if (event.target === trigger && keys.includes(event.key)) {
        event.preventDefault();
        show();
      }
      return;
    }
    const options = visible();
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      if (!options.length) return;
      const current = active ? options.indexOf(active) : -1;
      const delta = event.key === 'ArrowDown' ? 1 : -1;
      const next =
        current === -1
          ? delta === 1
            ? 0
            : options.length - 1
          : (current + delta + options.length) % options.length;
      highlight(options[next], true);
    } else if (event.key === 'Home' || event.key === 'End') {
      event.preventDefault();
      highlight(event.key === 'Home' ? options[0] : options[options.length - 1], true);
    } else if (event.key === 'Enter' || (event.key === ' ' && !filterable)) {
      event.preventDefault();
      if (active && options.includes(active)) pick(active);
    } else if (event.key === 'Escape') {
      event.preventDefault();
      close(true);
    } else if (event.key === 'Tab') close();
  });
  trigger.addEventListener('click', show);
  scrim.addEventListener('click', () => close());
  input.addEventListener('input', () => {
    filter();
    highlight(visible()[0]);
  });
  for (const item of items) {
    item.addEventListener('mousedown', (event) => event.preventDefault());
    item.addEventListener('mouseenter', () => {
      if (item.getAttribute('aria-disabled') !== 'true') highlight(item);
    });
    item.addEventListener('click', () => pick(item));
  }
  return { set };
}

export function bindNumber(input: HTMLInputElement, change: (value: number) => void) {
  const root = input.closest<HTMLElement>('[data-number-field]')!;
  const help = root.querySelector<HTMLElement>('.field-hint')!;
  const minus = root.querySelector<HTMLButtonElement>('button[data-number-step="-1"]')!;
  const plus = root.querySelector<HTMLButtonElement>('button[data-number-step="1"]')!;
  const min = Number(input.dataset.numberMin);
  const max = Number(input.dataset.numberMax);
  const step = Number(input.dataset.numberStep);
  const normalHint = help.dataset.numberHint ?? '';
  const invalidHint = `超出范围：请输入 ${min} 到 ${max} 之间的整数。`;
  let value = Number(input.value);

  function parse() {
    const text = input.value.trim();
    const number = Number(text);
    return /^-?\d+$/.test(text) && Number.isSafeInteger(number) && number >= min && number <= max
      ? number
      : null;
  }
  function render() {
    const invalid = parse() === null;
    help.hidden = !invalid && !normalHint;
    help.textContent = invalid ? invalidHint : normalHint;
    help.dataset.tone = invalid ? 'danger' : '';
    if (invalid) input.setAttribute('aria-invalid', 'true');
    else input.removeAttribute('aria-invalid');
    if (help.hidden) input.removeAttribute('aria-describedby');
    else input.setAttribute('aria-describedby', help.id);
    minus.disabled = value <= min;
    plus.disabled = value >= max;
  }
  function set(next: number, report = false) {
    value = next;
    input.value = String(next);
    render();
    if (report) change(value);
  }
  function nudge(direction: number) {
    set(Math.min(max, Math.max(min, (parse() ?? value) + direction * step)), true);
  }

  input.addEventListener('input', () => {
    input.value = input.value.replace(/[^0-9-]/g, '');
    const next = parse();
    if (next !== null) {
      value = next;
      change(value);
    }
    render();
  });
  input.addEventListener('keydown', (event) => {
    if (event.key !== 'ArrowUp' && event.key !== 'ArrowDown') return;
    event.preventDefault();
    nudge(event.key === 'ArrowUp' ? 1 : -1);
  });
  minus.addEventListener('click', () => nudge(-1));
  plus.addEventListener('click', () => nudge(1));
  return { get: () => value, set };
}

export function encodePathComponent(value: string) {
  return encodeURIComponent(value).replace(
    /[!'()*]/g,
    (character) => `%${character.charCodeAt(0).toString(16).toUpperCase()}`,
  );
}

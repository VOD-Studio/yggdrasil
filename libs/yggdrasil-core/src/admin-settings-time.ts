const pad = (value: number) => String(value).padStart(2, '0');
const text = (hour: number, minute: number) => `${pad(hour)}:${pad(minute)}`;

export function displayBackupTime(utc: string) {
  const [hour, minute] = utc.split(':').map(Number);
  const date = new Date();
  date.setUTCHours(hour, minute, 0, 0);
  return text(date.getHours(), date.getMinutes());
}

export function backupTimeUtc(local: string) {
  const [hour, minute] = local.split(':').map(Number);
  const date = new Date();
  date.setHours(hour, minute, 0, 0);
  return text(date.getUTCHours(), date.getUTCMinutes());
}

export function bindBackupTime(
  root: HTMLElement,
  signal: AbortSignal,
  change: (time: string) => void,
) {
  const trigger = root.querySelector<HTMLButtonElement>('.time-picker-trigger')!;
  const caption = root.querySelector<HTMLElement>('.time-picker-value')!;
  const shell = root.querySelector<HTMLTemplateElement>('template')!;
  let hour = 0;
  let minute = 0;
  let scrim: HTMLElement | undefined;
  let panel: HTMLElement | undefined;

  function close(focus: boolean) {
    scrim?.remove();
    panel?.remove();
    scrim = undefined;
    panel = undefined;
    trigger.setAttribute('aria-expanded', 'false');
    if (focus) trigger.focus();
  }

  function render() {
    caption.textContent = text(hour, minute);
    if (!panel) return;
    const columns = panel.querySelectorAll<HTMLElement>('.time-column');
    for (const [index, selected] of [hour, minute].entries()) {
      for (const [position, option] of Array.from(columns[index].children).entries()) {
        (option as HTMLElement).tabIndex = position === selected ? 0 : -1;
        option.setAttribute('aria-selected', String(position === selected));
      }
    }
    panel.querySelector('.time-footer span')!.textContent =
      `UTC ${backupTimeUtc(text(hour, minute))}`;
  }

  function set(value: string) {
    [hour, minute] = value.split(':').map(Number);
    render();
  }

  function pick(column: number, next: number) {
    if (column === 0) hour = (next + 24) % 24;
    else minute = (next + 60) % 60;
    render();
    change(text(hour, minute));
  }

  function open() {
    if (panel) return;
    const fragment = shell.content.cloneNode(true) as DocumentFragment;
    scrim = fragment.querySelector<HTMLElement>('.floating-scrim')!;
    panel = fragment.querySelector<HTMLElement>('.time-panel')!;
    const columns = [...panel.querySelectorAll<HTMLElement>('.time-column')];
    for (const [index, column] of columns.entries()) {
      const length = index === 0 ? 24 : 60;
      for (let number = 0; number < length; number++) {
        const option = document.createElement('button');
        option.type = 'button';
        option.className = 'time-cell';
        option.setAttribute('role', 'option');
        option.textContent = pad(number);
        option.addEventListener('click', () => pick(index, number));
        column.append(option);
      }
      column.addEventListener('keydown', (event) => {
        const delta = event.key === 'ArrowDown' ? 1 : event.key === 'ArrowUp' ? -1 : 0;
        if (!delta) return;
        event.preventDefault();
        pick(index, (index === 0 ? hour : minute) + delta);
      });
    }
    scrim.addEventListener('click', () => close(false));
    panel.querySelector('.time-footer button')!.addEventListener('click', () => close(true));
    root.append(fragment);
    trigger.setAttribute('aria-expanded', 'true');
    render();
    for (const [index, selected] of [hour, minute].entries()) {
      const option = columns[index].children[selected] as HTMLElement;
      option.scrollIntoView({ block: 'center' });
    }
  }

  trigger.addEventListener('click', open, { signal });
  root.addEventListener(
    'keydown',
    (event) => {
      if (panel && event.key === 'Escape') {
        event.preventDefault();
        close(true);
      }
    },
    { signal },
  );
  return { set };
}

export function bindSegmented(
  group: HTMLElement,
  signal: AbortSignal,
  change?: (value: string) => void,
  initialValue?: string,
) {
  const options = [...group.querySelectorAll<HTMLButtonElement>('[data-segmented-value]')];
  const thumb = group.querySelector<HTMLElement>('.segmented-thumb')!;
  const aria = group.getAttribute('role') === 'tablist' ? 'aria-selected' : 'aria-checked';
  let current = Math.max(
    0,
    options.findIndex((option) => option.hasAttribute('data-active')),
  );
  function measure() {
    const option = options[current];
    thumb.style.width = `${option.offsetWidth}px`;
    thumb.style.height = `${option.offsetHeight}px`;
    thumb.style.transform = `translate(${option.offsetLeft}px, ${option.offsetTop}px)`;
    thumb.style.opacity = '1';
    group.dataset.ready = 'true';
  }
  function select(next: number, report = true) {
    if (current === next || next < 0) return;
    current = next;
    for (const [index, option] of options.entries()) {
      option.tabIndex = index === next ? 0 : -1;
      option.setAttribute(aria, String(index === next));
      if (index === next) option.dataset.active = 'true';
      else delete option.dataset.active;
    }
    measure();
    if (report) change?.(options[next].dataset.segmentedValue!);
  }
  group.addEventListener(
    'click',
    (event) => {
      const option = (event.target as HTMLElement).closest<HTMLButtonElement>(
        '[data-segmented-value]',
      );
      if (option) select(options.indexOf(option));
    },
    { signal },
  );
  group.addEventListener(
    'keydown',
    (event) => {
      const next = {
        ArrowLeft: (current + options.length - 1) % options.length,
        ArrowRight: (current + 1) % options.length,
        Home: 0,
        End: options.length - 1,
      }[event.key];
      if (next === undefined) return;
      event.preventDefault();
      select(next);
      options[next].focus();
    },
    { signal },
  );
  const resize = new ResizeObserver(() => measure());
  resize.observe(group);
  signal.addEventListener('abort', () => resize.disconnect(), { once: true });
  const initial = options.findIndex((option) => option.dataset.segmentedValue === initialValue);
  if (initial < 0 || initial === current) measure();
  else select(initial, false);
  return {
    get value() {
      return options[current].dataset.segmentedValue!;
    },
    set(value: string) {
      const next = options.findIndex((option) => option.dataset.segmentedValue === value);
      select(Math.max(next, 0), false);
    },
  };
}

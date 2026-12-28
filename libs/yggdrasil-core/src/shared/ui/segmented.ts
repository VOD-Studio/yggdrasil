export interface SegmentedOptions {
  /** 选项选择器（默认 `[data-segmented-value]`）。 */
  selector?: string;
  /** 提取选项值（默认读取 `data-segmented-value` 或下标）。 */
  readValue?: (option: HTMLElement, index: number) => string;
  /** 选择前守卫；返回 false 阻止切换。 */
  canSelect?: (value: string, option: HTMLElement) => boolean;
  /** 选项被点击或键盘激活时的钩子；返回 true 表示由调用方接管（如链接跳转）。 */
  onActivate?: (option: HTMLElement, value: string, event: Event) => boolean;
  /** 容器指针按下钩子（例如记录主题切换圆形扩散原点）。 */
  onPointerDown?: (event: PointerEvent) => void;
  /** 隐藏（offsetWidth 为 0）时隐藏滑块并清除 data-ready。 */
  hideWhenHidden?: boolean;
}

export interface SegmentedControl {
  readonly value: string;
  readonly index: number;
  set(value: string, report?: boolean): void;
  setIndex(index: number, report?: boolean): void;
  measure(): void;
}

export function bindSegmented(
  group: HTMLElement,
  signal?: AbortSignal,
  change?: (value: string, option: HTMLElement, index: number) => void,
  initialValue?: string,
  optionsConfig: SegmentedOptions = {},
): SegmentedControl {
  const selector = optionsConfig.selector ?? '[data-segmented-value]';
  const readValue =
    optionsConfig.readValue ??
    ((option: HTMLElement, index: number) => option.dataset.segmentedValue ?? String(index));
  const options = [...group.querySelectorAll<HTMLElement>(selector)];
  const thumb = group.querySelector<HTMLElement>('.segmented-thumb')!;
  const aria = group.getAttribute('role') === 'tablist' ? 'aria-selected' : 'aria-checked';
  const listenerOptions = signal ? { signal } : undefined;

  let current = Math.max(
    0,
    options.findIndex((option) => option.hasAttribute('data-active')),
  );

  function measure() {
    const option = options[current];
    if (!option) return;
    if (optionsConfig.hideWhenHidden && !option.offsetWidth) {
      thumb.style.opacity = '0';
      delete group.dataset.ready;
      return;
    }
    thumb.style.width = `${option.offsetWidth}px`;
    thumb.style.height = `${option.offsetHeight}px`;
    thumb.style.transform = `translate(${option.offsetLeft}px, ${option.offsetTop}px)`;
    thumb.style.opacity = '1';
    group.dataset.ready = 'true';
  }

  function applyState(next: number) {
    current = next;
    for (const [index, option] of options.entries()) {
      option.tabIndex = index === next ? 0 : -1;
      option.setAttribute(aria, String(index === next));
      if (index === next) option.dataset.active = 'true';
      else delete option.dataset.active;
    }
    measure();
  }

  function select(next: number, report = true) {
    if (next < 0 || next >= options.length) return;
    const option = options[next];
    const value = readValue(option, next);
    if (report && optionsConfig.canSelect && !optionsConfig.canSelect(value, option)) return;
    if (current === next) return;
    applyState(next);
    if (report) change?.(value, option, next);
  }

  function activate(option: HTMLElement, event: Event) {
    const next = options.indexOf(option);
    if (next < 0) return;
    const value = readValue(option, next);
    if (optionsConfig.canSelect && !optionsConfig.canSelect(value, option)) return;
    if (optionsConfig.onActivate?.(option, value, event)) return;
    select(next, true);
  }

  if (optionsConfig.onPointerDown) {
    group.addEventListener('pointerdown', optionsConfig.onPointerDown, listenerOptions);
  }

  group.addEventListener(
    'click',
    (event) => {
      if (!(event.target instanceof Element)) return;
      const option = event.target.closest<HTMLElement>(selector);
      if (option && group.contains(option)) activate(option, event);
    },
    listenerOptions,
  );

  group.addEventListener(
    'keydown',
    (event) => {
      if (event.isComposing) return;
      if (event.key === ' ' && event.target instanceof HTMLAnchorElement) {
        event.preventDefault();
        activate(event.target, event);
        return;
      }
      const next = {
        ArrowLeft: (current + options.length - 1) % options.length,
        ArrowRight: (current + 1) % options.length,
        Home: 0,
        End: options.length - 1,
      }[event.key];
      if (next === undefined) return;
      const target = options[next];
      if (!target) return;
      const value = readValue(target, next);
      if (optionsConfig.canSelect && !optionsConfig.canSelect(value, target)) return;
      event.preventDefault();
      target.focus();
      activate(target, event);
    },
    listenerOptions,
  );

  const resize = new ResizeObserver(measure);
  resize.observe(group);
  signal?.addEventListener('abort', () => resize.disconnect(), { once: true });

  const initial =
    initialValue !== undefined
      ? options.findIndex((option, index) => readValue(option, index) === initialValue)
      : -1;
  if (initial < 0 || initial === current) applyState(current);
  else applyState(initial);

  return {
    get value() {
      return options[current] ? readValue(options[current], current) : '';
    },
    get index() {
      return current;
    },
    set(value: string, report = false) {
      const next = options.findIndex((option, index) => readValue(option, index) === value);
      if (next < 0) return;
      if (report) select(next, true);
      else applyState(next);
    },
    setIndex(index: number, report = false) {
      if (index < 0 || index >= options.length) return;
      if (report) select(index, true);
      else applyState(index);
    },
    measure,
  };
}

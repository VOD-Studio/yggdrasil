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
  const square = group.closest('.settings-segmented-square') !== null;

  let current = Math.max(
    0,
    options.findIndex((option) => option.hasAttribute('data-active')),
  );
  let initialized = false;
  let slices: { l: HTMLElement; m: HTMLElement; r: HTMLElement } | undefined;
  let lastHeight = -1;
  let lastRadius = -1;
  let lastWidth = -1;
  let lastX = Number.NaN;
  let lastY = Number.NaN;
  let lastMidW = -1;
  let cachedMinW = 0;
  let cachedVariableWidth: boolean | undefined;

  function ensureSlices(): { l: HTMLElement; m: HTMLElement; r: HTMLElement } {
    if (slices) return slices;
    const l = document.createElement('span');
    l.className = 'segmented-thumb-l';
    const m = document.createElement('span');
    m.className = 'segmented-thumb-m';
    const r = document.createElement('span');
    r.className = 'segmented-thumb-r';
    thumb.replaceChildren(l, m, r);
    thumb.dataset.sliced = 'true';
    slices = { l, m, r };
    lastWidth = -1;
    lastX = Number.NaN;
    lastY = Number.NaN;
    lastMidW = -1;
    return slices;
  }

  function clearSlices() {
    if (!slices) return;
    slices = undefined;
    lastHeight = -1;
    lastRadius = -1;
    lastWidth = -1;
    lastX = Number.NaN;
    lastY = Number.NaN;
    lastMidW = -1;
    delete thumb.dataset.sliced;
    thumb.replaceChildren();
  }

  function measure(rescanWidths = true) {
    const option = options[current];
    if (!option) return;
    const w = option.offsetWidth;
    const h = option.offsetHeight;
    const x = option.offsetLeft;
    const y = option.offsetTop;
    if (optionsConfig.hideWhenHidden && !w) {
      if (thumb.style.opacity !== '0') thumb.style.opacity = '0';
      if (group.dataset.ready !== undefined) delete group.dataset.ready;
      cachedVariableWidth = undefined;
      lastX = Number.NaN;
      return;
    }

    // 探测所有选项是否等宽：仅在初次测量或容器尺寸变化时遍历全部选项，点击切换时复用缓存结果。
    if (rescanWidths || cachedVariableWidth === undefined) {
      let minW = w;
      let variableWidth = false;
      for (const item of options) {
        const iw = item.offsetWidth;
        if (iw > 0) {
          if (iw < minW) minW = iw;
          if (Math.abs(iw - w) > 1) variableWidth = true;
        }
      }
      cachedMinW = minW;
      cachedVariableWidth = variableWidth;
    }

    const radius = square ? Math.min(6, Math.floor(h / 2)) : Math.floor(h / 2);

    if (cachedVariableWidth && cachedMinW >= radius * 2 && h > 0) {
      const s = ensureSlices();
      const midW = Math.max(0, w - radius * 2 + 1);
      if (h !== lastHeight || radius !== lastRadius) {
        lastHeight = h;
        lastRadius = radius;
        const rPx = `${radius}px`;
        const hPx = `${h}px`;
        s.l.style.width = rPx;
        s.l.style.height = hPx;
        s.l.style.borderRadius = `${rPx} 0 0 ${rPx}`;
        s.r.style.width = rPx;
        s.r.style.height = hPx;
        s.r.style.borderRadius = `0 ${rPx} ${rPx} 0`;
        s.m.style.height = hPx;
        thumb.style.removeProperty('width');
        thumb.style.removeProperty('height');
        thumb.style.removeProperty('transform');
      }
      if (x !== lastX || y !== lastY || midW !== lastMidW || w !== lastWidth) {
        lastX = x;
        lastY = y;
        lastWidth = w;
        lastMidW = midW;
        s.l.style.transform = `translate3d(${x}px, ${y}px, 0)`;
        s.m.style.transform = `translate3d(${x + radius - 0.5}px, ${y}px, 0) scaleX(${midW})`;
        s.r.style.transform = `translate3d(${x + w - radius}px, ${y}px, 0)`;
      }
    } else {
      clearSlices();
      if (w !== lastWidth) {
        lastWidth = w;
        thumb.style.width = `${w}px`;
      }
      if (h !== lastHeight) {
        lastHeight = h;
        thumb.style.height = `${h}px`;
      }
      if (x !== lastX || y !== lastY) {
        lastX = x;
        lastY = y;
        thumb.style.transform = `translate3d(${x}px, ${y}px, 0)`;
      }
    }
    if (thumb.style.opacity !== '1') thumb.style.opacity = '1';
    if (group.dataset.ready !== 'true') group.dataset.ready = 'true';
  }

  function applyState(next: number) {
    const prev = current;
    current = next;
    if (!initialized) {
      initialized = true;
      for (const [index, option] of options.entries()) {
        option.tabIndex = index === next ? 0 : -1;
        option.setAttribute(aria, String(index === next));
        if (index === next) option.dataset.active = 'true';
        else delete option.dataset.active;
      }
      measure(true);
      return;
    }
    if (prev !== next && options[prev]) {
      options[prev].tabIndex = -1;
      options[prev].setAttribute(aria, 'false');
      delete options[prev].dataset.active;
    }
    if (options[next]) {
      options[next].tabIndex = 0;
      options[next].setAttribute(aria, 'true');
      options[next].dataset.active = 'true';
    }
    measure(false);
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

  const resize = new ResizeObserver(() => measure(true));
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

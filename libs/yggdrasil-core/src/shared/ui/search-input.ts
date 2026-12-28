export interface DebouncedSearchOptions {
  delay?: number;
  /** 是否在按 Enter 时立即触发（默认 true）。 */
  commitOnEnter?: boolean;
  /** 是否在按 Escape 且输入框非空时清空并触发（默认 true）。 */
  clearOnEscape?: boolean;
  /** 按 Escape 清空时是否立即提交（false 则走防抖，默认 true）。 */
  escapeImmediate?: boolean;
  /** 输入变化（含 Escape 清空）时先同步调用的回调。 */
  onInput?: () => void;
}

/** 为搜索输入框绑定防抖提交、回车即刻提交与 Esc 清空。 */
export function bindDebouncedSearch(
  input: HTMLInputElement,
  signal: AbortSignal,
  onCommit: () => void,
  options: DebouncedSearchOptions = {},
) {
  const {
    delay = 300,
    commitOnEnter = true,
    clearOnEscape = true,
    escapeImmediate = true,
    onInput,
  } = options;
  let timer = 0;

  const cancel = () => clearTimeout(timer);
  const commit = () => {
    cancel();
    onCommit();
  };
  const schedule = () => {
    cancel();
    timer = window.setTimeout(commit, delay);
  };

  input.addEventListener(
    'input',
    () => {
      onInput?.();
      schedule();
    },
    { signal },
  );
  if (commitOnEnter || clearOnEscape) {
    input.addEventListener(
      'keydown',
      (event) => {
        if (event.isComposing || event.keyCode === 229) return;
        if (commitOnEnter && event.key === 'Enter') {
          commit();
        } else if (clearOnEscape && event.key === 'Escape' && input.value) {
          event.preventDefault();
          input.value = '';
          onInput?.();
          if (escapeImmediate) commit();
          else schedule();
        }
      },
      { signal },
    );
  }
  signal.addEventListener('abort', cancel, { once: true });
  return { commit, cancel };
}

export interface QuickNoteDraftOptions {
  key: string;
  text: HTMLTextAreaElement;
  tags: HTMLInputElement;
  cacheError: HTMLElement;
  signal: AbortSignal;
  isBusy: () => boolean;
  /** 返回 true 时放行 beforeunload（例如刚保存完准备跳页）。 */
  allowUnload?: () => boolean;
  /** 写入 sessionStorage 时是否同时在 busy 状态保留空值（前台流页如此）。 */
  persistWhileBusy?: boolean;
  /** 读取/恢复/丢弃状态变化后刷新界面。 */
  onChange: () => void;
  /** 触发 Ctrl/Cmd+Enter 快速提交。 */
  onSubmit: () => void;
}

export function parseQuickTags(value: string): string[] {
  return value
    .split(/[,，]/)
    .map((tag) => tag.trim())
    .filter(Boolean);
}

/** 共享快速随记草稿的本地恢复、标签拆分、IME 安全快捷键与离开提示。 */
export function createQuickNoteDraft(options: QuickNoteDraftOptions) {
  const { key, text, tags, cacheError, signal, isBusy, allowUnload, persistWhileBusy, onSubmit } =
    options;
  let recovery = '';
  let composing = false;

  try {
    const stored: unknown = JSON.parse(sessionStorage.getItem(key) ?? 'null');
    if (typeof stored === 'string' && stored !== '') recovery = stored;
  } catch {
    cacheError.hidden = false;
  }

  function flush() {
    if (recovery) return;
    try {
      if (text.value || (persistWhileBusy && isBusy())) {
        sessionStorage.setItem(key, JSON.stringify(text.value));
      } else {
        sessionStorage.removeItem(key);
      }
      cacheError.hidden = true;
    } catch {
      cacheError.hidden = false;
    }
  }

  text.addEventListener(
    'compositionstart',
    () => {
      composing = true;
    },
    { signal },
  );
  text.addEventListener(
    'compositionend',
    () => {
      composing = false;
    },
    { signal },
  );
  text.addEventListener(
    'keydown',
    (event) => {
      if (
        event.key !== 'Enter' ||
        (!event.metaKey && !event.ctrlKey) ||
        composing ||
        event.isComposing ||
        event.keyCode === 229
      )
        return;
      event.preventDefault();
      onSubmit();
    },
    { signal },
  );
  window.addEventListener(
    'beforeunload',
    (event) => {
      flush();
      if (allowUnload?.() || (!text.value && !isBusy())) return;
      event.preventDefault();
      event.returnValue = '';
    },
    { signal },
  );

  return {
    get recovery() {
      return recovery;
    },
    tags: () => parseQuickTags(tags.value),
    flush,
    resolveRecovery(restore: boolean) {
      if (restore) text.value = recovery;
      recovery = '';
      options.onChange();
    },
  };
}

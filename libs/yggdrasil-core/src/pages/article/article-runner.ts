import type { ThemeName } from '@yggdrasil/shared';
import { loadBrowserLibrary } from '../../shared/browser-library';
import { execute, type Phase, type RunOutcome } from '../../shared/reading/runner-transport';

interface Editor {
  getValue(): string;
  setValue(source: string): void;
  setVim(enabled: boolean): Promise<void>;
  setLanguage(language: string): Promise<void>;
  setTheme(theme: ThemeName): void;
  setSchema(schema: { tables: { name: string; columns: string[] }[] }): void;
  destroy(): void;
}

interface Terminal {
  clear(): void;
  setTheme(theme: ThemeName): void;
  writeStdout(text: string): void;
  writeStderr(text: string): void;
  writeAll(stdout: string, stderr: string): void;
  destroy(): void;
}

declare global {
  interface Window {
    __mountNativeRunners(scope: ParentNode): void;
    __disposeNativeRunners(scope: ParentNode): void;
    CodeMirrorEditor: {
      create(
        host: HTMLElement,
        options: {
          value: string;
          language: string;
          theme: ThemeName;
          vim: boolean;
          onChange?(value: string): void;
          onRunShortcut(): void;
          onVimModeChange?(mode: string): void;
        },
      ): Editor;
    };
    XtermTerminal: {
      create(host: HTMLElement, options: { theme: ThemeName; fontSize: number }): Terminal;
    };
  }
}

const vimKey = 'yggdrasil-code-runner-vim';
const phases = {
  queued: { label: '排队中', hint: '并发已满，空出槽位后自动开始' },
  preparing: { label: '准备中', hint: '正在启动容器…' },
  running: { label: '运行中', hint: '' },
} satisfies Record<Phase, { label: string; hint: string }>;

function theme(): ThemeName {
  return document.documentElement.classList.contains('dark') ? 'dark' : 'light';
}

function preferVim() {
  try {
    const saved = localStorage.getItem(vimKey);
    if (saved !== null) return saved === 'true';
  } catch {
    // 浏览器禁用存储时仍可使用键位开关。
  }
  return !matchMedia('(pointer: coarse)').matches;
}

function seconds(ms: number) {
  const value = ms / 1000;
  return `${value.toFixed(value < 1 ? 2 : value < 10 ? 1 : 0)} s`;
}

function finish(outcome: RunOutcome) {
  switch (outcome.kind) {
    case 'success':
      return ['成功', 'neutral', `退出码 0 · ${seconds(outcome.duration)}`, '', false] as const;
    case 'error': {
      const exit = outcome.exitCode === null ? '' : `退出码 ${outcome.exitCode} · `;
      return ['运行错误', 'danger', exit + seconds(outcome.duration), '', false] as const;
    }
    case 'timeout':
      return [
        '超时',
        'warn',
        seconds(outcome.duration),
        '超过时间上限被终止；输出到终止前为止',
        false,
      ] as const;
    case 'memory':
      return [
        '内存超限',
        'warn',
        seconds(outcome.duration),
        '内存超过上限，进程被系统终止',
        false,
      ] as const;
    case 'limited':
      return ['请求过频', 'warn', '', outcome.message, true] as const;
    case 'system':
      return [
        '系统失败',
        'danger',
        '',
        outcome.message || '运行环境出了问题，不是代码的错',
        true,
      ] as const;
    case 'disconnected':
      return ['连接中断', 'danger', '', '输出流断开，结果可能不完整', true] as const;
  }
}

interface RunnerExample {
  stdout: string;
  stderr: string;
  detail: string;
  error: string;
}

export function mountRunner(root: HTMLElement, example?: RunnerExample) {
  const life = new AbortController();
  const signal = life.signal;
  const original = JSON.parse(root.dataset.runnerSource!) as string;
  const language = root.dataset.runnerLanguage!;
  const overrides = JSON.parse(root.dataset.runnerOverrides!) as Record<string, unknown> | null;
  const editorHost = root.querySelector<HTMLElement>('.runner-editor')!;
  const placeholder = root.querySelector<HTMLElement>('.runner-placeholder')!;
  const editorError = root.querySelector<HTMLElement>('[data-runner-editor-error]')!;
  const status = root.querySelector<HTMLElement>('.runner-status')!;
  const runButton = root.querySelector<HTMLButtonElement>('[data-runner-action="run"]')!;
  const runLabel = root.querySelector<HTMLElement>('[data-runner-run-label]')!;
  const runSpinner = runButton.querySelector<HTMLElement>('.btn-spinner')!;
  const vimButton = root.querySelector<HTMLButtonElement>('.runner-vim')!;
  const vimStatus = root.querySelector<HTMLElement>('.runner-vim-status')!;
  const outputTemplate = root.querySelector<HTMLTemplateElement>('[data-runner-output]')!;

  let source = original;
  let editor: Editor | undefined;
  let terminal: Terminal | undefined;
  let preparingEditor: Promise<void> | undefined;
  let output: HTMLElement | undefined;
  let vim = example ? !matchMedia('(pointer: coarse)').matches : preferVim();
  let pendingRun = false;
  let running = false;
  let wroteOutput = false;
  let copyTimer = 0;

  function refreshDirty() {
    for (const node of root.querySelectorAll<HTMLElement>(
      '.runner-dirty, [data-runner-action="revert"]',
    )) {
      node.hidden = source === original;
    }
  }

  function setVimMode(mode = 'normal') {
    const modes: Record<string, [string, string]> = {
      insert: ['INSERT', 'Esc 回到普通模式 · ⌘↵ 运行'],
      visual: ['VISUAL', 'y 复制选区 · Esc 取消'],
      replace: ['REPLACE', 'Esc 回到普通模式'],
    };
    const [label, hint] = modes[mode] ?? ['NORMAL', 'i 插入 · v 选择 · ⌘↵ 运行'];
    vimStatus.dataset.mode = label;
    vimStatus.querySelector('.runner-vim-mode')!.textContent = `-- ${label} --`;
    vimStatus.querySelector('.runner-vim-hint')!.textContent = hint;
  }

  function renderVim() {
    vimStatus.hidden = !vim;
    vimButton.setAttribute('aria-pressed', String(vim));
    root.querySelector('[data-runner-vim-label]')!.textContent = vim
      ? '关闭 Vim 键位'
      : '开启 Vim 键位';
    if (!vim) setVimMode();
  }

  function busy(value: boolean) {
    runButton.disabled = value;
    if (value) runButton.setAttribute('aria-busy', 'true');
    else runButton.removeAttribute('aria-busy');
    runSpinner.hidden = !value;
  }

  function showError(element: HTMLElement, message: string, action: string) {
    element.querySelector('[data-runner-error-text]')!.textContent = message;
    element.querySelector('button')!.textContent = action;
    element.hidden = false;
  }

  async function createEditor() {
    editorError.hidden = true;
    if (pendingRun) busy(true);
    try {
      await (window.__loadBrowserLibrary ?? loadBrowserLibrary)('codemirror');
    } catch {
      showError(editorError, '加载失败，请检查网络后重试。', '重新加载');
      busy(false);
      return;
    }
    if (signal.aborted) return;
    try {
      editor = window.CodeMirrorEditor.create(editorHost, {
        value: source,
        language,
        theme: theme(),
        vim,
        onChange(value) {
          source = value;
          refreshDirty();
        },
        onRunShortcut: requestRun,
        onVimModeChange: setVimMode,
      });
      placeholder.remove();
    } catch {
      showError(editorError, '编辑器初始化失败。', '重试');
      busy(false);
      return;
    }
    if (pendingRun || example) void run();
  }

  function activate() {
    if (editor || preparingEditor || signal.aborted) return;
    preparingEditor = createEditor().finally(() => {
      preparingEditor = undefined;
    });
  }

  function requestRun() {
    if (running || signal.aborted) return;
    pendingRun = true;
    if (editor) void run();
    else {
      busy(true);
      activate();
    }
  }

  function displayPhase(phase: Phase) {
    const state = phases[phase];
    status.textContent = state.label;
    status.classList.add('is-live');
    root.dataset.tone = 'neutral';
    const skeleton = output!.querySelector<HTMLElement>('.runner-terminal-skeleton')!;
    const hint = skeleton.querySelector<HTMLElement>('.runner-terminal-hint')!;
    skeleton.hidden = wroteOutput;
    hint.hidden = !state.hint;
    hint.textContent = state.hint;
  }

  function showOutput() {
    if (output) return output;
    output = outputTemplate.content.firstElementChild!.cloneNode(true) as HTMLElement;
    outputTemplate.before(output);
    if (example) {
      output.querySelector('[data-runner-output-label]')!.textContent = '输出示例';
      output.querySelector('[data-runner-meta]')!.textContent = example.detail;
      const clear = document.createElement('button');
      clear.type = 'button';
      clear.textContent = '清空';
      clear.addEventListener(
        'click',
        () => {
          terminal?.clear();
          status.textContent = '未运行';
          root.dataset.tone = 'neutral';
          output!.querySelector('[data-runner-meta]')!.textContent = '';
          output!.querySelector<HTMLElement>('.runner-note')!.hidden = true;
        },
        { signal },
      );
      output.querySelector('.runner-output-meta')!.append(clear);
    }
    return output;
  }

  async function run() {
    if (running || !editor || signal.aborted) return;
    pendingRun = false;
    running = true;
    busy(true);
    output = showOutput();
    const terminalError = output.querySelector<HTMLElement>('[data-runner-terminal-error]')!;
    const skeleton = output.querySelector<HTMLElement>('.runner-terminal-skeleton')!;
    const meta = output.querySelector<HTMLElement>('[data-runner-meta]')!;
    const note = output.querySelector<HTMLElement>('.runner-note')!;
    const requestSource = editor.getValue();
    output.querySelector('[data-runner-output-label]')!.textContent = example
      ? '输出示例'
      : requestSource === original
        ? '输出'
        : '输出 · 修改后的代码';
    terminalError.hidden = true;
    note.hidden = true;
    meta.textContent = '';
    wroteOutput = false;
    if (!example) displayPhase('preparing');
    if (!terminal) {
      try {
        await (window.__loadBrowserLibrary ?? loadBrowserLibrary)('xterm');
      } catch {
        showError(terminalError, '加载失败，请检查网络后重试。', '重新加载');
        running = false;
        return;
      }
      if (signal.aborted) return;
      try {
        terminal = window.XtermTerminal.create(
          output.querySelector<HTMLElement>('.runner-terminal')!,
          {
            theme: theme(),
            fontSize: 13,
          },
        );
      } catch {
        showError(terminalError, '终端初始化失败。', '重试');
        running = false;
        return;
      }
    }
    terminal.clear();
    if (example) {
      terminal.writeAll(example.stdout, example.stderr);
      status.classList.remove('is-live');
      status.textContent = '示例';
      root.dataset.tone = example.error ? 'danger' : 'neutral';
      meta.textContent = example.detail;
      note.querySelector('[data-runner-note]')!.textContent = example.error;
      note.querySelector('button')!.hidden = true;
      note.hidden = !example.error;
      skeleton.hidden = true;
      running = false;
      busy(false);
      return;
    }
    const outcome = await execute(
      { language, source: requestSource, overrides },
      {
        phase: displayPhase,
        output(channel, text) {
          if (channel === 'stdout') terminal?.writeStdout(text);
          else terminal?.writeStderr(text);
          wroteOutput = true;
        },
        result(stdout, stderr) {
          terminal?.writeAll(stdout, stderr);
          wroteOutput = true;
        },
      },
      signal,
    );
    if (signal.aborted || !outcome) return;
    const [label, tone, detail, description, retry] = finish(outcome);
    status.classList.remove('is-live');
    status.textContent = label;
    root.dataset.tone = tone;
    meta.textContent = detail;
    note.querySelector('[data-runner-note]')!.textContent = description;
    note.querySelector('button')!.hidden = !retry;
    note.hidden = !description;
    skeleton.hidden = true;
    runLabel.textContent = '再次运行';
    running = false;
    busy(false);
  }

  const copyButton = root.querySelector<HTMLButtonElement>(
    'button.btn[data-runner-action="copy"]',
  )!;
  const copyIcon = copyButton.firstElementChild!.cloneNode(true);
  const copiedIcon = root.querySelector<HTMLTemplateElement>('[data-runner-copied-icon]')!;
  function copyState(result?: boolean) {
    const label = result === undefined ? '复制代码' : result ? '已复制' : '复制失败';
    copyButton.setAttribute('aria-label', label);
    copyButton.replaceChildren(
      result ? copiedIcon.content.cloneNode(true) : copyIcon.cloneNode(true),
    );
    for (const text of root.querySelectorAll('[data-runner-copy-label]')) text.textContent = label;
  }

  function closeMenu(focus: boolean) {
    menu.hidden = true;
    scrim.hidden = true;
    menuButton.setAttribute('aria-expanded', 'false');
    menuButton.removeAttribute('aria-controls');
    if (focus) menuButton.focus();
  }

  const menuButton = root.querySelector<HTMLButtonElement>('[data-runner-menu]')!;
  const menu = root.querySelector<HTMLElement>('.menu')!;
  const scrim = root.querySelector<HTMLElement>('[data-runner-menu-scrim]')!;
  const items = () => [...menu.querySelectorAll<HTMLButtonElement>('button:not([hidden])')];
  function openMenu(first: boolean) {
    const rect = menuButton.getBoundingClientRect();
    const above =
      document.documentElement.clientHeight - rect.bottom < items().length * 38 + 18 &&
      rect.top > document.documentElement.clientHeight - rect.bottom;
    menu.dataset.placement = above ? 'top' : 'bottom';
    menu.style.top = above ? '' : `${rect.bottom + 6}px`;
    menu.style.bottom = above ? `${document.documentElement.clientHeight - rect.top + 6}px` : '';
    menu.style.right = `${document.documentElement.clientWidth - rect.right}px`;
    menu.hidden = false;
    scrim.hidden = false;
    menuButton.setAttribute('aria-expanded', 'true');
    menuButton.setAttribute('aria-controls', menu.id);
    const options = items();
    (first ? options[0] : options[options.length - 1])?.focus();
  }

  menuButton.addEventListener('click', () => (menu.hidden ? openMenu(true) : closeMenu(false)), {
    signal,
  });
  menuButton.addEventListener(
    'keydown',
    (event) => {
      if (menu.hidden && (event.key === 'ArrowDown' || event.key === 'ArrowUp')) {
        event.preventDefault();
        openMenu(event.key === 'ArrowDown');
      }
    },
    { signal },
  );
  menu.addEventListener(
    'keydown',
    (event) => {
      if (event.key === 'Escape' || event.key === 'Tab') {
        if (event.key === 'Escape') event.preventDefault();
        closeMenu(event.key === 'Escape');
        return;
      }
      const options = items();
      const index = options.indexOf(document.activeElement as HTMLButtonElement);
      const targets: Record<string, number> = {
        ArrowDown: (index + 1) % options.length,
        ArrowUp: (index + options.length - 1) % options.length,
        Home: 0,
        End: options.length - 1,
      };
      const next = targets[event.key];
      if (next === undefined) return;
      event.preventDefault();
      options[next]?.focus();
    },
    { signal },
  );
  scrim.addEventListener('click', () => closeMenu(false), { signal });
  scrim.addEventListener('wheel', () => closeMenu(false), { signal });

  root.addEventListener(
    'click',
    async (event) => {
      if (!(event.target instanceof Element)) return;
      const action =
        event.target.closest<HTMLElement>('[data-runner-action]')?.dataset.runnerAction;
      if (action && !menu.hidden) closeMenu(true);
      if (action === 'run' || action === 'terminal-retry') requestRun();
      else if (action === 'editor-retry' || event.target.closest('.runner-placeholder')) activate();
      else if (action === 'revert') {
        source = original;
        editor?.setValue(original);
        refreshDirty();
      } else if (action === 'vim') {
        vim = !vim;
        if (!example) {
          try {
            localStorage.setItem(vimKey, String(vim));
          } catch {
            /* 当前实例仍生效。 */
          }
        }
        void editor?.setVim(vim);
        renderVim();
      } else if (action === 'copy') {
        clearTimeout(copyTimer);
        try {
          await navigator.clipboard.writeText(source);
          copyState(true);
        } catch {
          copyState(false);
        }
        copyTimer = window.setTimeout(copyState, 2000);
      }
    },
    { signal },
  );

  renderVim();
  if (example) {
    status.textContent = '示例';
    showOutput();
  }
  const observer = new IntersectionObserver(
    (entries) => {
      if (!entries.some((entry) => entry.isIntersecting)) return;
      observer.disconnect();
      activate();
    },
    { rootMargin: example ? '0px' : '0px 0px 100% 0px' },
  );
  observer.observe(editorHost);

  return () => {
    life.abort();
    observer.disconnect();
    clearTimeout(copyTimer);
    editor?.destroy();
    terminal?.destroy();
  };
}

const mounted = new WeakMap<HTMLElement, () => void>();
const runners = (scope: ParentNode) =>
  scope.querySelectorAll<HTMLElement>('[data-runner-language]:not([data-runner-example])');
window.__mountNativeRunners = (scope) => {
  for (const runner of runners(scope)) {
    if (!mounted.has(runner)) mounted.set(runner, mountRunner(runner));
  }
};
window.__disposeNativeRunners = (scope) => {
  for (const runner of runners(scope)) {
    mounted.get(runner)?.();
    mounted.delete(runner);
  }
};
window.__mountNativeRunners(document);
window.addEventListener('pagehide', (event) => {
  if (!event.persisted) window.__disposeNativeRunners(document);
});

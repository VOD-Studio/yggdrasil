import { assetUrl, type ThemeName } from '@yggdrasil/shared';
import { type BrowserLibrary, loadBrowserLibrary } from '../../shared/browser-library';
import { initPostContent } from '../../shared/reading/post-content';

const markdown =
  '# 一页正在生长的笔记\n\n选中这句话，可以试试加粗或链接。\n\n- 编辑正文\n- 切换 Markdown 源码\n\n> 图鉴里的修改只留在本页。';
const sources: Record<string, string> = {
  python: "def greet(name):\n    return f'你好，{name}'\n\nprint(greet('Yggdrasil'))\n",
  rust: 'fn main() {\n    println!("让想法生根");\n}\n',
  sql: 'SELECT title, published_at\nFROM posts\nORDER BY published_at DESC\nLIMIT 3;\n',
};
const output = [
  '\x1b[32m✓\x1b[0m 正在整理文章样例…\n',
  '已读取 3 个本地条目\n',
  '提示：这只是固定输出示例。\n',
  '这是一段较长的输出，用于观察终端在窄屏下如何换行和滚动：Yggdrasil showcase terminal preview output line.\n',
];
const dependencies: Record<string, [BrowserLibrary, string, string]> = {
  'tiptap-editor': ['tiptap', '编辑器库加载中…', '编辑器初始化失败'],
  'code-mirror-editor': ['codemirror', '代码编辑器库加载中…', '代码编辑器初始化失败'],
  'xterm-terminal': ['xterm', '终端库加载中…', '终端初始化失败'],
};

const theme = (): ThemeName =>
  document.documentElement.classList.contains('dark') ? 'dark' : 'light';
function followTheme(update: (value: ThemeName) => void, signal: AbortSignal) {
  const observer = new MutationObserver(() => update(theme()));
  observer.observe(document.documentElement, { attributes: true, attributeFilter: ['class'] });
  signal.addEventListener('abort', () => observer.disconnect(), { once: true });
}

export function bindBrowserPreview(
  root: HTMLElement,
  slug: string,
  detail: boolean,
  signal: AbortSignal,
) {
  const configuration = dependencies[slug];
  const scope = root.querySelector<HTMLElement>('.showcase-browser-preview');
  const markup = root.querySelector<HTMLTemplateElement>('[data-preview-fixture="browser"]');
  if (!configuration || !scope || !markup) return;
  const [library, loading, initializationError] = configuration;
  let cleanup: (() => void) | undefined;

  async function load() {
    const text = document.createElement('div');
    text.className = 'showcase-browser-placeholder';
    text.textContent = loading;
    scope!.replaceChildren(text);
    try {
      await loadBrowserLibrary(library);
    } catch {
      if (signal.aborted) return;
      showError('library-load-failure', '加载失败，请检查网络后重试。', '重新加载');
      return;
    }
    if (signal.aborted) return;
    scope!.replaceChildren(markup!.content.cloneNode(true));
    const host = scope!.querySelector<HTMLElement>('.showcase-browser-host')!;
    if (!detail) {
      scope!
        .querySelector('.showcase-browser-toolbar :is(small,label,.showcase-browser-actions)')
        ?.remove();
      for (const note of scope!.querySelectorAll('.showcase-browser-note')) note.remove();
    }
    try {
      if (library === 'tiptap') {
        let edited = false;
        const editor = window.TiptapEditor.create(host, {
          placeholder: '在这里写一小段内容…',
          onUpdate() {
            if (!detail || edited || signal.aborted) return;
            edited = true;
            const note = document.createElement('p');
            note.className = 'showcase-browser-note';
            note.textContent = '内容已在本地修改；可用编辑器右上角按钮切换 Markdown 源码。';
            scope!.append(note);
          },
          onReady() {},
          onUploadEvent() {},
          onPickFromLibrary() {},
          async onImageUpload() {
            throw new Error('图鉴不会上传图片。');
          },
          async onRenderMermaid() {
            throw new Error('图鉴只保留本地修改。');
          },
          onRunCode: async () => '输出示例：图鉴不会执行代码。',
        });
        cleanup = () => editor.destroy();
        await editor.setMarkdown(markdown);
      } else if (library === 'codemirror') {
        let shortcut = false;
        const editor = window.CodeMirrorEditor.create(host, {
          value: sources.python,
          language: 'python',
          theme: theme(),
          vim: false,
          onRunShortcut() {
            if (!detail || shortcut) return;
            shortcut = true;
            const note = document.createElement('p');
            note.className = 'showcase-browser-note';
            note.setAttribute('role', 'status');
            note.textContent = 'Ctrl/Cmd+Enter 在图鉴中不会执行代码。';
            scope!.append(note);
          },
        });
        followTheme((theme) => editor.setTheme(theme), signal);
        cleanup = () => editor.destroy();
        const choice = scope!.querySelector<HTMLSelectElement>('select');
        choice?.addEventListener(
          'change',
          () => {
            const language = choice.value;
            scope!.querySelector('.showcase-browser-toolbar > span')!.textContent =
              `CodeMirror · ${language}`;
            void editor.setLanguage(language);
            editor.setValue(sources[language] ?? sources.python);
          },
          { signal },
        );
      } else {
        const terminal = window.XtermTerminal.create(host, {
          theme: theme(),
          fontSize: detail ? 13 : 11,
        });
        cleanup = () => terminal.destroy();
        followTheme((theme) => terminal.setTheme(theme), signal);
        terminal.writeAll(output[0] + output[1] + output[3], output[2]);
        if (detail) bindTerminal(scope!, terminal, signal);
      }
    } catch {
      cleanup?.();
      cleanup = undefined;
      if (!signal.aborted) showError('showcase-browser-error', initializationError, '重试');
    }
  }

  function showError(className: string, message: string, retryText: string) {
    const error = document.createElement('div');
    error.className = className;
    error.setAttribute('role', 'alert');
    const text = document.createElement('span');
    text.textContent = message;
    const retry = document.createElement('button');
    retry.type = 'button';
    retry.textContent = retryText;
    retry.addEventListener('click', () => void load(), { signal, once: true });
    error.append(text, retry);
    scope!.append(error);
    scope!.querySelector('.showcase-browser-placeholder')?.remove();
  }

  signal.addEventListener('abort', () => cleanup?.(), { once: true });
  if (detail) void load();
  else {
    const observer = new IntersectionObserver((entries) => {
      if (!entries.some((entry) => entry.isIntersecting)) return;
      observer.disconnect();
      void load();
    });
    observer.observe(scope);
    signal.addEventListener('abort', () => observer.disconnect(), { once: true });
  }
}

function bindTerminal(
  scope: HTMLElement,
  terminal: ReturnType<Window['XtermTerminal']['create']>,
  signal: AbortSignal,
) {
  const [play, pause, clear] = [
    ...scope.querySelectorAll<HTMLButtonElement>('.showcase-browser-actions button'),
  ];
  const status = scope.querySelector<HTMLElement>('.showcase-browser-note')!;
  let timer = 0;
  function show(value: string) {
    status.textContent = `${value}。固定数据，与编辑的代码无关。`;
  }
  play.addEventListener(
    'click',
    () => {
      terminal.clear();
      clearTimeout(timer);
      show('播放中');
      let index = 0;
      function line() {
        if (index === output.length) {
          show('播放完成，可重放');
          return;
        }
        if (index === 2) terminal.writeStderr(output[index]);
        else terminal.writeStdout(output[index]);
        index++;
        timer = window.setTimeout(line, 330);
      }
      line();
    },
    { signal },
  );
  pause.addEventListener(
    'click',
    () => {
      clearTimeout(timer);
      show('已暂停');
    },
    { signal },
  );
  clear.addEventListener(
    'click',
    () => {
      clearTimeout(timer);
      terminal.clear();
      show('已清屏');
    },
    { signal },
  );
  signal.addEventListener('abort', () => clearTimeout(timer), { once: true });
}

let lightbox: Promise<void> | undefined;
let nextOwner = 0;
function prepareLightbox() {
  if (Reflect.get(window, '__initLightbox')) return Promise.resolve();
  lightbox ??= new Promise<void>((resolve, reject) => {
    const css = document.createElement('link');
    css.rel = 'stylesheet';
    css.href = assetUrl('/lightbox/lightbox.css');
    const script = document.createElement('script');
    script.src = assetUrl('/lightbox/lightbox.js');
    script.onload = () => resolve();
    script.onerror = () => {
      css.remove();
      script.remove();
      reject();
      lightbox = undefined;
    };
    document.head.append(css, script);
  });
  return lightbox;
}

export function bindShowcaseLightbox(selector: string, owner: HTMLElement, signal: AbortSignal) {
  owner.dataset.previewOwner ??= `showcase-${++nextOwner}`;
  const selectorId = owner.dataset.previewOwner;
  const fullSelector = `[data-preview-owner="${selectorId}"] ${selector}`;
  if (selector === '.post-content') initPostContent(fullSelector);
  void prepareLightbox().then(
    () => {
      if (!signal.aborted) window.__initLightbox?.(fullSelector);
    },
    () => {},
  );
  signal.addEventListener('abort', () => closeShowcaseLightbox(owner), { once: true });
  window.addEventListener('pagehide', () => closeShowcaseLightbox(owner), { signal });
}

export function closeShowcaseLightbox(owner: HTMLElement) {
  for (const preview of owner.querySelectorAll<HTMLElement>('[data-showcase-lightbox-owner]')) {
    window.__closeLightboxFor?.(preview.dataset.showcaseLightboxOwner!);
  }
}

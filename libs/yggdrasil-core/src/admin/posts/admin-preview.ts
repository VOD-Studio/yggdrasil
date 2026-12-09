import { assetUrl } from '@yggdrasil/shared';
import { loadBrowserLibrary } from '../../shared/browser-library';
import { showNoteToast } from '../../shared/editor/notes-editor-settings';
import { notesRpc } from '../../shared/editor/notes-editor-state';
import { editorFailure } from '../../shared/editor/notes-editor-transport';

window.__loadBrowserLibrary = loadBrowserLibrary;

const life = new AbortController();
const { signal } = life;
let root = document.querySelector<HTMLElement>('[data-preview-source]');
let width = 'desktop';
let observer: ResizeObserver | undefined;
let publishing = false;

function enableStyles(scope: HTMLElement) {
  const styles = [
    ['.md-content pre code', '/highlight.css'],
    ['.katex', '/katex/katex.min.css'],
  ] as const;
  for (const [selector, path] of styles) {
    if (!scope.querySelector(selector) || document.querySelector(`link[href^="${path}"]`)) continue;
    const link = document.createElement('link');
    link.rel = 'stylesheet';
    link.href = assetUrl(path);
    document.head.append(link);
  }
}

function enhance(scope: HTMLElement) {
  enableStyles(scope);
  window.__initPostContent?.('article.post-single .post-content');
  window.__initTocSidebar?.();
  if (scope.querySelector('.runner[data-runner-source]')) {
    if (window.__mountNativeRunners) window.__mountNativeRunners(scope);
    else {
      const script = document.createElement('script');
      script.src = assetUrl('/yggdrasil-core/yggdrasil-article-runner.js');
      document.head.append(script);
    }
  }
}

function configure(scope: HTMLElement) {
  observer?.disconnect();
  const track = scope.querySelector<HTMLElement>('.preview-viewport-switch .segmented')!;
  const thumb = track.querySelector<HTMLElement>('.segmented-thumb')!;
  const choices = [...track.querySelectorAll<HTMLButtonElement>('[data-preview-width]')!];
  const current = () =>
    Math.max(
      0,
      choices.findIndex((choice) => choice.dataset.previewWidth === width),
    );
  const measure = () => {
    const button = choices[current()];
    thumb.style.transform = `translate(${button.offsetLeft}px, ${button.offsetTop}px)`;
    thumb.style.width = `${button.offsetWidth}px`;
    thumb.style.height = `${button.offsetHeight}px`;
    thumb.style.opacity = '1';
    track.dataset.ready = 'true';
  };
  function select(index: number) {
    width = choices[index].dataset.previewWidth!;
    scope.dataset.width = width;
    for (const [i, choice] of choices.entries()) {
      choice.tabIndex = i === index ? 0 : -1;
      choice.setAttribute('aria-checked', String(i === index));
      if (i === index) choice.dataset.active = 'true';
      else delete choice.dataset.active;
    }
    measure();
  }
  for (const [index, choice] of choices.entries())
    choice.addEventListener('click', () => select(index));
  track.addEventListener('keydown', (event) => {
    const last = choices.length - 1;
    const next =
      event.key === 'Home'
        ? 0
        : event.key === 'End'
          ? last
          : event.key === 'ArrowLeft'
            ? (current() + last) % choices.length
            : event.key === 'ArrowRight'
              ? (current() + 1) % choices.length
              : -1;
    if (next < 0) return;
    event.preventDefault();
    select(next);
    choices[next].focus();
  });
  observer = new ResizeObserver(measure);
  observer.observe(track);
  select(current());
}

function replace(scope: HTMLElement, next: HTMLElement) {
  if (signal.aborted || root !== scope) return;
  window.__disposeNativeRunners?.(scope);
  window.__disposeTocSidebar?.();
  scope.replaceWith(next);
  if (next.hasAttribute('data-preview-source')) {
    root = next;
    configure(next);
    enhance(next);
  } else {
    root = null;
    observer?.disconnect();
  }
}

async function refresh(scope: HTMLElement) {
  const result = await fetch(scope.dataset.previewSource!, { signal });
  if (!result.ok || result.redirected) throw new Error('文章预览加载失败');
  const page = document.createElement('template');
  page.innerHTML = await result.text();
  const next = page.content.querySelector<HTMLElement>(
    '[data-preview-source], [data-preview-missing]',
  );
  if (!next) throw new Error('文章预览响应无效');
  replace(scope, next);
}

async function publish(button: HTMLButtonElement) {
  if (!root || publishing) return;
  publishing = true;
  button.disabled = true;
  button.textContent = '发布中…';
  const scope = root;
  try {
    const result = await notesRpc<{ done: number }>(
      'batch_posts',
      { post_ids: [Number(scope.dataset.previewId)], action: 'Publish' },
      signal,
    );
    if (result.done !== 1) {
      showNoteToast('发布失败，请回到编辑页检查后重试', 'danger');
      return;
    }
    showNoteToast('已发布');
    await refresh(scope).catch(() => {
      const fallback = document.querySelector<HTMLTemplateElement>('[data-preview-failed]')!;
      replace(scope, fallback.content.firstElementChild!.cloneNode(true) as HTMLElement);
    });
  } catch (error) {
    if (!signal.aborted) showNoteToast(editorFailure('发布失败', error), 'danger');
  } finally {
    publishing = false;
    if (button.isConnected) {
      button.disabled = false;
      button.textContent = '发布';
    }
  }
}

document.addEventListener(
  'click',
  (event) => {
    if (!(event.target instanceof Element)) return;
    const button = event.target.closest<HTMLButtonElement>('button');
    if (!button || button.disabled) return;
    if (button.hasAttribute('data-preview-exit')) location.assign('/admin/posts');
    if (button.hasAttribute('data-preview-publish')) void publish(button);
  },
  { signal },
);

window.addEventListener(
  'pagehide',
  (event) => {
    if (root) window.__disposeNativeRunners?.(root);
    window.__disposeTocSidebar?.();
    if (!event.persisted) {
      observer?.disconnect();
      life.abort();
    }
  },
  { signal },
);
window.addEventListener(
  'pageshow',
  (event) => {
    if (event.persisted && root) enhance(root);
  },
  { signal },
);

if (root) configure(root);

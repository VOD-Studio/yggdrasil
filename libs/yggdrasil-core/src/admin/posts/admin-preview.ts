import { loadBrowserLibrary } from '../../shared/browser-library';
import { notesRpc } from '../../shared/editor/notes-editor-state';
import { editorFailure } from '../../shared/editor/notes-editor-transport';
import { fetchHtmlFragment } from '../../shared/net/fragment';
import { ensureStyle, loadScript } from '../../shared/ui/runtime-assets';
import { bindSegmented } from '../../shared/ui/segmented';
import { showToast as showNoteToast } from '../../shared/ui/toast';

window.__loadBrowserLibrary = loadBrowserLibrary;

const life = new AbortController();
const { signal } = life;
let root = document.querySelector<HTMLElement>('[data-preview-source]');
let width = 'desktop';
let viewportControls: AbortController | undefined;
let publishing = false;

function enhance(scope: HTMLElement) {
  if (scope.querySelector('.md-content pre code')) void ensureStyle('/highlight.css');
  if (scope.querySelector('.katex')) void ensureStyle('/katex/katex.min.css');
  window.__initPostContent?.('article.post-single .post-content');
  window.__initTocSidebar?.();
  if (scope.querySelector('.runner[data-runner-source]')) {
    void ensureStyle('/runner.css', true)
      .then(() =>
        loadScript('/yggdrasil-core/yggdrasil-article-runner.js', () =>
          Boolean(window.__mountNativeRunners),
        ),
      )
      .then(() => {
        if (scope.isConnected) window.__mountNativeRunners?.(scope);
      })
      .catch(() => {});
  }
}

function configure(scope: HTMLElement) {
  const track = scope.querySelector<HTMLElement>('.preview-viewport-switch .segmented')!;
  viewportControls = new AbortController();
  scope.dataset.width = width;
  bindSegmented(
    track,
    viewportControls.signal,
    (value) => {
      width = value;
      scope.dataset.width = value;
    },
    width,
  );
}

function replace(scope: HTMLElement, next: HTMLElement) {
  if (signal.aborted || root !== scope) return;
  viewportControls?.abort();
  viewportControls = undefined;
  window.__disposeNativeRunners?.(scope);
  window.__disposeTocSidebar?.();
  scope.replaceWith(next);
  if (next.hasAttribute('data-preview-source')) {
    root = next;
    configure(next);
    enhance(next);
  } else {
    root = null;
  }
}

async function refresh(scope: HTMLElement) {
  const next = await fetchHtmlFragment(
    scope.dataset.previewSource!,
    '[data-preview-source], [data-preview-missing]',
    { signal, errorMessage: '文章预览加载失败' },
  );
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
      viewportControls?.abort();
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

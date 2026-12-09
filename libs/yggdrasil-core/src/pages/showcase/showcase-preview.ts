import { bindSqlRows } from '../../admin/system/admin-system-sql';
import { showNoteToast } from '../../shared/editor/notes-editor-settings';
import { disposeTocSidebar, initTocSidebar } from '../../shared/reading/toc-sidebar';
import { mountRunner } from '../article/article-runner';
import { bindShowcasePicker, bindShowcaseUpload } from './showcase-assets';
import {
  bindBrowserPreview,
  bindShowcaseLightbox,
  closeShowcaseLightbox,
} from './showcase-browser';
import { bindShowcaseComments } from './showcase-comments';
import { bindDemoTabs, bindShowcaseControls, type Fixture } from './showcase-controls';
import { bindShowcaseOverlay } from './showcase-overlays';

const overlays = [
  'popover',
  'modal-shell',
  'confirm-dialog',
  'side-sheet',
  'bottom-sheet',
  'admin-palette',
  'search-palette',
  'menu',
];

export function bindShowcasePreview(
  root: HTMLElement,
  slug: string,
  detail: boolean,
  signal: AbortSignal,
  resetting = false,
) {
  const content = root.querySelector<HTMLElement>('.showcase-preview-instance') ?? root;
  const fixture: Fixture = (key) =>
    root
      .querySelector<HTMLTemplateElement>(`[data-preview-fixture="${key}"]`)
      ?.content.cloneNode(true) as DocumentFragment | undefined;

  if (slug === 'tiptap-editor' || slug === 'code-mirror-editor' || slug === 'xterm-terminal') {
    bindBrowserPreview(root, slug, detail, signal);
  } else if (slug === 'lightbox') {
    bindShowcaseLightbox('.showcase-browser-lightbox-grid', content, signal);
  } else if (slug === 'post-cover') {
    bindShowcaseLightbox('.entry-cover', content, signal);
  } else if (slug === 'user-avatar') {
    for (const image of content.querySelectorAll<HTMLImageElement>('img.avatar-image')) {
      const replace = () => {
        const icon = document.querySelector<HTMLTemplateElement>('[data-showcase-avatar]')!;
        const placeholder = icon.content.firstElementChild!.cloneNode(true) as HTMLElement;
        for (const name of image.classList) {
          if (name !== 'avatar-image') placeholder.classList.add(name);
        }
        placeholder.setAttribute('aria-label', image.alt);
        image.replaceWith(placeholder);
      };
      if (image.complete && !image.naturalWidth) replace();
      else image.addEventListener('error', replace, { signal, once: true });
    }
  } else if (slug === 'post-content' || slug === 'post-toc') {
    bindShowcaseLightbox('.post-content', content, signal);
    if (slug === 'post-content') bindArticleSample(content, fixture, signal);
    else {
      const suffix = detail ? 'detail' : 'card';
      const nav = `#showcase-post-toc-nav-${suffix}`;
      initTocSidebar(
        nav,
        `#showcase-post-toc-content-${suffix}`,
        `#showcase-post-toc-scroll-${suffix}`,
      );
      signal.addEventListener('abort', () => disposeTocSidebar(nav), { once: true });
    }
  } else if (slug === 'post-footer') {
    content.addEventListener(
      'click',
      (event) => {
        if ((event.target as HTMLElement).closest('a')) event.preventDefault();
      },
      { capture: true, signal },
    );
  } else if (slug === 'code-runner') {
    bindRunner(content, fixture, detail, signal);
  } else if (slug === 'sql-result-table') {
    bindSqlDemo(content, fixture, detail, signal);
  } else if (slug === 'asset-picker-modal') {
    bindShowcasePicker(content, fixture, signal);
  } else if (slug === 'asset-upload-modal') {
    bindShowcaseUpload(content, fixture, signal);
  } else if (slug.startsWith('comment-')) {
    const stub = content.querySelector<HTMLElement>('.showcase-comment-loading');
    if (!stub) bindShowcaseComments(root, slug, detail, fixture, signal);
    else {
      const observer = new IntersectionObserver((entries) => {
        if (!entries.some((entry) => entry.isIntersecting)) return;
        observer.disconnect();
        const ready = fixture('card-ready');
        if (!ready || signal.aborted) return;
        stub.replaceWith(ready);
        bindShowcaseComments(root, slug, detail, fixture, signal);
      });
      observer.observe(stub);
      signal.addEventListener('abort', () => observer.disconnect(), { once: true });
    }
  } else if (overlays.includes(slug)) {
    bindShowcaseOverlay(content, slug, fixture, signal);
  } else if (slug === 'toast') {
    content.addEventListener(
      'click',
      (event) => {
        const label = (event.target as HTMLElement).closest('button')?.textContent?.trim();
        if (label === '成功') showNoteToast('设置已保存', 'success');
        else if (label === '错误') showNoteToast('保存失败：网络连接中断，请稍后重试', 'danger');
        else if (label === '说明') showNoteToast('草稿已自动保存', 'info');
      },
      { signal },
    );
  } else bindShowcaseControls(root, content, slug, detail, signal, fixture, resetting);
}

function bindArticleSample(content: HTMLElement, fixture: Fixture, signal: AbortSignal) {
  const text = content.querySelector<HTMLElement>('.post-content');
  const toggle = content.querySelector('button');
  if (!text || !toggle) return;
  const original = text.innerHTML;
  let alternate = false;
  toggle.addEventListener(
    'click',
    () => {
      closeShowcaseLightbox(content);
      alternate = !alternate;
      if (alternate) text.replaceChildren(fixture('mode-0') ?? document.createDocumentFragment());
      else text.innerHTML = original;
      bindShowcaseLightbox('.post-content', content, signal);
    },
    { signal },
  );
}

function bindSqlDemo(content: HTMLElement, fixture: Fixture, detail: boolean, signal: AbortSignal) {
  bindSqlRows(content, signal);
  if (!detail) return;
  const gallery = content.querySelector<HTMLElement>('.showcase-sql-demo');
  if (!gallery) return;
  const sections = [...gallery.children];
  const slots = sections.slice(1).map((node) => node.cloneNode(true));
  const tabs = gallery.querySelector<HTMLElement>('.segmented');
  if (!tabs) return;
  bindDemoTabs(tabs, signal, (index) => {
    const template = index === 0 ? null : fixture(`mode-${index - 1}`);
    const variant = template?.querySelector('.showcase-sql-demo');
    const children = variant
      ? [...variant.children].slice(1)
      : slots.map((item) => item.cloneNode(true));
    for (const element of [...gallery.children].slice(1)) element.remove();
    gallery.append(...children);
  });
}

function bindRunner(content: HTMLElement, fixture: Fixture, detail: boolean, signal: AbortSignal) {
  const root = content.querySelector<HTMLElement>('.showcase-runner-demo')!;
  const tabs = root.querySelector<HTMLElement>('.segmented');
  let dispose: (() => void) | undefined;

  function render(failed: boolean) {
    const fragment = fixture('runner');
    const runner = fragment?.firstElementChild as HTMLElement | undefined;
    if (!runner) return;
    dispose?.();
    root.querySelector('.runner, .showcase-browser-placeholder')?.remove();
    runner.dataset.runnerExample = '';
    runner.querySelector<HTMLElement>('[data-runner-run-label]')!.textContent = '播放示例';
    root.append(runner);
    dispose = mountRunner(runner, {
      stdout: failed ? '开始整理 3 个条目…\n' : '开始整理 3 个条目…\n✓ 已整理 3 个条目\n',
      stderr: failed ? '示例错误：第 2 个条目缺少标题\n' : '',
      detail: `退出码: ${failed ? 1 : 0} · 输出示例`,
      error: failed ? '运行错误示例' : '',
    });
  }

  if (tabs) bindDemoTabs(tabs, signal, (index) => render(index === 1));
  if (detail) render(false);
  else {
    const observer = new IntersectionObserver((entries) => {
      if (!entries.some((entry) => entry.isIntersecting)) return;
      observer.disconnect();
      render(false);
    });
    observer.observe(root);
    signal.addEventListener('abort', () => observer.disconnect(), { once: true });
  }
  signal.addEventListener('abort', () => dispose?.(), { once: true });
}

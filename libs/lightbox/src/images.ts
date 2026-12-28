import { originalUrl } from './geometry';
import { ResourceScope } from './resources';

const RETRY_DELAYS_MS = [1000, 2000, 4000];

// 默认错误文案。容器可用 data-error-text 定制（素材页传「本地文件已丢失」）；
// 标 is-error 时补默认属性，卡片 CSS 经 attr() 显示。
const DEFAULT_ERROR_TEXT = '图片加载失败';

function markLoadError(container: Element): void {
  container.classList.add('is-error');
  if (!container.hasAttribute('data-error-text')) {
    container.setAttribute('data-error-text', DEFAULT_ERROR_TEXT);
  }
}

// 取节点错误文案：data-error-text 定制优先（素材页），缺省通用文案。
export function errorTextOf(node: HTMLElement): string {
  return node.getAttribute('data-error-text') || DEFAULT_ERROR_TEXT;
}

// ============ 懒加载 ============

// 为单个 .blur-img 容器初始化高清图懒加载。
// IO 进入视口后把 data-src 写入 src，加载完成加 is-loaded 触发 CSS 淡入。
// Only unfinished requests need removal tracking. One observer serves all thumbnails.
const pendingLoads = new Map<Element, () => void>();
let removalObserver: MutationObserver | null = null;
const lazyCallbacks = new Map<Element, () => void>();
let sharedLazyObserver: IntersectionObserver | null = null;
let sharedLazyCtor: typeof IntersectionObserver | null = null;

function observeLazy(container: Element, onEnter: () => void): void {
  if (typeof window.IntersectionObserver !== 'function') {
    onEnter();
    return;
  }
  if (sharedLazyObserver && sharedLazyCtor !== window.IntersectionObserver) {
    sharedLazyObserver.disconnect();
    sharedLazyObserver = null;
    lazyCallbacks.clear();
  }
  lazyCallbacks.set(container, onEnter);
  if (!sharedLazyObserver) {
    sharedLazyCtor = window.IntersectionObserver;
    sharedLazyObserver = new window.IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          if (!entry.isIntersecting) continue;
          if (entry.target) {
            const cb = lazyCallbacks.get(entry.target);
            if (cb) {
              unobserveLazy(entry.target);
              cb();
            }
          } else {
            for (const [node, cb] of [...lazyCallbacks]) {
              unobserveLazy(node);
              cb();
            }
          }
        }
      },
      { rootMargin: '200px' },
    );
  }
  sharedLazyObserver.observe(container);
}

function unobserveLazy(container: Element): void {
  if (!lazyCallbacks.delete(container)) return;
  sharedLazyObserver?.unobserve(container);
  if (lazyCallbacks.size === 0) {
    sharedLazyObserver?.disconnect();
    sharedLazyObserver = null;
    sharedLazyCtor = null;
  }
}

function trackRemoval(container: Element, cleanup: () => void): void {
  pendingLoads.set(container, cleanup);
  if (removalObserver) return;
  removalObserver = new MutationObserver((records) => {
    if (records.every((record) => record.removedNodes.length === 0)) return;
    for (const [node, stop] of pendingLoads) {
      if (!node.isConnected) stop();
    }
  });
  removalObserver.observe(document.body, { childList: true, subtree: true });
}

function stopTracking(container: Element): void {
  pendingLoads.delete(container);
  if (pendingLoads.size === 0) {
    removalObserver?.disconnect();
    removalObserver = null;
  }
}

export function initLazyLoad(container: Element): void {
  const fullImg = container.querySelector('.blur-img-full');
  if (!(fullImg instanceof HTMLImageElement)) return;
  if (container.getAttribute('data-blur-init')) return;
  const fullSrc = fullImg.getAttribute('data-src');
  if (!fullSrc) return;
  container.setAttribute('data-blur-init', 'true');

  const scope = new ResourceScope();
  let retryCount = 0;
  let retryTimer: number | undefined;
  const cleanup = (): void => {
    scope.dispose();
    unobserveLazy(container);
    stopTracking(container);
    // A keyed SPA node may be detached and mounted again. It must be able to resume.
    if (!container.isConnected) container.removeAttribute('data-blur-init');
  };
  trackRemoval(container, cleanup);

  const onFullLoaded = (): void => {
    if (!container.isConnected) {
      cleanup();
      return;
    }
    // Keep a server-measured ratio; client-mounted images acquire one after loading.
    if (
      container instanceof HTMLElement &&
      !container.style.getPropertyValue('--ar') &&
      fullImg.naturalWidth > 0 &&
      fullImg.naturalHeight > 0
    ) {
      container.style.setProperty('--ar', `${fullImg.naturalWidth} / ${fullImg.naturalHeight}`);
    }
    container.classList.add('is-loaded');
    // Avoid a stale opacity:0 compositing layer while hiding the placeholder.
    fullImg.style.transition = 'none';
    fullImg.style.opacity = '1';
    cleanup();
  };
  const onFullError = (): void => {
    if (!container.isConnected) {
      cleanup();
      return;
    }
    if (retryTimer !== undefined) return;
    if (retryCount >= RETRY_DELAYS_MS.length) {
      markLoadError(container);
      cleanup();
      return;
    }
    const delay = RETRY_DELAYS_MS[retryCount++];
    retryTimer = scope.timeout(() => {
      retryTimer = undefined;
      if (!container.isConnected) {
        cleanup();
        return;
      }
      fullImg.src = fullSrc;
    }, delay);
  };
  scope.listen(fullImg, 'load', onFullLoaded);
  scope.listen(fullImg, 'error', onFullError);

  if (fullImg.getAttribute('src') && fullImg.complete) {
    if (fullImg.naturalWidth > 0) onFullLoaded();
    else onFullError();
  }
  if (scope.disposed) return;

  // src 已就位（路由协调器 prepareCover 在 VT 快照暂停期间先行换 src 解码、或
  // 同页另一处已初始化）时不得重新赋值：对同值 src 赋值也会重启图片加载，令
  // 协调器挂起的 decode() 以 EncodingError 拒绝，封面被标记失败、退出共享过渡
  // （P5 §8.2 后 lightbox 改按需加载，首次 SPA 进文章页时本函数可能恰在 VT
  // 窗口内运行）。上面挂好的 load/error 监听会接管既有加载的结果。
  const adoptOrStart = (): void => {
    if (!container.isConnected) {
      cleanup();
      return;
    }
    if (!fullImg.getAttribute('src')) fullImg.src = fullSrc;
    unobserveLazy(container);
  };
  observeLazy(container, adoptOrStart);
}

// ============ 图像收集 ============

// 从节点提取原图 URL 与 alt 描述（同时兼容 .blur-img 容器与原生外链 <img> 节点）。
export function getImageDetails(
  originNode: HTMLElement,
): { origSrc: string; altText: string } | null {
  if (originNode instanceof HTMLImageElement) {
    const src = originNode.getAttribute('data-src') || originNode.getAttribute('src') || '';
    if (!src) return null;
    return {
      origSrc: originalUrl(src),
      altText: originNode.getAttribute('alt') || '',
    };
  }
  const fullImgEl = originNode.querySelector('.blur-img-full');
  if (fullImgEl instanceof HTMLImageElement) {
    const dataSrc = fullImgEl.getAttribute('data-src') || fullImgEl.getAttribute('src') || '';
    if (!dataSrc) return null;
    return {
      origSrc: originalUrl(dataSrc),
      altText: fullImgEl.getAttribute('alt') || '',
    };
  }
  return null;
}

// 收集正文图片与服务端 SVG 流程图；流程图始终独立打开。
// gallery: 正文图片图集；singles: 流程图与带 lightbox-single 的图片（如封面）。
export function collectMedia(roots: Element[]): {
  gallery: HTMLElement[];
  singles: HTMLElement[];
} {
  const gallery: HTMLElement[] = [];
  const singles: HTMLElement[] = [];
  const seen = new Set<HTMLElement>();
  for (const root of roots) {
    const nodes = root.querySelectorAll(
      '.blur-img, img:not([data-comment-sticker]), figure.mermaid-diagram',
    );
    for (const n of nodes) {
      if (!(n instanceof HTMLElement)) continue;
      const isDiagram = n.matches('figure.mermaid-diagram');
      if (!isDiagram && n.closest('figure.mermaid-diagram')) continue;
      if (n instanceof HTMLImageElement && n.closest('.blur-img')) continue;
      if (seen.has(n)) continue;
      seen.add(n);
      if (isDiagram || n.classList.contains('lightbox-single')) {
        singles.push(n);
      } else {
        gallery.push(n);
      }
    }
  }
  return { gallery, singles };
}

// 缩略条用的地址：沿用正文那张图已经请求过的地址（.blur-img 为 ?w=800 版本，
// 外链为原 src），尽量命中缓存；缩略图阶段已确认损坏的节点返回空串，显示占位。
export function thumbnailSrc(node: HTMLElement): string {
  if (node.classList.contains('is-error')) return '';
  const img = node instanceof HTMLImageElement ? node : node.querySelector('.blur-img-full');
  if (!(img instanceof HTMLImageElement)) return '';
  return img.getAttribute('src') || img.getAttribute('data-src') || '';
}

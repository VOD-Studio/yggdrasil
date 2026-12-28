import { assetUrl } from '@yggdrasil/shared';
import type { pickAssets } from '../assets/notes-asset-picker';
import { loadLightbox } from '../reading/lightbox-loader';

function resolveAsset(path: string): string {
  return new URL(path.includes('?') ? path : assetUrl(path), location.href).href;
}

const styleLoads = new Map<string, Promise<void>>();
const scriptLoads = new Map<string, Promise<void>>();
const moduleRetries = new Map<string, number>();

export function ensureStyle(path: string, waitForLoad = false): Promise<void> {
  const href = resolveAsset(path);
  const existing = [
    ...document.head.querySelectorAll<HTMLLinkElement>('link[rel="stylesheet"]'),
  ].find((link) => link.href === href);
  if (existing?.sheet) return Promise.resolve();
  if (!waitForLoad) {
    if (!existing) {
      const link = document.createElement('link');
      link.rel = 'stylesheet';
      link.href = href;
      document.head.append(link);
    }
    return Promise.resolve();
  }
  let pending = styleLoads.get(href);
  if (!pending) {
    // 已有静态样式表在文档加载完成后仍无 sheet，说明早已结束（或失败），不再死等 load。
    if (existing && document.readyState === 'complete') return Promise.resolve();
    pending = new Promise<void>((done) => {
      const link = existing ?? document.createElement('link');
      const finish = () => done();
      link.addEventListener('load', finish, { once: true });
      link.addEventListener('error', finish, { once: true });
      if (!existing) {
        link.rel = 'stylesheet';
        link.href = href;
        document.head.append(link);
      }
    });
    styleLoads.set(href, pending);
  }
  return pending;
}

export function loadScript(path: string, isReady?: () => boolean): Promise<void> {
  if (isReady?.()) return Promise.resolve();
  const src = resolveAsset(path);
  let pending = scriptLoads.get(src);
  if (pending) return pending;
  const existing = [...document.scripts].find((script) => script.src === src);
  if (existing?.dataset.yggLoaded === '1') {
    if (!isReady || isReady()) return Promise.resolve();
  }
  // 已有脚本不是由 loadScript 发起且文档已加载完成：无 isReady 时视为已执行，
  // 有 isReady 但未就绪时则新建脚本重试，避免在已结束的 <script> 上永久等待 load。
  const reuseExisting =
    existing &&
    existing.dataset.yggLoaded !== '1' &&
    (existing.dataset.yggLoading === '1' || document.readyState !== 'complete');
  if (existing && !reuseExisting && !isReady) {
    existing.dataset.yggLoaded = '1';
    return Promise.resolve();
  }
  pending = new Promise<void>((resolve, reject) => {
    const script = reuseExisting ? existing : document.createElement('script');
    let settled = false;
    const cleanup = () => {
      window.removeEventListener('load', onWindowLoad);
    };
    const succeed = () => {
      if (settled) return;
      settled = true;
      cleanup();
      delete script.dataset.yggLoading;
      script.dataset.yggLoaded = '1';
      resolve();
    };
    const fail = () => {
      if (settled) return;
      settled = true;
      cleanup();
      delete script.dataset.yggLoading;
      if (!reuseExisting) script.remove();
      scriptLoads.delete(src);
      reject(new Error(`脚本加载失败：${path}`));
    };
    const onWindowLoad = () => {
      if (!isReady || isReady()) succeed();
      else fail();
    };
    script.addEventListener('load', succeed, { once: true });
    script.addEventListener('error', fail, { once: true });
    if (reuseExisting) {
      // 静态脚本可能已在挂载监听器前触发过 load；最晚在 window load 时收敛。
      window.addEventListener('load', onWindowLoad, { once: true });
    } else {
      script.dataset.yggLoading = '1';
      script.src = src;
      document.head.append(script);
    }
  });
  scriptLoads.set(src, pending);
  return pending;
}

/**
 * 动态导入 ES 模块并在失败后附带递增 `retry` 参数重试，
 * 绕过浏览器模块表对失败动态 import 的永久负缓存。
 */
export function importModuleWithRetry<T>(
  pathOrUrl: string,
  importer: (url: string) => Promise<T> = (url) => import(/* @vite-ignore */ url) as Promise<T>,
): Promise<T> {
  const baseUrl = resolveAsset(pathOrUrl);
  const retry = moduleRetries.get(baseUrl) ?? 0;
  const url = retry > 0 ? `${baseUrl}${baseUrl.includes('?') ? '&' : '?'}retry=${retry}` : baseUrl;
  return importer(url).catch((error: unknown) => {
    moduleRetries.set(baseUrl, retry + 1);
    throw error;
  });
}

let pickerPromise: Promise<typeof pickAssets> | undefined;

export function loadAssetPicker(): Promise<typeof pickAssets> {
  if (!pickerPromise) {
    pickerPromise = importModuleWithRetry<{ pickAssets: typeof pickAssets }>(
      '/yggdrasil-core/yggdrasil-asset-picker.js',
    ).then(
      (mod) => mod.pickAssets,
      (err: unknown) => {
        pickerPromise = undefined;
        throw err;
      },
    );
  }
  return pickerPromise;
}

export function initLightboxFor(selector: string, signal?: AbortSignal): void {
  if (window.__initLightbox) {
    window.__initLightbox(selector);
    return;
  }
  void loadLightbox().then(
    () => {
      if (!signal?.aborted) window.__initLightbox?.(selector);
    },
    () => {
      // 灯箱加载失败时图片仍可直接阅读。
    },
  );
}

export function onVisible(
  target: Element,
  signal: AbortSignal,
  callback: () => void,
  rootMargin?: string,
): void {
  const observer = new IntersectionObserver(
    (entries) => {
      if (!entries.some((entry) => entry.isIntersecting)) return;
      observer.disconnect();
      if (!signal.aborted) callback();
    },
    rootMargin ? { rootMargin } : undefined,
  );
  observer.observe(target);
  signal.addEventListener('abort', () => observer.disconnect(), { once: true });
}

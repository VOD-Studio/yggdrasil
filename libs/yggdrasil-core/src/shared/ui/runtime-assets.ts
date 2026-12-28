import { assetUrl } from '@yggdrasil/shared';
import type { pickAssets } from '../assets/notes-asset-picker';
import { loadLightbox } from '../reading/lightbox-loader';

function resolveAsset(path: string): string {
  return new URL(path.includes('?') ? path : assetUrl(path), location.href).href;
}

const styleLoads = new Map<string, Promise<void>>();
const scriptLoads = new Map<string, Promise<void>>();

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
  if (existing && isReady?.()) return Promise.resolve();
  pending = new Promise<void>((resolve, reject) => {
    const script = existing ?? document.createElement('script');
    script.addEventListener('load', () => resolve(), { once: true });
    script.addEventListener(
      'error',
      () => {
        if (!existing) script.remove();
        scriptLoads.delete(src);
        reject(new Error(`脚本加载失败：${path}`));
      },
      { once: true },
    );
    if (!existing) {
      script.src = src;
      document.head.append(script);
    }
  });
  scriptLoads.set(src, pending);
  return pending;
}

let pickerPromise: Promise<typeof pickAssets> | undefined;

export function loadAssetPicker(): Promise<typeof pickAssets> {
  if (!pickerPromise) {
    const url = assetUrl('/yggdrasil-core/yggdrasil-asset-picker.js');
    pickerPromise = import(/* @vite-ignore */ url).then(
      (mod: { pickAssets: typeof pickAssets }) => mod.pickAssets,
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

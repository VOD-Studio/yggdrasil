import { assetUrl } from '@yggdrasil/shared';

let pending: Promise<void> | undefined;

/** 首次使用时加载灯箱。脚本加载失败后允许再次请求。 */
export function loadLightbox(): Promise<void> {
  if (Reflect.get(window, '__initLightbox')) return Promise.resolve();
  pending ??= new Promise<void>((resolve, reject) => {
    const css = document.createElement('link');
    css.rel = 'stylesheet';
    css.href = assetUrl('/lightbox/lightbox.css');
    const script = document.createElement('script');
    script.dataset.yggLoading = '1';
    script.src = assetUrl('/lightbox/lightbox.js');
    script.onload = () => {
      delete script.dataset.yggLoading;
      script.dataset.yggLoaded = '1';
      resolve();
    };
    script.onerror = () => {
      css.remove();
      script.remove();
      pending = undefined;
      reject();
    };
    document.head.append(css, script);
  });
  return pending;
}

import { type LightboxController, openLightbox } from './controller';
import { collectMedia, initLazyLoad } from './images';
import './style.css';

declare global {
  interface Window {
    __initLightbox: (selectors: string | string[]) => void;
    __closeLightboxFor: (owner: string) => void;
  }
}

const clickBindings = new WeakMap<HTMLElement, (event: MouseEvent) => void>();
let active: LightboxController | null = null;

function open(node: HTMLElement, gallery: HTMLElement[], index: number | null): void {
  active?.close(true);
  const controller = openLightbox(node, gallery, index, () => {
    if (active === controller) active = null;
  });
  active = controller;
}

// 保证按需装入或重复执行时继续使用同一个实例。
// 全局函数已安装则保留首次实例（clickBindings / active 的模块状态随之保持唯一），
// 否则新实例的空 WeakMap 查不到旧监听，同一节点会叠加点击处理器。
if (!window.__initLightbox) {
  window.__initLightbox = (selectors: string | string[]): void => {
    // selectors 可以是字符串、字符串数组
    const sels = Array.isArray(selectors) ? selectors : [selectors];
    const roots: Element[] = [];
    for (const sel of sels) {
      const found = document.querySelectorAll(sel);
      for (const el of found) roots.push(el);
    }

    // 图片做懒加载；流程图已由服务端输出，无需请求图片。
    const collected = collectMedia(roots);
    for (const node of collected.gallery.concat(collected.singles)) {
      if (!node.matches('figure.mermaid-diagram')) initLazyLoad(node);
    }

    // Replace a reused SPA node's handler with its current gallery membership.
    // Each node still has exactly one click listener after repeated initialization.
    const bindClick = (node: HTMLElement, handler: (e: MouseEvent) => void): void => {
      const previous = clickBindings.get(node);
      if (previous) node.removeEventListener('click', previous);
      clickBindings.set(node, handler);
      node.setAttribute('data-lb-bound', 'true');
      node.addEventListener('click', handler);
    };

    // Each closure captures its own node and current index.
    const gallery = collected.gallery;
    gallery.forEach((node, idx) => {
      bindClick(node, (e: MouseEvent) => {
        e.preventDefault();
        open(node, gallery, idx);
      });
    });
    // 单张图片与流程图：index = null，gallery 传空数组表示单张。
    for (const node of collected.singles) {
      bindClick(node, (e: MouseEvent) => {
        e.preventDefault();
        open(node, [], null);
      });
    }
  };

  // 直开文章时正文已由 SSR 输出，图片增强无需等待 WASM。
  window.__initLightbox([
    'article.post-single .post-content',
    'article.post-single .entry-cover',
    '[data-note-reader-page] article.note-document .post-content',
  ]);

  // 预览或局部视图卸载时只关闭自己打开的灯箱（兼容图鉴 owner id 与容器 CSS 选择器）。
  window.__closeLightboxFor = (owner: string): void => {
    const origin = active?.originNode;
    if (!origin) return;
    const activeOwner = origin
      .closest('[data-showcase-lightbox-owner]')
      ?.getAttribute('data-showcase-lightbox-owner');
    if (activeOwner === owner) {
      active?.close(true);
      return;
    }
    if (/[.#[:\s>+~*]/.test(owner)) {
      try {
        if (origin.closest(owner)) active?.close(true);
      } catch {
        // 非法选择器忽略。
      }
    }
  };
}

// P5 §8.2：本 IIFE 就绪后补执行队列中等待 `__initLightbox` 的调用
// （脚本晚于 effect 加载时，Rust 端的调用已入队）。data-lb-bound 守卫保证重复初始化幂等。

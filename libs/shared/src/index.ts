/**
 * 跨 IIFE 库共享的类型、常量与工具函数。
 *
 * 这些库各自打包成独立 IIFE（不能 import 彼此），但它们的主题切换逻辑
 * 需要约定相同的事件名与类型定义。本包作为单一真相源，由各库以 workspace
 * dependency 引入，Vite 构建时 inline 进各自的 IIFE bundle。
 */

/** 主题名称：亮色 / 暗色。 */
export type ThemeName = 'light' | 'dark';

/**
 * 检测用户是否在系统层面启用了「减少动态效果」（prefers-reduced-motion）。
 *
 * 用于决定是否跳过 View Transitions / 动画，直接切换。
 */
export function prefersReducedMotion(): boolean {
  return !!window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
}

/** 服务端下发的资源版本表元素 id，与 `src/static_assets.rs` 的 `VERSIONS_ELEMENT_ID` 一致。 */
export const ASSET_VERSIONS_ID = 'ygg-asset-versions';

/**
 * 带内容版本号的资源地址：`/xterm/terminal.js` → `/xterm/terminal.js?v=<摘要>`。
 * 版本号由服务端按文件内容生成，带版本号的地址可被浏览器与 CDN 长期缓存；
 * 表里没有（或页面不是服务端渲染的）时原样返回，服务端对不带版本号的地址要求每次校验。
 */
export function assetUrl(path: string): string {
  const text = document.getElementById(ASSET_VERSIONS_ID)?.textContent;
  let version: unknown;
  try {
    version = text ? (JSON.parse(text) as Record<string, unknown>)[path] : undefined;
  } catch {
    version = undefined;
  }
  return typeof version === 'string' ? `${path}?v=${version}` : path;
}

/** 评论表情的固定 Markdown 地址格式。表情包与编号以发布清单为准。 */
export const COMMENT_STICKER_PATH = /^\/images\/stickers\/[a-z0-9-]+\/\d{3}\.webp$/;

export * from './code-palette';
export { detectIndentUnit } from './indent';
export { createInstanceRegistry, syncInstanceTheme, THEME_CHANGE_EVENT } from './instances';

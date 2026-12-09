import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { type IconNode, iconBody, iconNode } from '../shared/src/icons.ts';
import { type IifeLib, iifeLib } from '../vite-iife.ts';

const publicEntry = ['public', 'shell/public'] as const;

export const entries: readonly (readonly [
  file: string,
  source: string,
  format?: IifeLib['format'],
])[] = [
  ['enhance', 'shared/reading/enhance'],
  ['auth', 'pages/auth/auth'],
  publicEntry,
  ['palette', 'shell/search-palette', 'es'],
  ['changelog', 'pages/changelog/changelog-page'],
  ['writing', 'pages/about/writing-guide'],
  ['friends', 'pages/friends/friends-page'],
  ['archives', 'pages/archives/archive-page'],
  ['home', 'pages/home/home-page'],
  ['search-page', 'pages/search/search-page'],
  ['article', 'pages/article/article'],
  ['article-runner', 'pages/article/article-runner'],
  ['notebook', 'pages/notes/notebook'],
  ['note-reader', 'pages/notes/note-reader'],
  ['note-inline-editor', 'pages/notes/notes-inline-editor', 'es'],
  ['notes-stream', 'pages/notes/notes-stream'],
  ['notes-stream-owner', 'pages/notes/notes-stream-owner'],
  ['admin-shell', 'admin/shell/admin-shell'],
  ['admin-palette', 'admin/shell/admin-palette', 'es'],
  ['dashboard', 'admin/dashboard/dashboard'],
  ['admin-friends', 'admin/friends/admin-friends'],
  ['asset-picker', 'shared/assets/notes-asset-picker', 'es'],
  ['friend-write-feedback', 'shared/friends/friend-write-feedback', 'es'],
  ['admin-runner', 'admin/runner/admin-runner'],
  ['admin-profile', 'admin/profile/admin-profile'],
  ['admin-logs', 'admin/logs/admin-logs'],
  ['admin-posts', 'admin/posts/admin-posts'],
  ['admin-comments', 'admin/comments/admin-comments'],
  ['admin-mcp', 'admin/mcp/admin-mcp'],
  ['admin-preview', 'admin/posts/admin-preview'],
  ['admin-write', 'admin/posts/admin-write'],
  ['admin-notes', 'admin/notes/admin-notes'],
  ['admin-note-editor', 'admin/notes/admin-note-editor'],
  ['admin-notebooks', 'admin/notes/admin-notebooks'],
  ['admin-assets', 'admin/assets/admin-assets'],
  ['admin-system', 'admin/system/admin-system'],
  ['admin-settings', 'admin/settings/admin-settings'],
  ['showcase', 'pages/showcase/showcase'],
];

function searchPaletteMarkup(): string {
  const require = createRequire(import.meta.url);
  const icons = require('lucide-static/icon-nodes.json') as Record<string, IconNode>;
  return readFileSync(new URL('src/shell/search-palette.html', import.meta.url), 'utf8').replace(
    /<!-- icon: ([a-z-]+) (\d+)(?: ([a-z-]+))? -->/g,
    (_, name: string, size: string, className = '') => {
      const icon = iconNode(icons, name);
      if (!icon) throw new Error(`搜索面板缺少图标：${name}`);
      return `<svg class="lucide lucide-${name} ${className}" width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false">${iconBody(icon)}</svg>`;
    },
  );
}

export function entryConfig(file: string, source: string, format?: IifeLib['format']) {
  const suffix = file
    .split('-')
    .map((part) => part[0].toUpperCase() + part.slice(1))
    .join('');
  return iifeLib({
    dir: import.meta.dirname,
    out: 'yggdrasil-core',
    name: `Yggdrasil${suffix}`,
    file: `yggdrasil-${file}`,
    entry: `src/${source}.ts`,
    // 首个入口清空上一轮产物，后续入口依次追加。
    emptyOutDir: file === entries[0][0],
    format,
    define:
      file === 'palette'
        ? { __SEARCH_PALETTE_HTML__: JSON.stringify(searchPaletteMarkup()) }
        : undefined,
  });
}

export default entryConfig(...publicEntry);

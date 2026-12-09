import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { type IconNode, iconBody, iconNode } from '../shared/src/icons.ts';
import { type IifeLib, iifeLib } from '../vite-iife.ts';

interface EntryOptions {
  source?: string;
  format?: IifeLib['format'];
}

export const entries: readonly (readonly [file: string, options?: EntryOptions])[] = [
  ['enhance'],
  ['auth'],
  ['public'],
  ['palette', { source: 'search-palette', format: 'es' }],
  ['changelog', { source: 'changelog-page' }],
  ['writing', { source: 'writing-guide' }],
  ['friends', { source: 'friends-page' }],
  ['archives', { source: 'archive-page' }],
  ['home', { source: 'home-page' }],
  ['search-page'],
  ['article'],
  ['article-runner'],
  ['notebook'],
  ['note-reader'],
  ['note-inline-editor', { source: 'notes-inline-editor', format: 'es' }],
  ['notes-stream'],
  ['notes-stream-owner'],
  ['admin-shell'],
  ['admin-palette', { format: 'es' }],
  ['dashboard'],
  ['admin-friends'],
  ['asset-picker', { source: 'notes-asset-picker', format: 'es' }],
  ['friend-write-feedback', { format: 'es' }],
  ['admin-runner'],
  ['admin-profile'],
  ['admin-logs'],
  ['admin-posts'],
  ['admin-comments'],
  ['admin-mcp'],
  ['admin-preview'],
  ['admin-write'],
  ['admin-notes'],
  ['admin-note-editor'],
  ['admin-notebooks'],
  ['admin-assets'],
  ['admin-system'],
  ['admin-settings'],
  ['showcase'],
];

function searchPaletteMarkup(): string {
  const require = createRequire(import.meta.url);
  const icons = require('lucide-static/icon-nodes.json') as Record<string, IconNode>;
  return readFileSync(new URL('src/search-palette.html', import.meta.url), 'utf8').replace(
    /<!-- icon: ([a-z-]+) (\d+)(?: ([a-z-]+))? -->/g,
    (_, name: string, size: string, className = '') => {
      const icon = iconNode(icons, name);
      if (!icon) throw new Error(`搜索面板缺少图标：${name}`);
      return `<svg class="lucide lucide-${name} ${className}" width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false">${iconBody(icon)}</svg>`;
    },
  );
}

export function entryConfig(file: string, { source = file, format }: EntryOptions = {}) {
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

export default entryConfig('public');

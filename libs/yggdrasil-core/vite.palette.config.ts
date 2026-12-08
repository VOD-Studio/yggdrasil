import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { type IconNode, iconBody, iconNode } from '../shared/src/icons.ts';
import { iifeLib } from '../vite-iife.ts';

const require = createRequire(import.meta.url);
const icons = require('lucide-static/icon-nodes.json') as Record<string, IconNode>;
const markup = readFileSync(new URL('src/search-palette.html', import.meta.url), 'utf8').replace(
  /<!-- icon: ([a-z-]+) (\d+)(?: ([a-z-]+))? -->/g,
  (_, name: string, size: string, className = '') => {
    const icon = iconNode(icons, name);
    if (!icon) throw new Error(`搜索面板缺少图标：${name}`);
    return `<svg class="lucide lucide-${name} ${className}" width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false">${iconBody(icon)}</svg>`;
  },
);

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilPalette',
  file: 'yggdrasil-palette',
  entry: 'src/search-palette.ts',
  emptyOutDir: false,
  format: 'es',
  define: { __SEARCH_PALETTE_HTML__: JSON.stringify(markup) },
});

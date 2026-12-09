import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { type IconNode, iconBody, iconNode } from '../shared/src/icons.ts';
import { type IifeLib, iifeLib } from '../vite-iife.ts';
import manifest from './entries.json' with { type: 'json' };

interface PageScript {
  file: string;
  source: string;
  format?: IifeLib['format'];
}

export const entries = manifest.map<PageScript>(({ file, source, format }) => {
  if (format !== undefined && format !== 'iife' && format !== 'es') {
    throw new Error(`页面脚本 ${file} 的模块格式无效：${format}`);
  }
  return { file, source, format };
});

const publicEntry = entries.find(({ file }) => file === 'public');
if (!publicEntry) throw new Error('页面脚本清单缺少公开外壳入口');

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

export function entryConfig({ file, source, format }: PageScript) {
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
    emptyOutDir: file === entries[0].file,
    format,
    define:
      file === 'palette'
        ? { __SEARCH_PALETTE_HTML__: JSON.stringify(searchPaletteMarkup()) }
        : undefined,
  });
}

export default entryConfig(publicEntry);

import { mkdirSync, renameSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { build } from 'vite';
import { entries, entryConfig } from './vite.config.ts';

for (const entry of entries) {
  await build({ ...entryConfig(...entry), configFile: false });
}

if (process.env.YGG_RELEASE_ASSETS !== '1') {
  const directory = resolve(import.meta.dirname, '../../target/dev-assets');
  mkdirSync(directory, { recursive: true });
  const files = entries.flatMap(([file]) => {
    const script = `public/yggdrasil-core/yggdrasil-${file}.js`;
    return [script, `${script}.map`];
  });
  const manifest = resolve(directory, 'yggdrasil-core.outputs');
  const temporary = `${manifest}.${process.pid}.tmp`;
  writeFileSync(temporary, `${files.join('\n')}\n`);
  renameSync(temporary, manifest);
}

import { build } from 'vite';
import { entries, entryConfig } from './vite.config.ts';

for (const [file, options] of entries) {
  await build({ ...entryConfig(file, options), configFile: false });
}

import { build } from 'vite';
import { entries, entryConfig } from './vite.config.ts';

for (const entry of entries) {
  await build({ ...entryConfig(...entry), configFile: false });
}

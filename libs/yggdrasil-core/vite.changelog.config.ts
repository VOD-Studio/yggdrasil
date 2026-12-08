import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilChangelog',
  file: 'yggdrasil-changelog',
  entry: 'src/changelog-page.ts',
  emptyOutDir: false,
});

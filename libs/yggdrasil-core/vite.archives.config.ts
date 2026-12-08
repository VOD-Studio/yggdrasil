import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilArchives',
  file: 'yggdrasil-archives',
  entry: 'src/archive-page.ts',
  emptyOutDir: false,
});

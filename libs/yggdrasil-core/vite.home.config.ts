import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilHome',
  file: 'yggdrasil-home',
  entry: 'src/home-page.ts',
  emptyOutDir: false,
});

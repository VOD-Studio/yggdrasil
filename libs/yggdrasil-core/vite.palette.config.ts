import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilPalette',
  file: 'yggdrasil-palette',
  entry: 'src/search-palette.ts',
  emptyOutDir: false,
  format: 'es',
});

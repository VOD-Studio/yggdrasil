import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilSearchPage',
  file: 'yggdrasil-search-page',
  entry: 'src/search-page.ts',
  emptyOutDir: false,
});

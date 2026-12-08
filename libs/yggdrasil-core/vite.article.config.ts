import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilArticle',
  file: 'yggdrasil-article',
  entry: 'src/article.ts',
  emptyOutDir: false,
});

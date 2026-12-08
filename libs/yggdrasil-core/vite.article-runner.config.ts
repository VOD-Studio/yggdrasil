import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilArticleRunner',
  file: 'yggdrasil-article-runner',
  entry: 'src/article-runner.ts',
  emptyOutDir: false,
});

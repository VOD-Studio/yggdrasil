import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilShowcase',
  file: 'yggdrasil-showcase',
  entry: 'src/showcase.ts',
  emptyOutDir: false,
});

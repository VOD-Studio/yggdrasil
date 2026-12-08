import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilPublic',
  file: 'yggdrasil-public',
  entry: 'src/public.ts',
  emptyOutDir: false,
});

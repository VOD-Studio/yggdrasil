import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilAuth',
  file: 'yggdrasil-auth',
  entry: 'src/auth.ts',
  emptyOutDir: false,
});

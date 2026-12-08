import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilAdminPalette',
  file: 'yggdrasil-admin-palette',
  entry: 'src/admin-palette.ts',
  emptyOutDir: false,
  format: 'es',
});

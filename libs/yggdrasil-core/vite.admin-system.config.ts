import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilAdminSystem',
  file: 'yggdrasil-admin-system',
  entry: 'src/admin-system.ts',
  emptyOutDir: false,
});

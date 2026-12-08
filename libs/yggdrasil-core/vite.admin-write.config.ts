import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilAdminWrite',
  file: 'yggdrasil-admin-write',
  entry: 'src/admin-write.ts',
  emptyOutDir: false,
});

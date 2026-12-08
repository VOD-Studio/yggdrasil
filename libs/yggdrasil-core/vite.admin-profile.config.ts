import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilAdminProfile',
  file: 'yggdrasil-admin-profile',
  entry: 'src/admin-profile.ts',
  emptyOutDir: false,
});

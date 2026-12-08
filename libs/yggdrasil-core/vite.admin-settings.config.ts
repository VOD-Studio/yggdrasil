import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilAdminSettings',
  file: 'yggdrasil-admin-settings',
  entry: 'src/admin-settings.ts',
  emptyOutDir: false,
});

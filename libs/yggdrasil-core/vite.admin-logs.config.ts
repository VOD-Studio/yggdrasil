import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilAdminLogs',
  file: 'yggdrasil-admin-logs',
  entry: 'src/admin-logs.ts',
  emptyOutDir: false,
});

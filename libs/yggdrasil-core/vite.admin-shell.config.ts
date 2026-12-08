import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilAdminShell',
  file: 'yggdrasil-admin-shell',
  entry: 'src/admin-shell.ts',
  emptyOutDir: false,
});

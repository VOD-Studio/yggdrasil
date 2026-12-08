import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilAdminNotebooks',
  file: 'yggdrasil-admin-notebooks',
  entry: 'src/admin-notebooks.ts',
  emptyOutDir: false,
});

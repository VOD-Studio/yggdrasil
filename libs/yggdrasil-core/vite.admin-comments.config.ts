import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilAdminComments',
  file: 'yggdrasil-admin-comments',
  entry: 'src/admin-comments.ts',
  emptyOutDir: false,
});

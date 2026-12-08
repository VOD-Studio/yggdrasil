import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilAdminPreview',
  file: 'yggdrasil-admin-preview',
  entry: 'src/admin-preview.ts',
  emptyOutDir: false,
});

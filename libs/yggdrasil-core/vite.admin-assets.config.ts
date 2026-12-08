import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilAdminAssets',
  file: 'yggdrasil-admin-assets',
  entry: 'src/admin-assets.ts',
  emptyOutDir: false,
});

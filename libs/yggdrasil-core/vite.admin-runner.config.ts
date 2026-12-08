import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilAdminRunner',
  file: 'yggdrasil-admin-runner',
  entry: 'src/admin-runner.ts',
  emptyOutDir: false,
});

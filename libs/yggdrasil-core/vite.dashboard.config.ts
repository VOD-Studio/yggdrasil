import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilDashboard',
  file: 'yggdrasil-dashboard',
  entry: 'src/dashboard.ts',
  emptyOutDir: false,
});

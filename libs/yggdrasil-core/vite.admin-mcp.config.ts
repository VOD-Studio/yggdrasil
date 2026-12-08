import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilAdminMcp',
  file: 'yggdrasil-admin-mcp',
  entry: 'src/admin-mcp.ts',
  emptyOutDir: false,
});

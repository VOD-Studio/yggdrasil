import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilAdminNotes',
  file: 'yggdrasil-admin-notes',
  entry: 'src/admin-notes.ts',
  emptyOutDir: false,
});

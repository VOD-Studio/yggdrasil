import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilAdminNoteEditor',
  file: 'yggdrasil-admin-note-editor',
  entry: 'src/admin-note-editor.ts',
  emptyOutDir: false,
});

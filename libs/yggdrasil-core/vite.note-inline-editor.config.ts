import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilNoteInlineEditor',
  file: 'yggdrasil-note-inline-editor',
  entry: 'src/notes-inline-editor.ts',
  emptyOutDir: false,
  format: 'es',
});

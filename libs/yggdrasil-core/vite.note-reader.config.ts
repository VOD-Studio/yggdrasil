import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilNoteReader',
  file: 'yggdrasil-note-reader',
  entry: 'src/note-reader.ts',
  emptyOutDir: false,
});

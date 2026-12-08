import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilNotesStream',
  file: 'yggdrasil-notes-stream',
  entry: 'src/notes-stream.ts',
  emptyOutDir: false,
});

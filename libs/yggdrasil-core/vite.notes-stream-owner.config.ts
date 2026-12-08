import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilNotesStreamOwner',
  file: 'yggdrasil-notes-stream-owner',
  entry: 'src/notes-stream-owner.ts',
  emptyOutDir: false,
});

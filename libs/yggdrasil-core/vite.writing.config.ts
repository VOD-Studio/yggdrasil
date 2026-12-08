import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilWriting',
  file: 'yggdrasil-writing',
  entry: 'src/writing-guide.ts',
  emptyOutDir: false,
});

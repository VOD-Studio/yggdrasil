import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilNotebook',
  file: 'yggdrasil-notebook',
  entry: 'src/notebook.ts',
  emptyOutDir: false,
});

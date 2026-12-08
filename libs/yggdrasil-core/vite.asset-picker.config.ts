import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilAssetPicker',
  file: 'yggdrasil-asset-picker',
  entry: 'src/notes-asset-picker.ts',
  emptyOutDir: false,
  format: 'es',
});

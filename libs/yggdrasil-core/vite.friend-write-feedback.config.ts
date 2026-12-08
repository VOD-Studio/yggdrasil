import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilFriendWriteFeedback',
  file: 'yggdrasil-friend-write-feedback',
  entry: 'src/friend-write-feedback.ts',
  emptyOutDir: false,
  format: 'es',
});

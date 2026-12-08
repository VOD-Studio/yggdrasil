import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilFriends',
  file: 'yggdrasil-friends',
  entry: 'src/friends-page.ts',
  emptyOutDir: false,
});

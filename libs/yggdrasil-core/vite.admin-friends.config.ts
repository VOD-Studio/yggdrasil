import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilAdminFriends',
  file: 'yggdrasil-admin-friends',
  entry: 'src/admin-friends.ts',
  emptyOutDir: false,
});

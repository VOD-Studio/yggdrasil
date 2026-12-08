import { iifeLib } from '../vite-iife.ts';

export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilAdminPosts',
  file: 'yggdrasil-admin-posts',
  entry: 'src/admin-posts.ts',
  emptyOutDir: false,
});

import { iifeLib } from '../vite-iife.ts';

// 先清空上次的产物，再由其他入口追加各页脚本。
export default iifeLib({
  dir: import.meta.dirname,
  out: 'yggdrasil-core',
  name: 'YggdrasilEnhance',
  file: 'yggdrasil-enhance',
  entry: 'src/enhance.ts',
});

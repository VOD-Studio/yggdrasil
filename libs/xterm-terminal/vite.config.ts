import { iifeLib } from '../vite-iife.ts';

// 输出直写 public/xterm/，随站点资源一起装配。
// IIFE 产物挂在 window.XtermTerminal 上；默认导出（对象字面量 { create() }）即该全局。
export default iifeLib({
  dir: import.meta.dirname,
  out: 'xterm',
  name: 'XtermTerminal',
  file: 'terminal',
  defaultExport: true,
});

/**
 * 推迟有副作用或非缓存请求的初始化到预渲染激活之后执行。
 * 普通导航下 `document.prerendering` 为假，会立即同步调用。
 */
export function onPageActivate(run: () => void): void {
  const doc = document as Document & { prerendering?: boolean };
  if (doc.prerendering) {
    document.addEventListener('prerenderingchange', run, { once: true });
  } else {
    run();
  }
}

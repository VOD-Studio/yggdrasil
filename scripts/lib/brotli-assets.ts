/** 发布包中需要生成 Brotli 旁车的静态资源。 */
export function needsBrotliSidecar(path: string): boolean {
  return /\.(?:js|css|svg|html|json|xml|webmanifest)$/.test(path);
}

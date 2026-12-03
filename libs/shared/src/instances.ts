/**
 * 主题切换事件名。
 *
 * yggdrasil-core 在切换主题时 dispatch 此事件；codemirror-editor / xterm-terminal
 * 监听它以热切换编辑器主题。所有库必须用同一个字符串字面量。
 */
export const THEME_CHANGE_EVENT = 'yggdrasil:theme-change';

/** 同一容器只保留一个已挂载实例。 */
export function createInstanceRegistry<Options, Instance extends { destroy(): void }>(
  InstanceClass: new (
    container: HTMLElement,
    options: Options | undefined,
    onDestroy: () => void,
  ) => Instance,
) {
  const instances = new Map<HTMLElement, Instance>();
  return {
    _instances: instances,

    create(container: HTMLElement, options?: Options): Instance {
      instances.get(container)?.destroy();
      let instance!: Instance;
      instance = new InstanceClass(container, options, () => {
        if (instances.get(container) === instance) instances.delete(container);
      });
      instances.set(container, instance);
      return instance;
    },
  };
}

/** 主题过渡捕获新快照前，同步刷新存活实例。 */
export function syncInstanceTheme(
  instances: ReadonlyMap<HTMLElement, { setTheme(theme: 'dark' | 'light'): void }>,
  name: string,
) {
  if (typeof window === 'undefined') return;
  window.addEventListener(THEME_CHANGE_EVENT, (event) => {
    const { detail } = event as CustomEvent<{ isDark: boolean } | undefined>;
    if (!detail) return;
    const theme = detail.isDark ? 'dark' : 'light';
    instances.forEach((instance) => {
      try {
        instance.setTheme(theme);
      } catch (error) {
        console.error(`[${name}] setTheme failed during theme change:`, error);
      }
    });
  });
}

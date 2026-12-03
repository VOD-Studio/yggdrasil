import { expect, it, vi } from 'vitest';
import { createInstanceRegistry } from './instances';

it('替换同一容器上的实例，旧实例的迟到回调不会注销新实例', () => {
  class Instance {
    constructor(
      readonly container: HTMLElement,
      readonly options: { value?: string } = {},
      readonly onDestroy: () => void = () => {},
    ) {}

    destroy = vi.fn(() => this.onDestroy());
  }

  const registry = createInstanceRegistry(Instance);
  const container = document.createElement('div');
  const first = registry.create(container);
  const current = registry.create(container, { value: '新实例' });

  expect(first.destroy).toHaveBeenCalledOnce();
  expect(current.options.value).toBe('新实例');
  first.onDestroy();
  expect(registry._instances.get(container)).toBe(current);

  current.destroy();
  expect(registry._instances.has(container)).toBe(false);
});

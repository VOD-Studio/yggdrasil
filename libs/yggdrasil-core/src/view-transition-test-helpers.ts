import { vi } from 'vitest';

export function deferred() {
  let resolve!: () => void;
  let reject!: (reason: Error) => void;
  const promise = new Promise<void>((done, fail) => {
    resolve = done;
    reject = fail;
  });
  return { promise, resolve, reject };
}

export interface NativeTransition {
  update: () => void | Promise<void>;
  ready: ReturnType<typeof deferred>;
  done: ReturnType<typeof deferred>;
  finished: ReturnType<typeof deferred>;
  skip: ReturnType<typeof vi.fn>;
}

export function stubNativeTransitions(onStart: (transition: NativeTransition) => void): void {
  Object.defineProperty(document, 'startViewTransition', {
    configurable: true,
    value: vi.fn((update: NativeTransition['update']) => {
      const transition = {
        update,
        ready: deferred(),
        done: deferred(),
        finished: deferred(),
        skip: vi.fn(),
      };
      onStart(transition);
      return {
        ready: transition.ready.promise,
        updateCallbackDone: transition.done.promise,
        finished: transition.finished.promise,
        skipTransition: transition.skip,
        types: new Set<string>(),
      };
    }),
  });
}

export function clearNativeTransitions(): void {
  Reflect.deleteProperty(document, 'startViewTransition');
}

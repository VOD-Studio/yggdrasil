const FOCUSABLE =
  "a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex='-1'])";

/** 当前打开的模态栈：仅栈顶模态消费 Escape / Tab，避免叠层模态互相吞键或误关底层。 */
const openModalStack: HTMLElement[] = [];

function removeFromStack(overlay: HTMLElement) {
  const index = openModalStack.lastIndexOf(overlay);
  if (index !== -1) openModalStack.splice(index, 1);
}

export function mountModal(
  overlay: HTMLElement,
  parent: HTMLElement,
  lifetime: AbortSignal,
  onClose: () => void,
  before: Node | null = null,
  canDismiss: () => boolean = () => true,
) {
  const panel = overlay.firstElementChild as HTMLElement;
  const previous = document.activeElement;
  const events = new AbortController();
  let closed = false;
  let closeTimer = 0;
  const dispose = () => {
    window.clearTimeout(closeTimer);
    closeTimer = 0;
    removeFromStack(overlay);
    lifetime.removeEventListener('abort', dispose);
    events.abort();
    overlay.remove();
  };
  const close = () => {
    if (closed || lifetime.aborted) return;
    closed = true;
    removeFromStack(overlay);
    events.abort();
    overlay.classList.add('is-closing');
    panel.inert = true;
    if (previous instanceof HTMLElement) previous.focus({ preventScroll: true });
    onClose();
    closeTimer = window.setTimeout(dispose, 200);
  };

  lifetime.addEventListener('abort', dispose, { once: true });
  overlay.addEventListener(
    'click',
    (event) => {
      if (event.target === overlay && canDismiss()) close();
    },
    { signal: events.signal },
  );
  window.addEventListener(
    'keydown',
    (event) => {
      if (openModalStack[openModalStack.length - 1] !== overlay) return;
      if (event.key === 'Escape' && !event.isComposing && event.keyCode !== 229) {
        event.preventDefault();
        event.stopImmediatePropagation();
        if (canDismiss()) close();
      } else if (event.key === 'Tab') {
        const controls = Array.from(panel.querySelectorAll<HTMLElement>(FOCUSABLE)).filter(
          (control) => control.offsetParent !== null,
        );
        const first = controls[0];
        const last = controls[controls.length - 1];
        const active = document.activeElement;
        if (!first || !last) {
          event.preventDefault();
        } else if (
          !panel.contains(active) ||
          (event.shiftKey && (active === first || active === panel))
        ) {
          event.preventDefault();
          (event.shiftKey ? last : first).focus();
        } else if (!event.shiftKey && active === last) {
          event.preventDefault();
          first.focus();
        }
      }
    },
    { capture: true, signal: events.signal },
  );
  openModalStack.push(overlay);
  parent.insertBefore(overlay, before);
  panel.focus({ preventScroll: true });
  return close;
}

export interface ConfirmModalOptions {
  overlay: HTMLElement;
  parent: HTMLElement;
  signal: AbortSignal;
  before?: Node | null;
  cancelSelector: string;
  confirmSelector: string;
  onConfirm: () => void;
  onClose: () => void;
}

export function mountConfirmModal({
  overlay,
  parent,
  signal,
  before = null,
  cancelSelector,
  confirmSelector,
  onConfirm,
  onClose,
}: ConfirmModalOptions) {
  const close = mountModal(overlay, parent, signal, onClose, before);
  overlay.querySelector(cancelSelector)!.addEventListener('click', close);
  overlay.querySelector(confirmSelector)!.addEventListener('click', () => {
    close();
    onConfirm();
  });
  return close;
}

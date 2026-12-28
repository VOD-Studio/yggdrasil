export type ToastTone = 'info' | 'success' | 'danger';

export function showToast(message: string, tone: ToastTone = 'success') {
  const target = document.querySelector('[data-note-toasts]')!;
  const template = document.querySelector<HTMLTemplateElement>(`[data-note-toast="${tone}"]`)!;
  const node = template.content.firstElementChild!.cloneNode(true) as HTMLElement;
  node.querySelector('.toast-message')!.textContent = message;
  target.append(node);
  while (target.children.length > 3) target.firstElementChild?.remove();
  const dismiss = () => {
    if (node.dataset.leaving) return;
    node.dataset.leaving = 'true';
    window.setTimeout(() => node.remove(), 180);
  };
  node.querySelector('button')!.addEventListener('click', dismiss);
  window.setTimeout(dismiss, tone === 'danger' ? 6000 : 3600);
}

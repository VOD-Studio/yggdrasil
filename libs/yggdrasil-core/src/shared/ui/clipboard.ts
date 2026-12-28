export async function copyText(
  text: string,
  fallbackRoot: HTMLElement = document.body,
): Promise<boolean> {
  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // 回退到离屏 textarea 复制。
  }
  const current = document.activeElement;
  const field = document.createElement('textarea');
  field.value = text;
  field.style.position = 'fixed';
  field.style.opacity = '0';
  fallbackRoot.append(field);
  field.select();
  const copied = document.execCommand('copy');
  field.remove();
  if (current instanceof HTMLElement) current.focus({ preventScroll: true });
  return copied;
}

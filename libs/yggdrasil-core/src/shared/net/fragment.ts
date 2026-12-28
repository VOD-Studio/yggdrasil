export interface FragmentOptions extends RequestInit {
  /** 允许跟随重定向（默认 false，后台片段避免静默落入登录页）。 */
  allowRedirect?: boolean;
  /** 请求失败或节点缺失时的错误文案。 */
  errorMessage?: string;
}

export async function fetchHtmlDocument(
  url: string | URL,
  options: FragmentOptions = {},
): Promise<DocumentFragment> {
  const { allowRedirect = false, errorMessage = '服务暂时不可用', ...init } = options;
  const response = await fetch(url, init);
  if (!response.ok || (!allowRedirect && response.redirected)) throw new Error(errorMessage);
  const template = document.createElement('template');
  template.innerHTML = await response.text();
  init.signal?.throwIfAborted();
  return template.content;
}

export async function fetchHtmlFragment<T extends Element = HTMLElement>(
  url: string | URL,
  selector: string,
  options: FragmentOptions = {},
): Promise<T> {
  const content = await fetchHtmlDocument(url, options);
  const node = content.querySelector<T>(selector);
  if (!node) throw new Error(options.errorMessage ?? '服务暂时不可用');
  return node;
}

export function formatActionError(action: string, error: unknown): string {
  return error instanceof Error && error.message
    ? `${action}：${error.message}`
    : `${action}，请稍后再试`;
}

export const ALLOWED_IMAGE_TYPES = ['image/jpeg', 'image/png', 'image/gif', 'image/webp'] as const;
export const MAX_IMAGE_BYTES = 5 * 1024 * 1024;

export function validateImageFile(file: File): string | null {
  if (!(ALLOWED_IMAGE_TYPES as readonly string[]).includes(file.type)) {
    return '不支持的文件类型（仅 JPEG / PNG / GIF / WebP）';
  }
  if (file.size > MAX_IMAGE_BYTES) return '大小超过 5MB 限制';
  return null;
}

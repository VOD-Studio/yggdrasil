const authorKey = 'yggdrasil-comment-author';
const pendingKey = 'yggdrasil-pending-comments';
const retention = 7 * 24 * 60 * 60 * 1000;

export interface AuthorInfo {
  name: string;
  email: string;
  url: string;
}

export interface PendingComment {
  id: string;
  parent_id: string | null;
  depth: number;
  author_name: string;
  author_url: string | null;
  avatar_url: string;
  content_md: string;
  created_at: string;
  stored_at: string;
}

type PendingMap = Record<string, PendingComment[]>;

export function parseCommentJson<T>(text: string): T {
  return JSON.parse(text, (key, value, context?: { source?: string }) => {
    if (
      (key === 'id' || key === 'parent_id' || key === 'comment_id') &&
      typeof value === 'number'
    ) {
      return context?.source ?? String(value);
    }
    return value;
  });
}

export function commentJson(value: object): string {
  // 原评论协议和本地存储使用 JSON 整数。保留字符串内的 id 文本及整数原值。
  return JSON.stringify(value).replace(/"(id|parent_id|comment_id)":"(-?\d+)"/g, '"$1":$2');
}

export function readAuthor(): AuthorInfo {
  try {
    const raw = JSON.parse(localStorage.getItem(authorKey) ?? 'null') as Partial<AuthorInfo> | null;
    if (typeof raw?.name === 'string' && typeof raw.email === 'string') {
      return { name: raw.name, email: raw.email, url: typeof raw.url === 'string' ? raw.url : '' };
    }
  } catch {
    // 禁用存储或旧值损坏时从空白表单开始。
  }
  return { name: '', email: '', url: '' };
}

export function saveAuthor(author: AuthorInfo) {
  try {
    localStorage.setItem(authorKey, JSON.stringify(author));
  } catch {
    // 浏览器禁用存储时仍可提交评论。
  }
}

function readPending(): PendingMap {
  try {
    const pending = parseCommentJson<PendingMap | null>(localStorage.getItem(pendingKey) ?? 'null');
    if (!pending || typeof pending !== 'object' || Array.isArray(pending)) return {};
    const now = Date.now();
    return Object.fromEntries(
      Object.entries(pending)
        .filter(([, items]) => Array.isArray(items))
        .map(([id, items]) => [
          id,
          items.filter(
            (item) =>
              item &&
              typeof item.id === 'string' &&
              /^\d+$/.test(item.id) &&
              typeof item.content_md === 'string' &&
              now - Date.parse(item.stored_at) <= retention,
          ),
        ])
        .filter(([, items]) => items.length),
    );
  } catch {
    return {};
  }
}

function writePending(pending: PendingMap) {
  try {
    localStorage.setItem(pendingKey, commentJson(pending));
  } catch {
    // 当前页面仍会显示已提交的待审核评论。
  }
}

export function loadPending(post: string): PendingComment[] {
  const pending = readPending();
  writePending(pending);
  return pending[post] ?? [];
}

export function savePending(post: string, comment: PendingComment) {
  const pending = readPending();
  const entries = pending[post] ?? [];
  if (entries.some(({ id }) => id === comment.id)) return;
  pending[post] = [...entries, comment];
  writePending(pending);
}

export function removePending(post: string, ids: Set<string>) {
  const pending = readPending();
  const entries = pending[post]?.filter(({ id }) => !ids.has(id)) ?? [];
  if (entries.length) pending[post] = entries;
  else delete pending[post];
  writePending(pending);
}

export function relativeCommentTime(created: string): string {
  const seconds = Math.floor((Date.now() - Date.parse(created)) / 1000);
  if (!Number.isFinite(seconds) || seconds < 60) return '刚刚';
  if (seconds < 3600) return `${Math.floor(seconds / 60)} 分钟前`;
  if (seconds < 86400) return `${Math.floor(seconds / 3600)} 小时前`;
  if (seconds < 30 * 86400) return `${Math.floor(seconds / 86400)} 天前`;
  return created.slice(0, 10);
}

import { initArticleComments } from './article-comments';
import { loadBrowserLibrary } from './browser-library';
import { queueHomeReturn } from './home-history';

window.__loadBrowserLibrary = loadBrowserLibrary;

const comments = document.querySelector<HTMLElement>('[data-post-comments]');
if (comments) initArticleComments(comments);

document.querySelector('[data-vt-return]')?.addEventListener('click', (event) => {
  if (
    !(event instanceof MouseEvent) ||
    event.button ||
    event.metaKey ||
    event.ctrlKey ||
    event.shiftKey ||
    event.altKey
  )
    return;
  try {
    queueHomeReturn(location.pathname);
  } catch {
    // 浏览器禁用会话存储时，普通返回链接仍可使用。
  }
});

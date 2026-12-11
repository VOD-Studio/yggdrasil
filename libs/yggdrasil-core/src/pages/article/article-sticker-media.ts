import { COMMENT_STICKER_PATH } from '@yggdrasil/shared';

const stickerMarkdown = /\\[^\n]|(`+)(?!`)[^\n]*?(?<!`)\1(?!`)|!\[((?:\\.|[^\]\\])*)\]\(([^)]+)\)/g;

/** 待审核列表仍是本地纯文字预览，只还原编辑器输出的站内表情。 */
export function appendPendingComment(body: HTMLElement, markdown: string) {
  let fence = '';
  for (const [index, line] of markdown.split('\n').entries()) {
    if (index) body.append(document.createElement('br'));
    const marker = line.match(/^ {0,3}(`{3,}|~{3,})(.*)$/);
    if (fence || marker || /^(?: {4}|\t)/.test(line)) {
      if (!fence && marker) fence = marker[1];
      else if (marker?.[1].startsWith(fence) && !marker[2].trim()) fence = '';
      body.append(line);
      continue;
    }

    let offset = 0;
    for (const match of line.matchAll(stickerMarkdown)) {
      const [, , alt, src] = match;
      if (!src || !COMMENT_STICKER_PATH.test(src)) continue;
      body.append(line.slice(offset, match.index));
      const image = document.createElement('img');
      image.dataset.commentSticker = '';
      image.width = 48;
      image.height = 48;
      image.alt = alt.replace(/\\([[\]\\])/g, '$1');
      image.loading = 'lazy';
      image.decoding = 'async';
      image.src = src;
      body.append(image);
      offset = match.index + match[0].length;
    }
    body.append(line.slice(offset));
  }
}

export function mountCommentStickerMotion(list: HTMLElement, signal: AbortSignal) {
  const reduced = matchMedia('(prefers-reduced-motion: reduce)');
  const selector = 'img[data-sticker-motion]';
  const tracked = new Set<HTMLImageElement>();
  const observer = new IntersectionObserver(
    (entries) => {
      if (reduced.matches) return;
      for (const { target, intersectionRatio } of entries) {
        if (intersectionRatio < 0.1 || !list.contains(target)) continue;
        observer.unobserve(target);
        const image = target as HTMLImageElement;
        const poster = image.getAttribute('src')!;
        const motion = image.dataset.stickerMotion!;
        image.addEventListener(
          'error',
          () => {
            if (image.getAttribute('src') === motion) image.src = poster;
          },
          { once: true, signal },
        );
        image.src = motion;
      }
    },
    { threshold: 0.1 },
  );

  function sync() {
    for (const image of tracked) {
      if (list.contains(image)) continue;
      observer.unobserve(image);
      tracked.delete(image);
    }
    if (reduced.matches) return;
    for (const image of list.querySelectorAll<HTMLImageElement>(selector)) {
      if (tracked.has(image)) continue;
      tracked.add(image);
      observer.observe(image);
    }
  }

  reduced.addEventListener(
    'change',
    () => {
      if (reduced.matches) {
        observer.disconnect();
        tracked.clear();
        for (const image of list.querySelectorAll<HTMLImageElement>(selector)) {
          const motion = image.dataset.stickerMotion!;
          if (image.getAttribute('src') === motion)
            image.src = motion.replace(/\.motion\.webp$/, '.webp');
        }
      } else {
        sync();
      }
    },
    { signal },
  );
  signal.addEventListener('abort', () => observer.disconnect(), { once: true });
  return sync;
}

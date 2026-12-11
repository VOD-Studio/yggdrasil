import { Node } from '@tiptap/core';
import { COMMENT_STICKER_PATH } from '@yggdrasil/shared';
import { UploadImage } from './upload-image';

export const CommentSticker = Node.create({
  name: 'commentSticker',
  inline: true,
  group: 'inline',
  atom: true,

  addAttributes() {
    return { src: { default: null }, alt: { default: '' } };
  },

  parseHTML() {
    return [
      {
        tag: 'img[data-comment-sticker][src]',
        priority: 60,
        getAttrs: (image) =>
          COMMENT_STICKER_PATH.test(image.getAttribute('src') ?? '') ? null : false,
      },
    ];
  },

  renderHTML({ HTMLAttributes }) {
    return ['img', { ...HTMLAttributes, 'data-comment-sticker': '', width: 48, height: 48 }];
  },

  renderMarkdown({ attrs }) {
    const { src, alt } = attrs ?? {};
    const label = String(alt ?? '')
      .replace(/[[\]\\]/g, '\\$&')
      .replace(/[\r\n]/g, ' ');
    return COMMENT_STICKER_PATH.test(src) ? `![${label}](${src})` : label;
  },
});

// 两种图片共用 Markdown 的 image token，只有站内表情进入行内节点。
export const CommentUploadImage = UploadImage.extend({
  parseMarkdown(token, helpers) {
    if (COMMENT_STICKER_PATH.test(token.href ?? '')) {
      return helpers.createNode(CommentSticker.name, { src: token.href, alt: token.text });
    }
    return this.parent?.(token, helpers) ?? [];
  },
});

// @vitest-environment happy-dom

import { expect, it } from 'vitest';
import { CommentSticker, CommentUploadImage } from './comment-sticker';
import { makeMarkdownEditor } from './test-helpers';

it('恢复原光标处的行内表情并保留普通图片节点', () => {
  const editor = makeMarkdownEditor(CommentUploadImage, CommentSticker);
  const markdown = '前![Neko 001](/images/stickers/neko-emotes-hd/001.webp)后';
  try {
    editor.commands.setContent(`${markdown}\n\n![照片](/uploads/photo.webp)`, {
      contentType: 'markdown',
    });
    expect(editor.state.doc.firstChild?.child(1).type.name).toBe(CommentSticker.name);
    expect(editor.state.doc.child(1).type.name).toBe('image');
    expect(editor.getMarkdown().trimEnd()).toBe(`${markdown}\n\n![照片](/uploads/photo.webp)`);
  } finally {
    editor.destroy();
  }
});

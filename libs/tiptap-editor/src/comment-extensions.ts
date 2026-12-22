import type { AnyExtension, EditorOptions } from '@tiptap/core';
import { CodeBlock } from '@tiptap/extension-code-block';
import { Placeholder } from '@tiptap/extension-placeholder';
import { Markdown } from '@tiptap/markdown';
import StarterKit from '@tiptap/starter-kit';
import { CodeBlockBackspaceFix } from './code-block-backspace-fix';
import { CodeBlockIndent } from './code-block-indent';
import { CodeBlockSelectAll } from './code-block-select-all';
import { CommentBubbleMenu } from './comment-bubble-menu';
import { CommentSticker, CommentUploadImage } from './comment-sticker';
import { imageFileHandler, LINK_OPTIONS } from './editor-shared-extensions';
import { CodeBlockHighlight } from './highlighted-code-block';
import { DisplayMath, InlineMath } from './math';
import type { UploadCoordinator } from './upload-coordinator';

export function buildCommentExtensions(
  getCoordinator: () => UploadCoordinator | null,
  placeholder = '写下你的想法…',
): AnyExtension[] {
  return [
    StarterKit.configure({
      heading: false,
      horizontalRule: false,
      link: LINK_OPTIONS,
      codeBlock: false,
    }),
    Markdown,
    InlineMath,
    DisplayMath,
    CodeBlock,
    CodeBlockHighlight,
    CodeBlockBackspaceFix,
    CodeBlockSelectAll,
    CodeBlockIndent,
    CommentUploadImage,
    CommentSticker,
    imageFileHandler(getCoordinator),
    Placeholder.configure({ placeholder }),
    CommentBubbleMenu,
  ];
}

export const commentEditorProps: EditorOptions['editorProps'] = {
  attributes: {
    role: 'textbox',
    'aria-label': '评论内容',
    'aria-multiline': 'true',
  },
};

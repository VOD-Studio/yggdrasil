import { Editor, type Extensions } from '@tiptap/core';
import { Markdown } from '@tiptap/markdown';
import StarterKit from '@tiptap/starter-kit';
import { afterEach } from 'vitest';
import { buildExtensions } from './editor-extensions';

export function makeMarkdownEditor(...extensions: Extensions): Editor {
  return new Editor({
    element: document.body,
    extensions: [StarterKit.configure({ heading: { levels: [1, 2, 3] } }), Markdown, ...extensions],
    content: '',
  });
}

/** 文章编辑器夹具。每次载入替换上一实例，测试结束时回收。 */
export function markdownLoader(element: () => HTMLElement = () => document.body) {
  let editor: Editor | undefined;
  afterEach(() => {
    editor?.destroy();
    editor = undefined;
  });
  return (markdown: string): Editor => {
    editor?.destroy();
    editor = new Editor({
      element: element(),
      extensions: buildExtensions({ getCoordinator: () => null }),
      content: '',
    });
    editor.commands.setContent(markdown, { contentType: 'markdown', emitUpdate: false });
    return editor;
  };
}

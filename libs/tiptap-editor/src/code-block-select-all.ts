import { Extension } from '@tiptap/core';
import { TextSelection } from '@tiptap/pm/state';
import { CODE_BLOCK_NODE_NAME, resolveSelection } from './code-block-indent';

/**
 * 代码块内两段全选：
 * - 光标或部分选区位于同一个 codeBlock 内时，首次 Mod-a（Windows/Linux 为 Ctrl+A，
 *   macOS 为 Cmd+A）只选中当前代码块的全部文本；
 * - 整个代码块已被选中（或代码块为空、选区跨块、不在代码块内）时，返回 false 交给
 *   Tiptap 默认 Keymap 的 Mod-a 扩展为全选整篇文档。
 */
export const CodeBlockSelectAll = Extension.create({
  name: 'codeBlockSelectAll',

  addKeyboardShortcuts() {
    return {
      'Mod-a': ({ editor }) => {
        const { doc } = editor.state;
        const { from, to } = resolveSelection(editor.view);
        const $from = doc.resolve(from);
        const $to = doc.resolve(to);
        if (!$from.sameParent($to) || $from.parent.type.name !== CODE_BLOCK_NODE_NAME) {
          return false;
        }
        const start = $from.start();
        const end = $from.end();
        if (from === start && to === end) {
          return false;
        }
        return editor.commands.command(({ tr, dispatch }) => {
          if (dispatch) {
            tr.setSelection(TextSelection.create(tr.doc, start, end));
          }
          return true;
        });
      },
    };
  },
});

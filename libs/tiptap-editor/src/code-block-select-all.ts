import { Extension } from '@tiptap/core';
import { TextSelection } from '@tiptap/pm/state';
import type { EditorView } from '@tiptap/pm/view';

const CODE_BLOCK_NODE_NAME = 'codeBlock';

/**
 * 读取当前有效选区范围。
 *
 * 在 Chromium 等浏览器中，点击代码块后原生 DOM 选区会立刻落入 `<code>`，
 * 但 `selectionchange` 是异步派发的；如果用户紧接着在下一刻按下 Ctrl/Cmd+A，
 * `view.state.selection` 可能还停留在点击前的旧位置。此时若编辑器已聚焦且
 * 原生 DOM 选区落在合法的文本块内，则以 DOM 选区对应的文档位置为准；
 * 若 DOM 选区因高亮重建漂移到容器节点（非 textblock），则回退到 `view.state.selection`。
 */
function resolveSelectionRange(view: EditorView): { from: number; to: number } {
  const { selection, doc } = view.state;
  if (!view.hasFocus()) {
    return { from: selection.from, to: selection.to };
  }
  const domSel = view.dom.ownerDocument.getSelection();
  if (
    !domSel?.anchorNode ||
    !domSel.focusNode ||
    !view.dom.contains(domSel.anchorNode) ||
    !view.dom.contains(domSel.focusNode)
  ) {
    return { from: selection.from, to: selection.to };
  }
  try {
    const anchor = view.posAtDOM(domSel.anchorNode, domSel.anchorOffset);
    const head = view.posAtDOM(domSel.focusNode, domSel.focusOffset);
    const domFrom = Math.min(anchor, head);
    const domTo = Math.max(anchor, head);
    if (domFrom !== selection.from || domTo !== selection.to) {
      const $domFrom = doc.resolve(domFrom);
      const $domTo = doc.resolve(domTo);
      if ($domFrom.parent.isTextblock && $domTo.parent.isTextblock) {
        return { from: domFrom, to: domTo };
      }
    }
  } catch {
    // 非 ProseMirror 管理的 DOM 节点（如工具栏）会抛 RangeError，安全回退。
  }
  return { from: selection.from, to: selection.to };
}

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
        const { from, to } = resolveSelectionRange(editor.view);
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

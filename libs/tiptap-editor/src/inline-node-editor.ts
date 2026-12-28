import type { Editor } from '@tiptap/core';
import type { Node as PMNode } from '@tiptap/pm/model';

export interface InlineTextareaEditorOptions {
  container: HTMLElement;
  previewEl: HTMLElement;
  hiddenClass: string;
  textareaClass: string;
  placeholder: string;
  rows: number;
  attrName: string;
  getNode: () => PMNode;
  editor: Editor;
  getPos?: () => number | undefined;
  onFallbackCommit: (next: string) => void;
  onClose: () => void;
}

/** 打开原子节点（公式 / 脚注定义）的双击源码编辑框：Ctrl/Cmd+Enter 或失焦提交、Esc 放弃。 */
export function openInlineTextareaEditor(opts: InlineTextareaEditorOptions): HTMLTextAreaElement {
  const ta = document.createElement('textarea');
  ta.className = opts.textareaClass;
  ta.value = (opts.getNode().attrs[opts.attrName] as string) ?? '';
  ta.rows = opts.rows;
  ta.spellcheck = false;
  ta.placeholder = opts.placeholder;

  opts.previewEl.classList.add(opts.hiddenClass);
  opts.container.appendChild(ta);
  ta.focus();
  ta.setSelectionRange(ta.value.length, ta.value.length);

  let active = true;
  const finish = () => {
    active = false;
    ta.remove();
    opts.previewEl.classList.remove(opts.hiddenClass);
    opts.onClose();
  };

  const commit = () => {
    if (!active) return;
    const next = ta.value;
    finish();
    const pos = opts.getPos?.();
    if (pos !== undefined) {
      const expectedType = opts.getNode().type;
      opts.editor
        .chain()
        .focus()
        .command(({ tr, state }) => {
          const target = state.doc.nodeAt(pos);
          if (!target || target.type !== expectedType) return false;
          tr.setNodeMarkup(pos, undefined, { ...target.attrs, [opts.attrName]: next });
          return true;
        })
        .run();
    } else {
      opts.onFallbackCommit(next);
    }
  };

  ta.addEventListener('keydown', (ev) => {
    if (ev.key === 'Enter' && (ev.metaKey || ev.ctrlKey)) {
      ev.preventDefault();
      commit();
    } else if (ev.key === 'Escape') {
      ev.preventDefault();
      finish();
    }
  });
  ta.addEventListener('blur', commit);
  return ta;
}

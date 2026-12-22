import { Editor } from '@tiptap/core';
import { AllSelection, TextSelection } from '@tiptap/pm/state';
import { describe, expect, it } from 'vitest';
import { CodeBlockSelectAll } from './code-block-select-all';
import { buildCommentExtensions } from './comment-extensions';
import { buildExtensions } from './editor-extensions';

function createFullEditor(markdown: string): Editor {
  const el = document.createElement('div');
  document.body.appendChild(el);
  const editor = new Editor({
    element: el,
    extensions: buildExtensions({ getCoordinator: () => null }),
  });
  editor.commands.setContent(markdown, { contentType: 'markdown' });
  return editor;
}

function createCommentEditor(markdown: string): Editor {
  const el = document.createElement('div');
  document.body.appendChild(el);
  const editor = new Editor({
    element: el,
    extensions: buildCommentExtensions(() => null),
  });
  editor.commands.setContent(markdown, { contentType: 'markdown' });
  return editor;
}

function pressKey(editor: Editor, init: KeyboardEventInit): boolean {
  return Boolean(
    editor.view.someProp('handleKeyDown', (f) =>
      f(editor.view, new KeyboardEvent('keydown', init)),
    ),
  );
}

function pressCtrlA(editor: Editor): boolean {
  return pressKey(editor, { key: 'a', code: 'KeyA', keyCode: 65, ctrlKey: true });
}

function findCodeBlockRange(
  editor: Editor,
  index = 0,
): { start: number; end: number; text: string } {
  let seen = 0;
  let found: { start: number; end: number; text: string } | null = null;
  editor.state.doc.descendants((node, pos) => {
    if (node.type.name === 'codeBlock') {
      if (seen === index) {
        found = { start: pos + 1, end: pos + 1 + node.content.size, text: node.textContent };
      }
      seen += 1;
    }
  });
  if (!found) throw new Error(`codeBlock #${index} not found`);
  return found;
}

function destroyEditor(editor: Editor): void {
  const parent = editor.view.dom.parentElement;
  editor.destroy();
  parent?.remove();
}

describe('CodeBlockSelectAll', () => {
  it('光标在代码块内：第一次 Ctrl+A 全选代码块，第二次扩展为全选整篇文档', () => {
    const editor = createFullEditor('前一段\n\n```ts\nconst a = 1;\nconst b = 2;\n```\n\n后一段');
    const block = findCodeBlockRange(editor);

    // 把光标放在代码块中间
    editor.commands.setTextSelection(block.start + 5);
    expect(pressCtrlA(editor)).toBe(true);
    expect(editor.state.selection instanceof AllSelection).toBe(false);
    expect(editor.state.selection.from).toBe(block.start);
    expect(editor.state.selection.to).toBe(block.end);

    // 再按一次 Ctrl+A 扩展为全选文档
    expect(pressCtrlA(editor)).toBe(true);
    expect(editor.state.selection instanceof AllSelection).toBe(true);
    expect(editor.state.selection.from).toBe(0);
    expect(editor.state.selection.to).toBe(editor.state.doc.content.size);

    // 第三次仍维持整篇文档全选
    expect(pressCtrlA(editor)).toBe(true);
    expect(editor.state.selection instanceof AllSelection).toBe(true);

    destroyEditor(editor);
  });

  it('代码块内存在部分选区（正向或反向）：先扩展到整个代码块，再扩展到全文', () => {
    const editor = createFullEditor('前一段\n\n```js\nhello world\n```\n\n后一段');
    const block = findCodeBlockRange(editor);

    // 正向部分选区
    editor.commands.setTextSelection({ from: block.start + 1, to: block.start + 5 });
    expect(pressCtrlA(editor)).toBe(true);
    expect(editor.state.selection.from).toBe(block.start);
    expect(editor.state.selection.to).toBe(block.end);

    // 反向部分选区（anchor > head）
    const reversePartial = TextSelection.create(editor.state.doc, block.end - 1, block.start + 2);
    editor.view.dispatch(editor.state.tr.setSelection(reversePartial));
    expect(pressCtrlA(editor)).toBe(true);
    expect(editor.state.selection instanceof AllSelection).toBe(false);
    expect(editor.state.selection.from).toBe(block.start);
    expect(editor.state.selection.to).toBe(block.end);

    // 反向全选代码块后再按 Ctrl+A 直接扩展到全文
    const reverseFull = TextSelection.create(editor.state.doc, block.end, block.start);
    editor.view.dispatch(editor.state.tr.setSelection(reverseFull));
    expect(pressCtrlA(editor)).toBe(true);
    expect(editor.state.selection instanceof AllSelection).toBe(true);

    destroyEditor(editor);
  });

  it('空代码块内按 Ctrl+A 直接全选整篇文档', () => {
    const editor = createFullEditor('前一段\n\n```txt\n\n```\n\n后一段');
    const block = findCodeBlockRange(editor);
    expect(block.start).toBe(block.end);

    editor.commands.setTextSelection(block.start);
    expect(pressCtrlA(editor)).toBe(true);
    expect(editor.state.selection instanceof AllSelection).toBe(true);

    destroyEditor(editor);
  });

  it('普通段落内按 Ctrl+A 一次即全选整篇文档', () => {
    const editor = createFullEditor('前一段\n\n```ts\nconst x = 1;\n```\n\n后一段');
    editor.commands.setTextSelection(2);

    expect(pressCtrlA(editor)).toBe(true);
    expect(editor.state.selection instanceof AllSelection).toBe(true);

    destroyEditor(editor);
  });

  it('跨节点选区（跨段落或跨两个代码块）按 Ctrl+A 直接扩展到全文', () => {
    const editor = createFullEditor('前一段\n\n```ts\nblock1\n```\n\n```ts\nblock2\n```\n\n后一段');
    const first = findCodeBlockRange(editor, 0);
    const second = findCodeBlockRange(editor, 1);

    // 跨前一段与第一个代码块
    editor.commands.setTextSelection({ from: 2, to: first.start + 3 });
    expect(pressCtrlA(editor)).toBe(true);
    expect(editor.state.selection instanceof AllSelection).toBe(true);

    // 跨第一个代码块与第二个代码块
    editor.commands.setTextSelection({ from: first.start + 2, to: second.start + 2 });
    expect(pressCtrlA(editor)).toBe(true);
    expect(editor.state.selection instanceof AllSelection).toBe(true);

    destroyEditor(editor);
  });

  it('嵌套在引用块或折叠块内的代码块同样支持两段全选', () => {
    const editor = createFullEditor(
      '外部段落\n\n> ```python\n> print(1)\n> print(2)\n> ```\n\n<details>\n<summary>展开</summary>\n\n```sh\necho hi\n```\n\n</details>',
    );
    const inQuote = findCodeBlockRange(editor, 0);
    const inDetails = findCodeBlockRange(editor, 1);

    editor.commands.setTextSelection(inQuote.start + 3);
    expect(pressCtrlA(editor)).toBe(true);
    expect(editor.state.selection.from).toBe(inQuote.start);
    expect(editor.state.selection.to).toBe(inQuote.end);
    expect(pressCtrlA(editor)).toBe(true);
    expect(editor.state.selection instanceof AllSelection).toBe(true);

    editor.commands.setTextSelection(inDetails.start + 2);
    expect(pressCtrlA(editor)).toBe(true);
    expect(editor.state.selection.from).toBe(inDetails.start);
    expect(editor.state.selection.to).toBe(inDetails.end);
    expect(pressCtrlA(editor)).toBe(true);
    expect(editor.state.selection instanceof AllSelection).toBe(true);

    destroyEditor(editor);
  });

  it('首次全选代码块后删除，只清空代码块内容并保留外部段落', () => {
    const editor = createFullEditor('前一段\n\n```ts\nconst a = 1;\n```\n\n后一段');
    const block = findCodeBlockRange(editor);

    editor.commands.setTextSelection(block.start + 4);
    expect(pressCtrlA(editor)).toBe(true);
    expect(pressKey(editor, { key: 'Backspace' })).toBe(true);

    const updated = findCodeBlockRange(editor);
    expect(updated.text).toBe('');
    expect(editor.getMarkdown()).toContain('前一段');
    expect(editor.getMarkdown()).toContain('后一段');

    destroyEditor(editor);
  });

  it('CapsLock 开启时 Ctrl+A 仍生效，Ctrl+Shift+A 不触发全选', () => {
    const editor = createFullEditor('前一段\n\n```ts\nconst a = 1;\n```');
    const block = findCodeBlockRange(editor);

    editor.commands.setTextSelection(block.start + 2);
    // Ctrl+Shift+A 不应触发
    expect(
      pressKey(editor, { key: 'A', code: 'KeyA', keyCode: 65, ctrlKey: true, shiftKey: true }),
    ).toBe(false);
    expect(editor.state.selection.empty).toBe(true);

    // CapsLock（大写 A 但未按 Shift）应命中两段全选
    expect(
      pressKey(editor, { key: 'A', code: 'KeyA', keyCode: 65, ctrlKey: true, shiftKey: false }),
    ).toBe(true);
    expect(editor.state.selection.from).toBe(block.start);
    expect(editor.state.selection.to).toBe(block.end);

    destroyEditor(editor);
  });

  it('评论编辑器代码块同样支持两段全选', () => {
    const editor = createCommentEditor('评论正文\n\n```rs\nfn main() {}\n```');
    const block = findCodeBlockRange(editor);

    editor.commands.setTextSelection(block.start + 3);
    expect(pressCtrlA(editor)).toBe(true);
    expect(editor.state.selection.from).toBe(block.start);
    expect(editor.state.selection.to).toBe(block.end);

    expect(pressCtrlA(editor)).toBe(true);
    expect(editor.state.selection instanceof AllSelection).toBe(true);

    destroyEditor(editor);
  });

  it('切换不同代码块时互不干扰，且支持带尾随换行的多行代码块', () => {
    const editor = createFullEditor(
      '开头\n\n```ts\nline1\nline2\n\n```\n\n```py\nx = 1\n```\n\n结尾',
    );
    const first = findCodeBlockRange(editor, 0);
    const second = findCodeBlockRange(editor, 1);

    editor.commands.setTextSelection(first.start + 2);
    expect(pressCtrlA(editor)).toBe(true);
    expect(editor.state.selection.from).toBe(first.start);
    expect(editor.state.selection.to).toBe(first.end);

    // 切到第二个代码块后，首次全选仍只选中第二个代码块
    editor.commands.setTextSelection(second.start + 1);
    expect(pressCtrlA(editor)).toBe(true);
    expect(editor.state.selection instanceof AllSelection).toBe(false);
    expect(editor.state.selection.from).toBe(second.start);
    expect(editor.state.selection.to).toBe(second.end);

    expect(pressCtrlA(editor)).toBe(true);
    expect(editor.state.selection instanceof AllSelection).toBe(true);

    destroyEditor(editor);
  });

  it('DOM 选区已进入代码块但 ProseMirror 尚未同步 selectionchange 时，首次全选仍只选中代码块', () => {
    const editor = createFullEditor('前一段\n\n```ts\nconst alpha = 1;\n```\n\n后一段');
    const block = findCodeBlockRange(editor);

    // 模拟点击代码块前 ProseMirror 选区仍停留在末尾段落
    editor.commands.setTextSelection(editor.state.doc.content.size - 1);
    editor.view.dom.focus();
    const codeTextNode = editor.view.dom.querySelector('.tiptap-codeblock pre code')?.firstChild;
    expect(codeTextNode).toBeTruthy();
    const domSel = window.getSelection();
    domSel?.collapse(codeTextNode!, 3);

    expect(pressCtrlA(editor)).toBe(true);
    expect(editor.state.selection instanceof AllSelection).toBe(false);
    expect(editor.state.selection.from).toBe(block.start);
    expect(editor.state.selection.to).toBe(block.end);

    destroyEditor(editor);
  });

  it('绑定跨平台 Mod-a（Windows/Linux 为 Ctrl+A，macOS 为 Cmd+A）', () => {
    const shortcuts = CodeBlockSelectAll.config.addKeyboardShortcuts?.call({
      name: CodeBlockSelectAll.name,
      options: {},
      storage: {},
      editor: {} as Editor,
      type: null,
      parent: undefined,
    });
    expect(shortcuts).toBeDefined();
    expect(Object.keys(shortcuts!)).toEqual(['Mod-a']);
  });
});

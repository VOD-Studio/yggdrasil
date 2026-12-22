import { Editor } from '@tiptap/core';
import { TextSelection } from '@tiptap/pm/state';
import { describe, expect, it } from 'vitest';
import {
  detectIndentUnit,
  findMatchingOpenerIndent,
  shouldIncreaseIndent,
  stripTrailingComment,
} from './code-block-indent';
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

const pressEnter = (editor: Editor) =>
  pressKey(editor, { key: 'Enter', code: 'Enter', keyCode: 13 });
const pressTab = (editor: Editor) => pressKey(editor, { key: 'Tab', code: 'Tab', keyCode: 9 });
const pressShiftTab = (editor: Editor) =>
  pressKey(editor, { key: 'Tab', code: 'Tab', keyCode: 9, shiftKey: true });

function typeText(editor: Editor, text: string): boolean {
  const { from, to } = editor.state.selection;
  return Boolean(
    editor.view.someProp('handleTextInput', (f) =>
      f(editor.view, from, to, text, () => editor.state.tr.insertText(text, from, to)),
    ),
  );
}

function findCodeBlock(editor: Editor, index = 0): { start: number; end: number; text: string } {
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

/**
 * 以 `|` 标记光标位置（或 `«...»` 标记选区，不与代码中的 `[]` 冲突），
 * 在真实编辑器里对单个代码块执行按键后返回带 `|` / `«...»` 的结果文本。
 */
function runInCodeBlock(
  lang: string,
  markup: string,
  action: (editor: Editor) => void,
  variant: 'full' | 'comment' = 'full',
): string {
  const selStart = markup.indexOf('«');
  const selEnd = markup.indexOf('»');
  let raw: string;
  let fromOffset: number;
  let toOffset: number;

  if (selStart !== -1 && selEnd !== -1 && selEnd > selStart) {
    raw = markup.slice(0, selStart) + markup.slice(selStart + 1, selEnd) + markup.slice(selEnd + 1);
    fromOffset = selStart;
    toOffset = selEnd - 1;
  } else {
    const caret = markup.indexOf('|');
    if (caret === -1) throw new Error('markup must contain | or «...»');
    raw = markup.slice(0, caret) + markup.slice(caret + 1);
    fromOffset = caret;
    toOffset = caret;
  }

  const editor =
    variant === 'full'
      ? createFullEditor(`\`\`\`${lang}\n${raw}\n\`\`\``)
      : createCommentEditor(`\`\`\`${lang}\n${raw}\n\`\`\``);
  try {
    const block = findCodeBlock(editor);
    editor.commands.setTextSelection({
      from: block.start + fromOffset,
      to: block.start + toOffset,
    });
    action(editor);
    const updated = findCodeBlock(editor);
    const { from, to } = editor.state.selection;
    const relFrom = from - updated.start;
    const relTo = to - updated.start;
    if (relFrom === relTo) {
      return `${updated.text.slice(0, relFrom)}|${updated.text.slice(relFrom)}`;
    }
    return (
      updated.text.slice(0, relFrom) +
      '«' +
      updated.text.slice(relFrom, relTo) +
      '»' +
      updated.text.slice(relTo)
    );
  } finally {
    const parent = editor.view.dom.parentElement;
    editor.destroy();
    parent?.remove();
  }
}

function destroyEditor(editor: Editor): void {
  const parent = editor.view.dom.parentElement;
  editor.destroy();
  parent?.remove();
}

describe('detectIndentUnit', () => {
  it('空块按语言惯例回退（支持 runnable 完整 info string）', () => {
    expect(detectIndentUnit('', 'rust')).toBe('    ');
    expect(detectIndentUnit('', 'rust runnable')).toBe('    ');
    expect(detectIndentUnit('', 'python runnable {"timeout_secs":10}')).toBe('    ');
    expect(detectIndentUnit('', 'go')).toBe('    ');
    expect(detectIndentUnit('', 'ts')).toBe('  ');
    expect(detectIndentUnit('', 'node runnable')).toBe('  ');
    expect(detectIndentUnit('', 'bun runnable')).toBe('  ');
    expect(detectIndentUnit('', '')).toBe('  ');
  });

  it('优先从已有代码检测缩进风格（空格宽或 Tab）', () => {
    expect(detectIndentUnit('function f() {\n    return 1;\n}', 'ts')).toBe('    ');
    expect(detectIndentUnit('fn main() {\n  println!("hi");\n}', 'rust')).toBe('  ');
    expect(detectIndentUnit('func main() {\n\tfmt.Println("hi")\n}', 'go')).toBe('\t');
    // 起始层级较深时按行间增量推断缩进单位
    expect(detectIndentUnit('      outer();\n        inner();', 'rust')).toBe('  ');
    // JSDoc 的 1 空格星号对齐行不干扰缩进检测
    expect(detectIndentUnit('/**\n * doc\n */\nfunction f() {}', 'ts')).toBe('  ');
  });
});

describe('stripTrailingComment & shouldIncreaseIndent', () => {
  it('忽略注释末尾的冒号与括号，保留行内注释前的真实开括号', () => {
    expect(stripTrailingComment('    // 例如:', 'rust').trim()).toBe('');
    expect(shouldIncreaseIndent('    // 例如:', 'rust')).toBe(false);
    expect(shouldIncreaseIndent('    # 注意:', 'python')).toBe(false);
    expect(shouldIncreaseIndent('    -- 说明:', 'sql')).toBe(false);

    expect(shouldIncreaseIndent('if let Some(v) = x { // 注释', 'rust')).toBe(true);
    expect(shouldIncreaseIndent("fn foo<'a>(x: &'a str) { // 生命周期", 'rust')).toBe(true);
    expect(shouldIncreaseIndent('def foo(): # 注释', 'python')).toBe(true);
  });

  it('识别开括号、单冒号、箭头与非空 HTML 标签，排除 ::、:= 与空标签', () => {
    expect(shouldIncreaseIndent('fn main() {', 'rust')).toBe(true);
    expect(shouldIncreaseIndent('const xs = [', 'ts')).toBe(true);
    expect(shouldIncreaseIndent('call(', 'ts')).toBe(true);
    expect(shouldIncreaseIndent('    case 1:', 'ts')).toBe(true);
    expect(shouldIncreaseIndent('    Some(v) =>', 'rust')).toBe(true);
    expect(shouldIncreaseIndent('  <section class="a">', 'html')).toBe(true);

    expect(shouldIncreaseIndent('use std::', 'rust')).toBe(false);
    expect(shouldIncreaseIndent('x :=', 'go')).toBe(false);
    expect(shouldIncreaseIndent('const url = "https://example.com:";', 'ts')).toBe(false);
    expect(shouldIncreaseIndent('  <br>', 'html')).toBe(false);
    expect(shouldIncreaseIndent('  <Card />', 'tsx')).toBe(false);
  });
});

describe('CodeBlockIndent - Enter 自动缩进', () => {
  it('继承当前行空格或 Tab 缩进', () => {
    expect(
      runInCodeBlock('rust', 'fn main() {\n    let x = 1;|', (e) => {
        expect(pressEnter(e)).toBe(true);
      }),
    ).toBe('fn main() {\n    let x = 1;\n    |');

    expect(
      runInCodeBlock('go', 'func main() {\n\tfmt.Println(1)|', (e) => {
        expect(pressEnter(e)).toBe(true);
      }),
    ).toBe('func main() {\n\tfmt.Println(1)\n\t|');
  });

  it('可运行代码块在开括号/冒号后自动加一级缩进', () => {
    expect(
      runInCodeBlock('rust runnable', 'fn main() {|', (e) => {
        expect(pressEnter(e)).toBe(true);
      }),
    ).toBe('fn main() {\n    |');

    expect(
      runInCodeBlock('python runnable {"timeout_secs":10}', 'def greet():|', (e) => {
        expect(pressEnter(e)).toBe(true);
      }),
    ).toBe('def greet():\n    |');

    expect(
      runInCodeBlock('node runnable', 'function run() {|', (e) => {
        expect(pressEnter(e)).toBe(true);
      }),
    ).toBe('function run() {\n  |');
  });

  it('成对括号与标签中间回车自动展开为三行', () => {
    expect(
      runInCodeBlock('rust runnable', 'fn main() {|}', (e) => {
        expect(pressEnter(e)).toBe(true);
      }),
    ).toBe('fn main() {\n    |\n}');

    expect(
      runInCodeBlock('rust', '    if cond { | }', (e) => {
        expect(pressEnter(e)).toBe(true);
      }),
    ).toBe('    if cond {\n        |\n    }');

    expect(
      runInCodeBlock('ts', '  const list = [|];', (e) => {
        expect(pressEnter(e)).toBe(true);
      }),
    ).toBe('  const list = [\n    |\n  ];');

    expect(
      runInCodeBlock('html', '  <div>|</div>', (e) => {
        expect(pressEnter(e)).toBe(true);
      }),
    ).toBe('  <div>\n    |\n  </div>');

    // 注释中的成对括号不触发三行展开
    expect(
      runInCodeBlock('ts', '  // {|}', (e) => {
        expect(pressEnter(e)).toBe(true);
      }),
    ).toBe('  // {\n  |}');
  });

  it('行首、缩进内、行中空白与空白缩进行回车处理正确', () => {
    // 行首按 Enter：上方留空行，下方保留原缩进
    expect(
      runInCodeBlock('rust', '|    let x = 1;', (e) => {
        expect(pressEnter(e)).toBe(true);
      }),
    ).toBe('\n    |let x = 1;');

    // 缩进内部按 Enter：不留尾随空格，下方保持完整原缩进
    expect(
      runInCodeBlock('rust', '  |  let x = 1;', (e) => {
        expect(pressEnter(e)).toBe(true);
      }),
    ).toBe('\n    |let x = 1;');

    // 行中逗号后带空格按 Enter：右半部分去除多余前导空格再对齐缩进
    expect(
      runInCodeBlock('ts', '  foo(a,| b)', (e) => {
        expect(pressEnter(e)).toBe(true);
      }),
    ).toBe('  foo(a,\n  |b)');

    // 空白缩进行回车：清理旧行空白，新行维持缩进
    expect(
      runInCodeBlock('rust', 'fn main() {\n    let x = 1;\n    |', (e) => {
        expect(pressEnter(e)).toBe(true);
      }),
    ).toBe('fn main() {\n    let x = 1;\n\n    |');
  });

  it('保留块尾连按三次回车退出代码块，且支持一步撤销', () => {
    const editor = createFullEditor('```ts\nconst a = 1;\n```');
    const block = findCodeBlock(editor);
    editor.commands.setTextSelection(block.end);

    expect(pressEnter(editor)).toBe(true);
    expect(pressEnter(editor)).toBe(true);
    expect(findCodeBlock(editor).text).toBe('const a = 1;\n\n');

    // 第三次回车交由 CodeBlock 内置 exitOnTripleEnter 退出代码块
    expect(pressEnter(editor)).toBe(true);
    expect(editor.state.selection.$from.parent.type.name).toBe('paragraph');
    expect(findCodeBlock(editor).text).toBe('const a = 1;');

    // 撤销测试：从初始文档出发，单次回车自动缩进后一次 undo 完整恢复
    const el2 = document.createElement('div');
    document.body.appendChild(el2);
    const editor2 = new Editor({
      element: el2,
      extensions: buildExtensions({ getCoordinator: () => null }),
      content: {
        type: 'doc',
        content: [
          {
            type: 'codeBlock',
            attrs: { language: 'rust' },
            content: [{ type: 'text', text: 'fn main() {}' }],
          },
        ],
      },
    });
    const block2 = findCodeBlock(editor2);
    editor2.commands.setTextSelection(block2.start + 'fn main() {'.length);
    expect(pressEnter(editor2)).toBe(true);
    expect(findCodeBlock(editor2).text).toBe('fn main() {\n    \n}');
    expect(editor2.commands.undo()).toBe(true);
    expect(findCodeBlock(editor2).text).toBe('fn main() {}');

    destroyEditor(editor);
    destroyEditor(editor2);
  });

  it('非空选区按回车替换选中内容并对齐缩进，全选整个缩进块时不留幽灵空格', () => {
    expect(
      runInCodeBlock('ts', '  const x = «old»;', (e) => {
        expect(pressEnter(e)).toBe(true);
      }),
    ).toBe('  const x = \n  |;');

    expect(
      runInCodeBlock('ts', '«  const a = 1;\n  const b = 2;»', (e) => {
        expect(pressEnter(e)).toBe(true);
      }),
    ).toBe('\n|');
  });
});

describe('CodeBlockIndent - Tab 与 Shift-Tab 缩进', () => {
  it('折叠光标 Tab 按缩进单元对齐到下一制表位', () => {
    expect(
      runInCodeBlock('rust runnable', '|fn main() {}', (e) => {
        expect(pressTab(e)).toBe(true);
      }),
    ).toBe('    |fn main() {}');

    // 4 空格语言下第 2 列按 Tab 补齐 2 空格到第 4 列
    expect(
      runInCodeBlock('rust', '  |let x = 1;', (e) => {
        expect(pressTab(e)).toBe(true);
      }),
    ).toBe('    |let x = 1;');

    expect(
      runInCodeBlock('ts', '|const x = 1;', (e) => {
        expect(pressTab(e)).toBe(true);
      }),
    ).toBe('  |const x = 1;');

    expect(
      runInCodeBlock('go', 'func main() {\n\t|fmt.Println(1)\n}', (e) => {
        expect(pressTab(e)).toBe(true);
      }),
    ).toBe('func main() {\n\t\t|fmt.Println(1)\n}');
  });

  it('单行与多行选区 Tab 缩进整行并保持选区（跳过空行与止于第 0 列的末行）', () => {
    // 单行部分选区：缩进该行而不删除选中代码
    expect(
      runInCodeBlock('ts', 'const «alpha» = 1;', (e) => {
        expect(pressTab(e)).toBe(true);
      }),
    ).toBe('  const «alpha» = 1;');

    // 多行选区含空行：非空行缩进，空行保持干净，支持连续 Tab / Shift-Tab
    expect(
      runInCodeBlock('ts', '«a\n\nb»', (e) => {
        expect(pressTab(e)).toBe(true);
        expect(pressTab(e)).toBe(true);
        expect(pressShiftTab(e)).toBe(true);
      }),
    ).toBe('«  a\n\n  b»');

    // 选区止于第 3 行第 0 列：不误缩进第 3 行
    expect(
      runInCodeBlock('ts', '«a\nb\n»c', (e) => {
        expect(pressTab(e)).toBe(true);
      }),
    ).toBe('«  a\n  b\n»c');
  });

  it('Shift-Tab 支持单行、多行、非整倍空格、Tab 与混合前导空白，无缩进时仍不切走焦点', () => {
    expect(
      runInCodeBlock('rust', '    let |x = 1;', (e) => {
        expect(pressShiftTab(e)).toBe(true);
      }),
    ).toBe('let |x = 1;');

    // 6 空格（4 空格语言）反缩进对齐到 4 空格
    expect(
      runInCodeBlock('rust', '      |let x = 1;', (e) => {
        expect(pressShiftTab(e)).toBe(true);
      }),
    ).toBe('    |let x = 1;');

    // Tab 缩进反缩进删除一个 Tab
    expect(
      runInCodeBlock('go', '\t\t|fmt.Println(1)', (e) => {
        expect(pressShiftTab(e)).toBe(true);
      }),
    ).toBe('\t|fmt.Println(1)');

    // 混合 Tab + 空格反缩进到上一档位
    expect(
      runInCodeBlock('rust', '\t  |let x = 1;', (e) => {
        expect(pressShiftTab(e)).toBe(true);
      }),
    ).toBe('\t|let x = 1;');

    // 第 0 列无缩进可减：返回 true 保持焦点在代码块内
    expect(
      runInCodeBlock('ts', '|const x = 1;', (e) => {
        expect(pressShiftTab(e)).toBe(true);
      }),
    ).toBe('|const x = 1;');
  });

  it('反向选区（anchor > head）经 Tab 与 Shift-Tab 后保持方向', () => {
    const editor = createFullEditor('```ts\nalpha\nbeta\ngamma\n```');
    const block = findCodeBlock(editor);
    const reverse = TextSelection.create(editor.state.doc, block.start + 10, block.start + 2);
    editor.view.dispatch(editor.state.tr.setSelection(reverse));

    expect(pressTab(editor)).toBe(true);
    expect(findCodeBlock(editor).text).toBe('  alpha\n  beta\ngamma');
    expect(editor.state.selection.anchor).toBeGreaterThan(editor.state.selection.head);
    expect(
      editor.state.doc.textBetween(editor.state.selection.from, editor.state.selection.to),
    ).toBe('pha\n  beta');

    expect(pressShiftTab(editor)).toBe(true);
    expect(findCodeBlock(editor).text).toBe('alpha\nbeta\ngamma');
    expect(editor.state.selection.anchor).toBeGreaterThan(editor.state.selection.head);

    destroyEditor(editor);
  });

  it('嵌套在列表、任务列表与表格单元格内的代码块优先响应代码缩进', () => {
    const listEditor = createFullEditor('- 列表项\n\n  ```ts\n  function f() {\n  ```');
    const listBlock = findCodeBlock(listEditor);
    listEditor.commands.setTextSelection(listBlock.end);
    expect(pressEnter(listEditor)).toBe(true);
    expect(findCodeBlock(listEditor).text).toBe('function f() {\n  ');
    expect(pressTab(listEditor)).toBe(true);
    expect(findCodeBlock(listEditor).text).toBe('function f() {\n    ');
    expect(pressShiftTab(listEditor)).toBe(true);
    expect(findCodeBlock(listEditor).text).toBe('function f() {\n  ');
    destroyEditor(listEditor);

    // 表格单元格内嵌套代码块
    const el = document.createElement('div');
    document.body.appendChild(el);
    const tableEditor = new Editor({
      element: el,
      extensions: buildExtensions({ getCoordinator: () => null }),
      content: {
        type: 'doc',
        content: [
          {
            type: 'table',
            content: [
              {
                type: 'tableRow',
                content: [
                  {
                    type: 'tableCell',
                    content: [
                      {
                        type: 'codeBlock',
                        attrs: { language: 'ts' },
                        content: [{ type: 'text', text: 'const x = 1;' }],
                      },
                    ],
                  },
                  {
                    type: 'tableCell',
                    content: [{ type: 'paragraph', content: [{ type: 'text', text: 'next' }] }],
                  },
                ],
              },
            ],
          },
        ],
      },
    });
    const tableBlock = findCodeBlock(tableEditor);
    tableEditor.commands.setTextSelection(tableBlock.start);
    expect(pressTab(tableEditor)).toBe(true);
    expect(findCodeBlock(tableEditor).text).toBe('  const x = 1;');
    expect(tableEditor.state.selection.$from.parent.type.name).toBe('codeBlock');
    destroyEditor(tableEditor);
  });

  it('输入闭合括号在空白缩进行自动对齐到配对开括号层级', () => {
    expect(
      runInCodeBlock(
        'rust runnable',
        'fn main() {\n    if cond {\n        foo();\n        |',
        (e) => {
          expect(typeText(e, '}')).toBe(true);
        },
      ),
    ).toBe('fn main() {\n    if cond {\n        foo();\n    }|');

    expect(
      runInCodeBlock('rust', 'fn main() {\n    let s = "{";\n    |', (e) => {
        expect(typeText(e, '}')).toBe(true);
      }),
    ).toBe('fn main() {\n    let s = "{";\n}|');

    // 无配对开括号时不拦截输入
    expect(findMatchingOpenerIndent('    let x = 1;\n', '}', 'rust')).toBeNull();
    expect(
      runInCodeBlock('rust', '    |', (e) => {
        expect(typeText(e, '}')).toBe(false);
      }),
    ).toBe('    |');
  });

  it('代码块外不拦截 Tab 与 Enter，评论编辑器同样生效', () => {
    const editor = createFullEditor('普通段落');
    editor.commands.setTextSelection(3);
    // 普通段落中 Tab 未被任何扩展消费
    expect(pressTab(editor)).toBe(false);
    destroyEditor(editor);

    // 评论编辑器代码块同样支持 Enter 自动缩进与 Tab/Shift-Tab
    expect(
      runInCodeBlock(
        'python',
        'def f():|',
        (e) => {
          expect(pressEnter(e)).toBe(true);
          expect(pressTab(e)).toBe(true);
          expect(pressShiftTab(e)).toBe(true);
        },
        'comment',
      ),
    ).toBe('def f():\n    |');
  });
});

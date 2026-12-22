import { Extension } from '@tiptap/core';
import { Plugin, PluginKey, TextSelection } from '@tiptap/pm/state';
import type { EditorView } from '@tiptap/pm/view';
import { extractLang } from './highlight';

const CODE_BLOCK_NODE_NAME = 'codeBlock';
const TAB_WIDTH = 4;
const autoDedentPluginKey = new PluginKey('codeBlockAutoDedent');

const CLOSING_TO_OPENING: Record<string, string> = {
  '}': '{',
  ']': '[',
  ')': '(',
};

/** 惯例以 4 空格缩进的语言；其余语言及未指定语言默认 2 空格。 */
const FOUR_SPACE_LANGS = new Set([
  'c',
  'cc',
  'cpp',
  'cs',
  'csharp',
  'cxx',
  'dart',
  'go',
  'golang',
  'h',
  'hpp',
  'java',
  'kotlin',
  'kt',
  'make',
  'makefile',
  'perl',
  'php',
  'ps1',
  'powershell',
  'py',
  'python',
  'r',
  'rs',
  'rust',
  'scala',
  'sql',
  'swift',
  'zig',
]);

/** 使用 `#` 作为行注释前缀的语言。 */
const HASH_COMMENT_LANGS = new Set([
  'bash',
  'conf',
  'docker',
  'dockerfile',
  'fish',
  'ini',
  'make',
  'makefile',
  'nix',
  'perl',
  'powershell',
  'ps1',
  'py',
  'python',
  'r',
  'rb',
  'ruby',
  'sh',
  'shell',
  'toml',
  'yaml',
  'yml',
  'zsh',
]);

/** 使用 `--` 作为行注释前缀的语言。 */
const DASH_COMMENT_LANGS = new Set(['ada', 'elm', 'haskell', 'hs', 'lua', 'sql']);

/** 启用尖括号标签回车缩进与成对标签展开的语言。 */
const TAG_LANGS = new Set(['astro', 'html', 'jsx', 'svelte', 'svg', 'tsx', 'vue', 'xml']);

/** HTML 空元素（不需要闭合标签，回车后不增加缩进）。 */
const VOID_HTML_TAGS = new Set([
  'area',
  'base',
  'br',
  'col',
  'embed',
  'hr',
  'img',
  'input',
  'link',
  'meta',
  'param',
  'source',
  'track',
  'wbr',
]);

interface SelectionPositions {
  anchor: number;
  head: number;
  from: number;
  to: number;
  empty: boolean;
}

interface LineSlice {
  start: number;
  end: number;
  text: string;
}

/**
 * 读取当前有效选区，兼容 Chromium 点击代码块后 selectionchange 尚未落账的窗口。
 * 若 DOM 选区因高亮装饰重建漂移到非 textblock，则回退到 ProseMirror state.selection。
 */
function resolveSelection(view: EditorView): SelectionPositions {
  const { selection, doc } = view.state;
  const fallback: SelectionPositions = {
    anchor: selection.anchor,
    head: selection.head,
    from: selection.from,
    to: selection.to,
    empty: selection.empty,
  };
  if (!view.hasFocus()) return fallback;
  const domSel = view.dom.ownerDocument.getSelection();
  if (
    !domSel?.anchorNode ||
    !domSel.focusNode ||
    !view.dom.contains(domSel.anchorNode) ||
    !view.dom.contains(domSel.focusNode)
  ) {
    return fallback;
  }
  try {
    const anchor = view.posAtDOM(domSel.anchorNode, domSel.anchorOffset);
    const head = view.posAtDOM(domSel.focusNode, domSel.focusOffset);
    if (anchor !== selection.anchor || head !== selection.head) {
      const $anchor = doc.resolve(anchor);
      const $head = doc.resolve(head);
      if ($anchor.parent.isTextblock && $head.parent.isTextblock) {
        return {
          anchor,
          head,
          from: Math.min(anchor, head),
          to: Math.max(anchor, head),
          empty: anchor === head,
        };
      }
    }
  } catch {
    // 非 ProseMirror 管理的 DOM（如工具栏）会抛 RangeError，安全回退。
  }
  return fallback;
}

/** 计算字符串在等宽列中的视觉列宽（Tab 按 4 列对齐）。 */
export function visualColumn(text: string, tabSize = TAB_WIDTH): number {
  let col = 0;
  for (let i = 0; i < text.length; i++) {
    if (text[i] === '\t') {
      col += tabSize - (col % tabSize);
    } else {
      col += 1;
    }
  }
  return col;
}

/**
 * 推断当前代码块的缩进单元（`'\t'`、`'  '` 或 `'    '`）：
 * 优先按块内已有缩进风格检测，空白块或无缩进时回退到语言惯例。
 */
export function detectIndentUnit(text: string, language?: string | null): string {
  const lang = extractLang(language ?? '');
  const lines = text.split('\n');
  let tabLines = 0;
  let spaceLines = 0;
  let twoSteps = 0;
  let fourSteps = 0;
  let minEvenIndent = Number.POSITIVE_INFINITY;
  let prevIndent: number | null = null;

  for (const line of lines) {
    if (!/\S/.test(line)) continue;
    if (line.startsWith('\t')) {
      tabLines++;
      prevIndent = null;
      continue;
    }
    const leadingSpaces = /^ +/.exec(line)?.[0].length ?? 0;
    // 跳过 JSDoc / 块注释对齐行（如 ` * foo`），避免把 1 空格偏移误判为缩进。
    if (leadingSpaces > 0 && line[leadingSpaces] === '*') continue;
    if (leadingSpaces >= 2) {
      spaceLines++;
      if (leadingSpaces % 2 === 0 && leadingSpaces < minEvenIndent) {
        minEvenIndent = leadingSpaces;
      }
    }
    if (prevIndent !== null && leadingSpaces > prevIndent) {
      const diff = leadingSpaces - prevIndent;
      if (diff === 2) twoSteps++;
      else if (diff === 4) fourSteps++;
    }
    prevIndent = leadingSpaces;
  }

  if (tabLines > 0 && tabLines >= spaceLines) return '\t';
  if (twoSteps > 0 || fourSteps > 0) return twoSteps >= fourSteps ? '  ' : '    ';
  // 无层级增量时，仅当出现 4 的非整倍偶数缩进（2、6、10…）才能无歧义确认是 2 空格；
  // 4、8 等同时是 2 与 4 的倍数，交由语言惯例决定。
  if (minEvenIndent < Number.POSITIVE_INFINITY && minEvenIndent % 4 === 2) return '  ';
  return FOUR_SPACE_LANGS.has(lang) ? '    ' : '  ';
}

/**
 * 剥离行尾单行注释（尊重字符串字面量与 Rust 生命周期 `'a`），
 * 避免注释末尾的 `:` 或 `{` 误触发下一行加缩进。
 */
export function stripTrailingComment(line: string, lang: string): string {
  const isRust = lang === 'rust' || lang === 'rs';
  const hashComment = HASH_COMMENT_LANGS.has(lang);
  const dashComment = DASH_COMMENT_LANGS.has(lang);
  let quote: '"' | "'" | '`' | null = null;

  for (let i = 0; i < line.length; i++) {
    const ch = line[i];
    if (quote) {
      if (ch === '\\' && quote !== '`') {
        i++;
      } else if (ch === quote) {
        quote = null;
      }
      continue;
    }

    if (ch === '"' || ch === '`') {
      quote = ch;
      continue;
    }
    if (ch === "'") {
      if (isRust) {
        // Rust 中 `'a` / `'static` 是生命周期而非字符字面量，仅跳过完整字符字面量。
        const charLit = /^'(?:\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F_]+\}|.)|[^'\\])'/.exec(
          line.slice(i),
        );
        if (charLit) i += charLit[0].length - 1;
        continue;
      }
      quote = "'";
      continue;
    }

    if (ch === '/' && line[i + 1] === '/' && (i === 0 || line[i - 1] !== ':')) {
      return line.slice(0, i);
    }
    if (ch === '#') {
      if (hashComment) return line.slice(0, i);
      if (
        lang === '' &&
        !/\S/.test(line.slice(0, i)) &&
        (i + 1 === line.length || /\s/.test(line[i + 1]))
      ) {
        return line.slice(0, i);
      }
    }
    if (ch === '-' && line[i + 1] === '-') {
      const next = line[i + 2];
      const beforeWs = i === 0 || /\s/.test(line[i - 1]);
      const afterWs = next === undefined || /\s/.test(next);
      if (dashComment || (beforeWs && afterWs)) return line.slice(0, i);
    }
  }
  return line;
}

/** 判断回车前光标左侧代码是否开启新的缩进层级。 */
export function shouldIncreaseIndent(beforeCursor: string, lang: string): boolean {
  const code = stripTrailingComment(beforeCursor, lang).trimEnd();
  if (!code) return false;
  const last = code[code.length - 1];
  if (last === '{' || last === '[' || last === '(') return true;
  if (last === ':' && !code.endsWith('::') && !code.endsWith(':=')) return true;
  if (code.endsWith('=>')) return true;
  if (TAG_LANGS.has(lang) && !code.endsWith('/>')) {
    const tagMatch = /<([a-zA-Z][\w:-]*)(?:\s[^<>]*)?>$/.exec(code);
    if (tagMatch && !VOID_HTML_TAGS.has(tagMatch[1].toLowerCase())) {
      return true;
    }
  }
  return false;
}

/**
 * 检查折叠光标是否位于同行成对定界符之间（`{|}`、`[|]`、`(|)`、`<tag>|</tag>`，
 * 允许括号内侧带水平空格），命中时返回需收拢的左右空白长度。
 */
function findExplodePair(
  beforeCursor: string,
  afterCursor: string,
  lang: string,
): { trimLeft: number; trimRight: number } | null {
  const leftTrimmed = beforeCursor.replace(/[ \t]+$/, '');
  const rightTrimmed = afterCursor.replace(/^[ \t]+/, '');
  const trimLeft = beforeCursor.length - leftTrimmed.length;
  const trimRight = afterCursor.length - rightTrimmed.length;

  // 括号位于注释内时不触发成对展开。
  if (stripTrailingComment(leftTrimmed, lang).trimEnd().length !== leftTrimmed.length) {
    return null;
  }

  const pairs: ReadonlyArray<[string, string]> = [
    ['{', '}'],
    ['[', ']'],
    ['(', ')'],
  ];
  for (const [open, close] of pairs) {
    if (leftTrimmed.endsWith(open) && rightTrimmed.startsWith(close)) {
      return { trimLeft, trimRight };
    }
  }

  if (!leftTrimmed.endsWith('/>')) {
    const openTag = /<([a-zA-Z][\w:-]*)(?:\s[^<>]*)?>$/.exec(leftTrimmed);
    if (openTag && rightTrimmed.startsWith(`</${openTag[1]}>`)) {
      return { trimLeft, trimRight };
    }
  }

  return null;
}

/** 获取选区覆盖的所有行；非空选区若恰好止于某行第 0 列，则不包含该末尾行。 */
function getCoveredLines(text: string, selFrom: number, selTo: number): LineSlice[] {
  const effectiveTo = selTo > selFrom && text[selTo - 1] === '\n' ? selTo - 1 : selTo;
  const firstStart = text.lastIndexOf('\n', selFrom - 1) + 1;
  const lines: LineSlice[] = [];
  let pos = firstStart;

  while (pos <= text.length) {
    const nextNl = text.indexOf('\n', pos);
    const end = nextNl === -1 ? text.length : nextNl;
    lines.push({ start: pos, end, text: text.slice(pos, end) });
    if (nextNl === -1 || end >= effectiveTo) break;
    pos = nextNl + 1;
  }
  return lines;
}

/** 计算单行反缩进需删除的行首字符区间（相对行首偏移）。 */
function computeOutdentRange(
  lineText: string,
  stepWidth: number,
): { deleteFrom: number; deleteTo: number } | null {
  const leading = /^[ \t]+/.exec(lineText)?.[0];
  if (!leading) return null;

  if (/^\t+$/.test(leading)) {
    return { deleteFrom: 0, deleteTo: 1 };
  }
  if (/^ +$/.test(leading)) {
    const rem = leading.length % stepWidth;
    const count = rem === 0 ? stepWidth : rem;
    return { deleteFrom: 0, deleteTo: Math.min(leading.length, count) };
  }

  // 混合 Tab 与空格：按视觉列对齐到上一缩进档位。
  const col = visualColumn(leading);
  const rem = col % stepWidth;
  const target = Math.max(0, col - (rem === 0 ? stepWidth : rem));
  let keep = 0;
  while (keep < leading.length && visualColumn(leading.slice(0, keep + 1)) <= target) {
    keep++;
  }
  return { deleteFrom: keep, deleteTo: leading.length };
}

/**
 * 扫描当前行之前的代码，找到与闭合括号 `closing` 配对的未闭合开括号所在行的缩进。
 * 忽略字符串与单行注释中的括号，未找到配对时返回 `null`。
 */
export function findMatchingOpenerIndent(
  codeBeforeLine: string,
  closing: string,
  lang: string,
): string | null {
  const expectedOpen = CLOSING_TO_OPENING[closing];
  if (!expectedOpen) return null;

  const isRust = lang === 'rust' || lang === 'rs';
  const stack: Array<{ ch: string; indent: string }> = [];
  const lines = codeBeforeLine.split('\n');

  for (const rawLine of lines) {
    const indent = /^[ \t]*/.exec(rawLine)?.[0] ?? '';
    const line = stripTrailingComment(rawLine, lang);
    let quote: '"' | "'" | '`' | null = null;

    for (let i = 0; i < line.length; i++) {
      const ch = line[i];
      if (quote) {
        if (ch === '\\' && quote !== '`') {
          i++;
        } else if (ch === quote) {
          quote = null;
        }
        continue;
      }
      if (ch === '"' || ch === '`') {
        quote = ch;
        continue;
      }
      if (ch === "'") {
        if (isRust) {
          const charLit = /^'(?:\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F_]+\}|.)|[^'\\])'/.exec(
            line.slice(i),
          );
          if (charLit) i += charLit[0].length - 1;
          continue;
        }
        quote = "'";
        continue;
      }

      if (ch === '{' || ch === '[' || ch === '(') {
        stack.push({ ch, indent });
      } else if (ch === '}' || ch === ']' || ch === ')') {
        const match = CLOSING_TO_OPENING[ch];
        if (stack.length > 0 && stack[stack.length - 1].ch === match) {
          stack.pop();
        }
      }
    }
  }

  const top = stack[stack.length - 1];
  return top && top.ch === expectedOpen ? top.indent : null;
}

/**
 * 代码块自动缩进与 Tab 缩进扩展：
 * - Enter：继承当前行缩进；在 `{`、`[`、`(`、`:`、`=>`、非空 HTML 标签后增加一级缩进；
 *   在成对括号或标签之间回车时自动展开为三行并将光标置于中间缩进行；
 *   空白缩进行回车时清理旧行尾随空白，同时保留块尾连按三次回车退出代码块。
 * - 输入 `}` / `]` / `)`：若当前行仅有缩进空白，自动回退对齐到配对开括号所在行的缩进。
 * - Tab：折叠光标按缩进单元对齐到下一制表位；有选区时缩进所有覆盖行并保持选区。
 * - Shift-Tab：反缩进当前行或所有选中行（支持空格、Tab 及混合前导空白）并保持选区。
 */
export const CodeBlockIndent = Extension.create({
  name: 'codeBlockIndent',
  // 高于 TableKit / TaskItem / ListItem / CodeBlock 的默认优先级（100），
  // 确保代码块嵌套在表格或列表中时，Enter/Tab 仍作用于代码编辑本身。
  priority: 150,

  addProseMirrorPlugins() {
    return [
      new Plugin({
        key: autoDedentPluginKey,
        props: {
          handleTextInput(view, from, to, insertedText) {
            if (from !== to || !(insertedText in CLOSING_TO_OPENING)) return false;
            const $from = view.state.doc.resolve(from);
            if ($from.parent.type.name !== CODE_BLOCK_NODE_NAME) return false;

            const blockStart = $from.start();
            const text = $from.parent.textContent;
            const selOffset = from - blockStart;
            const lineStart = text.lastIndexOf('\n', selOffset - 1) + 1;
            const lineEndIdx = text.indexOf('\n', selOffset);
            const lineEnd = lineEndIdx === -1 ? text.length : lineEndIdx;
            const beforeCursor = text.slice(lineStart, selOffset);
            const afterCursor = text.slice(selOffset, lineEnd);

            // 仅在光标前全为非空缩进空白且光标后无代码时自动回退缩进。
            if (!beforeCursor.length || !/^[ \t]+$/.test(beforeCursor) || /\S/.test(afterCursor)) {
              return false;
            }

            const lang = extractLang(($from.parent.attrs.language as string | null) ?? '');
            const targetIndent = findMatchingOpenerIndent(
              text.slice(0, lineStart),
              insertedText,
              lang,
            );
            if (targetIndent === null || targetIndent.length >= beforeCursor.length) {
              return false;
            }

            const replacement = targetIndent + insertedText;
            const tr = view.state.tr.insertText(
              replacement,
              blockStart + lineStart,
              blockStart + selOffset,
            );
            tr.setSelection(
              TextSelection.create(tr.doc, blockStart + lineStart + replacement.length),
            );
            tr.scrollIntoView();
            view.dispatch(tr);
            return true;
          },
        },
      }),
    ];
  },

  addKeyboardShortcuts() {
    return {
      Enter: ({ editor }) => {
        const { doc } = editor.state;
        const sel = resolveSelection(editor.view);
        const $from = doc.resolve(sel.from);
        const $to = doc.resolve(sel.to);
        if (!$from.sameParent($to) || $from.parent.type.name !== CODE_BLOCK_NODE_NAME) {
          return false;
        }

        const blockStart = $from.start();
        const text = $from.parent.textContent;
        const selFrom = sel.from - blockStart;
        const selTo = sel.to - blockStart;

        // 保留 Tiptap CodeBlock 默认的“块尾连按三次回车退出代码块”。
        if (sel.empty && selFrom === text.length && text.endsWith('\n\n')) {
          return false;
        }

        const lang = extractLang(($from.parent.attrs.language as string | null) ?? '');
        const indentUnit = detectIndentUnit(text, lang);

        const lineStart = text.lastIndexOf('\n', selFrom - 1) + 1;
        const firstLineEndIdx = text.indexOf('\n', selFrom);
        const firstLineEnd = firstLineEndIdx === -1 ? text.length : firstLineEndIdx;
        const firstLine = text.slice(lineStart, firstLineEnd);
        const lineIndent = /^[ \t]*/.exec(firstLine)?.[0] ?? '';

        const lastLineEndIdx = text.indexOf('\n', selTo);
        const lastLineEnd = lastLineEndIdx === -1 ? text.length : lastLineEndIdx;
        const beforeCursor = text.slice(lineStart, selFrom);
        const afterCursor = text.slice(selTo, lastLineEnd);

        const explode = sel.empty ? findExplodePair(beforeCursor, afterCursor, lang) : null;
        if (explode) {
          const replaceFrom = selFrom - explode.trimLeft;
          const replaceTo = selTo + explode.trimRight;
          const innerIndent = lineIndent + indentUnit;
          const inserted = `\n${innerIndent}\n${lineIndent}`;
          const cursorOffset = replaceFrom + 1 + innerIndent.length;
          return editor.commands.command(({ tr, dispatch }) => {
            if (dispatch) {
              tr.insertText(inserted, blockStart + replaceFrom, blockStart + replaceTo);
              tr.setSelection(TextSelection.create(tr.doc, blockStart + cursorOffset));
              tr.scrollIntoView();
            }
            return true;
          });
        }

        const wipedLineIndent =
          !sel.empty && selFrom === lineStart && selTo >= lineStart + lineIndent.length;
        let replaceFrom = selFrom;
        let replaceTo = selTo;
        let nextIndent: string;

        if (wipedLineIndent) {
          nextIndent = '';
        } else {
          // 光标后若紧跟水平空白（如 `foo(a,| b)` 或 `|    foo`），随新行缩进重新对齐。
          const afterSpaces = /^[ \t]*/.exec(afterCursor)?.[0].length ?? 0;
          replaceTo += afterSpaces;
          // 光标前仅有缩进空白时，清空旧行残余空格避免产生尾随空白行。
          if (beforeCursor.length > 0 && /^[ \t]+$/.test(beforeCursor)) {
            replaceFrom = lineStart;
          }
          nextIndent =
            /\S/.test(beforeCursor) && shouldIncreaseIndent(beforeCursor, lang)
              ? lineIndent + indentUnit
              : lineIndent;
        }

        const inserted = `\n${nextIndent}`;
        const cursorOffset = replaceFrom + inserted.length;
        return editor.commands.command(({ tr, dispatch }) => {
          if (dispatch) {
            tr.insertText(inserted, blockStart + replaceFrom, blockStart + replaceTo);
            tr.setSelection(TextSelection.create(tr.doc, blockStart + cursorOffset));
            tr.scrollIntoView();
          }
          return true;
        });
      },

      Tab: ({ editor }) => {
        const { doc } = editor.state;
        const sel = resolveSelection(editor.view);
        const $from = doc.resolve(sel.from);
        const $to = doc.resolve(sel.to);
        if (!$from.sameParent($to) || $from.parent.type.name !== CODE_BLOCK_NODE_NAME) {
          return false;
        }

        const blockStart = $from.start();
        const text = $from.parent.textContent;
        const selFrom = sel.from - blockStart;
        const selTo = sel.to - blockStart;
        const indentUnit = detectIndentUnit(
          text,
          ($from.parent.attrs.language as string | null) ?? '',
        );

        if (sel.empty) {
          let insert = indentUnit;
          if (indentUnit !== '\t') {
            const lineStart = text.lastIndexOf('\n', selFrom - 1) + 1;
            const col = visualColumn(text.slice(lineStart, selFrom));
            const width = indentUnit.length;
            insert = ' '.repeat(width - (col % width));
          }
          return editor.commands.command(({ tr, dispatch }) => {
            if (dispatch) {
              tr.insertText(insert, blockStart + selFrom, blockStart + selFrom);
              tr.setSelection(TextSelection.create(tr.doc, blockStart + selFrom + insert.length));
              tr.scrollIntoView();
            }
            return true;
          });
        }

        const lines = getCoveredLines(text, selFrom, selTo);
        const multiLine = lines.length > 1;
        const targets = multiLine ? lines.filter((line) => line.end > line.start) : lines;
        if (targets.length === 0) return true;

        const isBackward = sel.anchor > sel.head;
        const firstLineStart = lines[0].start;
        return editor.commands.command(({ tr, dispatch }) => {
          if (dispatch) {
            for (let i = targets.length - 1; i >= 0; i--) {
              tr.insertText(indentUnit, blockStart + targets[i].start);
            }
            const fromAssoc = selFrom === firstLineStart ? -1 : 1;
            const newFrom = tr.mapping.map(blockStart + selFrom, fromAssoc);
            const newTo = tr.mapping.map(blockStart + selTo, 1);
            tr.setSelection(
              TextSelection.create(
                tr.doc,
                isBackward ? newTo : newFrom,
                isBackward ? newFrom : newTo,
              ),
            );
            tr.scrollIntoView();
          }
          return true;
        });
      },

      'Shift-Tab': ({ editor }) => {
        const { doc } = editor.state;
        const sel = resolveSelection(editor.view);
        const $from = doc.resolve(sel.from);
        const $to = doc.resolve(sel.to);
        if (!$from.sameParent($to) || $from.parent.type.name !== CODE_BLOCK_NODE_NAME) {
          return false;
        }

        const blockStart = $from.start();
        const text = $from.parent.textContent;
        const selFrom = sel.from - blockStart;
        const selTo = sel.to - blockStart;
        const indentUnit = detectIndentUnit(
          text,
          ($from.parent.attrs.language as string | null) ?? '',
        );
        const stepWidth = indentUnit === '\t' ? TAB_WIDTH : indentUnit.length;

        const lines = getCoveredLines(text, selFrom, selTo);
        const edits = lines
          .map((line) => {
            const range = computeOutdentRange(line.text, stepWidth);
            return range
              ? { from: line.start + range.deleteFrom, to: line.start + range.deleteTo }
              : null;
          })
          .filter((item): item is { from: number; to: number } => item !== null);

        // 无缩进可减时仍消费按键，避免 Shift-Tab 把焦点切离编辑器。
        if (edits.length === 0) return true;

        const isBackward = sel.anchor > sel.head;
        return editor.commands.command(({ tr, dispatch }) => {
          if (dispatch) {
            for (let i = edits.length - 1; i >= 0; i--) {
              tr.delete(blockStart + edits[i].from, blockStart + edits[i].to);
            }
            const newFrom = tr.mapping.map(blockStart + selFrom, -1);
            const newTo = tr.mapping.map(blockStart + selTo, 1);
            tr.setSelection(
              TextSelection.create(
                tr.doc,
                isBackward ? newTo : newFrom,
                isBackward ? newFrom : newTo,
              ),
            );
            tr.scrollIntoView();
          }
          return true;
        });
      },
    };
  },
});

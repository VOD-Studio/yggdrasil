import type { Editor } from '@tiptap/core';
import { mergeAttributes, Node, nodeInputRule } from '@tiptap/core';
import type { Node as PMNode } from '@tiptap/pm/model';
import { mathRenderer } from './render-assets';

/**
 * 数学公式节点(inline `$...$` 与 block `$$...$$`)。
 *
 * 背景:`@tiptap/markdown` 的 MarkdownManager.encodeTextForMarkdown 对所有
 * 非代码文本节点做 escapeMarkdownSyntax + encodeHtmlEntities,会把 LaTeX 的
 * `\`→`\\`、`_`→`\_`、`&`→`&amp;`。若公式走普通文本路径,序列化后存库即损坏,
 * 服务端 KaTeX 收到 `\\begin{bmatrix}` 报错。
 *
 * 解法:把公式建模成 atom Node,LaTeX 存在 attrs.latex(不是子文本),并声明
 * markdownTokenizer/parseMarkdown/renderMarkdown 顶层 spec 字段。MarkdownManager
 * 渲染非文本节点时直接调 renderMarkdown 返回值,绕过 encodeTextForMarkdown
 * (源码 MarkdownManager.ts:1116-1182:有 handler 的节点不走 escape 路径)。
 *
 * NodeView 内用客户端 katex.renderToString 渲染预览(类 Notion/Typora)。
 * 首个公式出现时才加载渲染器与 KaTeX 样式，等待期间显示 TeX 源码。
 */

/**
 * 物理宏表，逐条对应服务端 `src/api/katex.rs::physics_macros`（修改时两边保持同步）。
 * `\qty(...)` / `\qty[...]` 定界符形式由 {@link expandQtyDelimiters} 预转译，宏表只管花括号形式。
 */
const PHYSICS_MACROS: Record<string, string> = {
  '\\RR': '\\mathbb{R}',
  '\\ZZ': '\\mathbb{Z}',
  '\\NN': '\\mathbb{N}',
  '\\QQ': '\\mathbb{Q}',
  '\\CC': '\\mathbb{C}',
  // 不带参数：`\frac{\dd}{\dd{t}}` 的裸 `\dd` 不能吞掉 `}`，`\dd{x}` 照样渲染成 dx。
  '\\dd': '\\mathrm{d}',
  '\\dv': '\\frac{\\mathrm{d}#1}{\\mathrm{d}#2}',
  '\\pdv': '\\frac{\\partial #1}{\\partial #2}',
  '\\grad': '\\nabla',
  '\\divg': '\\nabla \\cdot',
  '\\curl': '\\nabla \\times',
  '\\bra': '\\langle #1 |',
  '\\ket': '| #1 \\rangle',
  '\\braket': '\\langle #1 | #2 \\rangle',
  '\\expval': '\\langle #1 \\rangle',
  '\\abs': '\\left| #1 \\right|',
  '\\norm': '\\left\\| #1 \\right\\|',
  '\\vu': '\\hat{\\vec{#1}}',
  '\\qty': '\\left( #1 \\right)',
};

const QTY_DELIMITERS: Record<string, [close: string, left: string, right: string]> = {
  '(': [')', '\\left(', '\\right)'],
  '[': [']', '\\left[', '\\right]'],
};

/** 控制序列名的结束位置：`start` 指向 `\` 之后。字母串是控制词，否则是单字符控制符。 */
function controlSequenceEnd(tex: string, start: number): number {
  if (start >= tex.length) return start;
  if (!/[A-Za-z]/.test(tex[start] ?? '')) return start + 1;
  let end = start;
  while (end < tex.length && /[A-Za-z]/.test(tex[end] ?? '')) end++;
  return end;
}

/** 同一花括号层级内配对的闭括号位置；先遇到外层 `}` 或到结尾返回 -1。 */
function findMatchingDelimiter(tex: string, open: number, close: string): number {
  const openCh = tex[open];
  let depth = 0;
  let braces = 0;
  let i = open;
  while (i < tex.length) {
    const c = tex[i];
    if (c === '\\') {
      i = controlSequenceEnd(tex, i + 1);
      continue;
    }
    if (c === '{') braces++;
    else if (c === '}') {
      if (braces === 0) return -1;
      braces--;
    } else if (braces === 0 && c === openCh) depth++;
    else if (braces === 0 && c === close) {
      depth--;
      if (depth === 0) return i;
    }
    i++;
  }
  return -1;
}

/**
 * 把 physics 定界符形式 `\qty(...)` / `\qty[...]` 预转译为 `\left(...\right)` / `\left[...\right]`，
 * 逐行对应服务端 `src/api/katex.rs::expand_qty`（修改时两边保持同步）。宏表的 `\qty` 只吃花括号参数，
 * 否则 `\qty(\dfrac{a}{b})` 会把 `(` 当参数渲染成「(()a/b)」。控制序列整体跳过，只在同一花括号
 * 层级内配对同种括号；括号不闭合的保留原文。
 */
export function expandQtyDelimiters(tex: string): string {
  if (!tex.includes('\\qty')) return tex;
  const edits: Array<[start: number, end: number, text: string]> = [];
  let i = 0;
  while (i < tex.length) {
    if (tex[i] !== '\\') {
      i++;
      continue;
    }
    const nameEnd = controlSequenceEnd(tex, i + 1);
    if (tex.slice(i + 1, nameEnd) === 'qty') {
      let open = nameEnd;
      // 与服务端 `is_ascii_whitespace` 同一字符集。
      while (open < tex.length && /[ \t\n\f\r]/.test(tex[open] ?? '')) open++;
      const pair = QTY_DELIMITERS[tex[open] ?? ''];
      if (pair) {
        const [close, left, right] = pair;
        const closeAt = findMatchingDelimiter(tex, open, close);
        if (closeAt >= 0) {
          edits.push([i, open + 1, left], [closeAt, closeAt + 1, right]);
        }
      }
    }
    // 从控制序列之后继续扫描，括号内容里的嵌套 `\qty(` 也会被找到。
    i = nameEnd;
  }
  if (edits.length === 0) return tex;
  edits.sort((a, b) => a[0] - b[0]);
  let out = '';
  let copied = 0;
  for (const [start, end, text] of edits) {
    out += tex.slice(copied, start) + text;
    copied = end;
  }
  return out + tex.slice(copied);
}

// ---- tokenizer 正则 ----
// inline `$...$`:单行、非贪婪、内部不含 $ 与换行。
// 行尾 $ 锚定,避免「打 5$」被误吞——要求 $ 前至少有一个非 $ 字符且 $ 后是词界/标点/行尾。
const INLINE_MATH_INPUT_REGEX = /(?:^|\s)\$([^$\n]+)\$$/;
// block `$$...$$`:跨行、非贪婪。由 markdownTokenizer 识别(非 input rule)。

/** NodeView 构造参数。 */
interface MathNodeViewOptions {
  node: PMNode;
  editor: Editor;
  getPos?: () => number | undefined;
  displayMode: boolean;
}

/**
 * 数学公式 NodeView:渲染 KaTeX 预览,双击进入源码编辑。
 *
 * 仿 UploadImageNodeView 的 atom 范式:contentDOM=null、ignoreMutation=true、
 * update 做类型引用比较 + latex 变化时重渲染。
 */
class MathNodeView {
  private node: PMNode;
  private editor: Editor;
  private getPos?: () => number | undefined;
  private readonly displayMode: boolean;

  private container: HTMLSpanElement;
  private readonly renderEl: HTMLSpanElement;
  private editEl: HTMLTextAreaElement | null = null;
  private destroyed = false;

  constructor(opts: MathNodeViewOptions) {
    this.node = opts.node;
    this.editor = opts.editor;
    this.getPos = opts.getPos;
    this.displayMode = opts.displayMode;

    // inline 用 <span>,block 用 <span> 内部 katex-display(由 displayMode 控制 KaTeX 输出)。
    // 外层统一 span 便于 inline 在文本流中;block 的居中由 .math-block-display CSS 控制。
    this.container = document.createElement('span');
    this.container.classList.add('math-node');
    this.container.classList.add(this.displayMode ? 'math-node-block' : 'math-node-inline');
    this.container.setAttribute('contenteditable', 'false');
    this.container.title = '双击编辑公式源码';

    this.renderEl = document.createElement('span');
    this.renderEl.classList.add('math-node-render');
    this.container.appendChild(this.renderEl);

    this.render();
    this.attachEdit();
  }

  get dom(): HTMLElement {
    return this.container;
  }

  get contentDOM(): HTMLElement | null {
    // atom 节点无可编辑内容区域,光标无法进入。
    return null;
  }

  /** ProseMirror 调用:节点属性变化时重渲染预览。返回 false 拒绝非同类节点。 */
  update(node: PMNode): boolean {
    if (node.type !== this.node.type) return false;
    const oldLatex = this.node.attrs.latex as string;
    const newLatex = node.attrs.latex as string;
    this.node = node;
    if (oldLatex !== newLatex) {
      this.render();
    }
    return true;
  }

  /** KaTeX 输出是受信任的视觉层(无脚本),ProseMirror 不应把它的 mutation 当编辑。 */
  ignoreMutation(): boolean {
    return true;
  }

  /** textarea 自行处理输入，避免 ProseMirror 用输入字符替换选中的公式节点。 */
  stopEvent(event: Event): boolean {
    return this.editEl !== null && event.target === this.editEl;
  }

  destroy(): void {
    this.destroyed = true;
    this.renderEl.innerHTML = '';
    this.editEl = null;
  }

  /** 用 katex.renderToString 渲染预览。坏 TeX 显示红色错误,不抛异常(对齐服务端 throw_on_error=false)。 */
  private render(): void {
    const latex = (this.node.attrs.latex as string) ?? '';
    const renderer = mathRenderer.current;
    if (!renderer) {
      this.renderEl.textContent = latex;
      const isCurrent = () => !this.destroyed && (this.node.attrs.latex ?? '') === latex;
      void mathRenderer.load().then(
        () => {
          if (isCurrent()) this.render();
        },
        () => {
          if (isCurrent()) this.container.classList.add('math-node-error');
        },
      );
      return;
    }
    try {
      const html = renderer.renderToString(expandQtyDelimiters(latex), {
        displayMode: this.displayMode,
        throwOnError: false,
        output: 'html',
        // KaTeX 会写入 macros 对象，每次传新拷贝。
        macros: { ...PHYSICS_MACROS },
      });
      this.renderEl.innerHTML = html;
      this.container.classList.remove('math-node-error');
    } catch {
      // throwOnError=false 下一般不抛;兜底显示转义原文。
      this.renderEl.textContent = latex;
      this.container.classList.add('math-node-error');
    }
  }

  /** 双击进入源码编辑:显示 textarea,失焦/Enter 回写 attrs。 */
  private attachEdit(): void {
    this.container.addEventListener('dblclick', (e) => {
      e.preventDefault();
      e.stopPropagation();
      this.enterEdit();
    });
  }

  private enterEdit(): void {
    if (this.editEl) return;
    const ta = document.createElement('textarea');
    ta.className = 'math-node-edit field field-mono';
    ta.value = (this.node.attrs.latex as string) ?? '';
    ta.rows = this.displayMode ? 4 : 1;
    ta.spellcheck = false;
    ta.placeholder = 'LaTeX 源码';

    // 隐藏预览,挂上编辑框。
    this.renderEl.classList.add('math-node-render-hidden');
    this.container.appendChild(ta);
    this.editEl = ta;
    ta.focus();
    // 光标置尾。
    ta.setSelectionRange(ta.value.length, ta.value.length);

    const commit = () => {
      if (!this.editEl) return;
      const next = this.editEl.value;
      this.editEl = null;
      ta.remove();
      this.renderEl.classList.remove('math-node-render-hidden');
      // 回写 attrs;getPos 可能 undefined(只读模式/异常),此时仅本地刷新预览。
      const pos = this.getPos?.();
      if (pos !== undefined) {
        this.editor
          .chain()
          .focus()
          .command(({ tr, state }) => {
            const target = state.doc.nodeAt(pos);
            if (!target || target.type !== this.node.type) return false;
            tr.setNodeMarkup(pos, undefined, { ...target.attrs, latex: next });
            return true;
          })
          .run();
      } else {
        // 只读回退:直接改本地 node 引用的 attrs 影响后续 update 比较。
        (this.node.attrs as { latex: string }).latex = next;
        this.render();
      }
    };

    // Ctrl/Cmd+Enter 或失焦提交;Esc 放弃。
    ta.addEventListener('keydown', (ev) => {
      if (ev.key === 'Enter' && (ev.metaKey || ev.ctrlKey)) {
        ev.preventDefault();
        commit();
      } else if (ev.key === 'Escape') {
        ev.preventDefault();
        this.editEl = null;
        ta.remove();
        this.renderEl.classList.remove('math-node-render-hidden');
      }
    });
    ta.addEventListener('blur', commit);
  }
}

/**
 * inline 数学公式节点 `$...$`。
 *
 * atom:不可拆分,整体选中/删除。latex 存 attrs,序列化时 renderMarkdown
 * 直接拼 `$${latex}$`,绕过文本转义路径。
 */
export const InlineMath = Node.create({
  name: 'math',
  inline: true,
  group: 'inline',
  atom: true,
  selectable: true,

  addAttributes() {
    return {
      latex: {
        default: '',
        parseHTML: (el) => (el as HTMLElement).getAttribute('data-latex') ?? '',
        renderHTML: (attrs) => {
          const v = attrs.latex;
          return v == null || v === '' ? {} : { 'data-latex': v };
        },
      },
    };
  },

  parseHTML() {
    return [{ tag: 'span[data-math]' }];
  },

  renderHTML({ HTMLAttributes }) {
    return ['span', mergeAttributes({ 'data-math': 'inline' }, HTMLAttributes)];
  },

  // ---- markdown spec(顶层字段,见 @tiptap/extension-image dist/index.js:50)----
  markdownTokenName: 'mathInline',
  markdownTokenizer: {
    name: 'mathInline',
    level: 'inline',
    start: (src: string) => src.indexOf('$'),
    tokenize: (src: string) => {
      // 非贪婪,单行,内部不含 $ 与换行。避免误吞 $$(块级先由 block tokenizer 吃掉)。
      const m = /^\$([^$\n]+?)\$/.exec(src);
      if (!m) return undefined;
      return { type: 'mathInline', raw: m[0], text: m[1] };
    },
  },
  parseMarkdown: (token, helpers) => helpers.createNode('math', { latex: token.text || '' }),
  renderMarkdown: (node) => `$${node.attrs?.latex ?? ''}$`,

  addNodeView() {
    return ({ node, editor, getPos }) =>
      new MathNodeView({ node, editor, getPos, displayMode: false });
  },

  addInputRules() {
    // 选中文字后打 `$...$ ` 形式:行尾 $ 触发,把前导 $ 与结尾 $ 之间的文本转成 math 节点。
    // 正则要求 $ 前有空白/行首,避免「价格 5$」误触。
    return [
      nodeInputRule({
        find: INLINE_MATH_INPUT_REGEX,
        type: this.type,
        getAttributes: (match) => ({ latex: match[1] ?? '' }),
      }),
    ];
  },
});

/**
 * 块级数学公式节点 `$$...$$`。独占一行,居中显示。
 *
 * 无 input rule:块级 `$$...$$` 跨行,input rule 不便处理;用户通过源码模式或
 * markdown 解析进入。富文本内可由 InlineMath 的编辑流程沿用(双击改源码)。
 */
export const DisplayMath = Node.create({
  name: 'mathBlock',
  group: 'block',
  atom: true,
  defining: true,

  addAttributes() {
    return {
      latex: {
        default: '',
        parseHTML: (el) => (el as HTMLElement).getAttribute('data-latex') ?? '',
        renderHTML: (attrs) => {
          const v = attrs.latex;
          return v == null || v === '' ? {} : { 'data-latex': v };
        },
      },
      // 源码写法：`$$\n…\n$$`（多行）或 `$$…$$`（单行）；新建节点用文档推荐的多行写法。
      multiline: { default: true, rendered: false },
    };
  },

  parseHTML() {
    return [{ tag: 'div[data-math-block]' }];
  },

  renderHTML({ HTMLAttributes }) {
    return ['div', mergeAttributes({ 'data-math-block': 'true' }, HTMLAttributes)];
  },

  markdownTokenName: 'mathBlock',
  // start 用于切断段落:必须只认行首 `$$`。若返回行中间位置(如行内代码 `$$...$$` 里的 $$),
  // marked 会在该处切断段落并把后续 $$ 当成块级公式起点,之后所有 $$ 配对错位、吞掉整节内容。
  markdownTokenizer: {
    name: 'mathBlock',
    level: 'block',
    start: (src: string) => {
      const m = /(^|\n) {0,3}\$\$/.exec(src);
      return m ? m.index + m[1].length : -1;
    },
    tokenize: (src: string) => {
      // 跨行非贪婪;闭合 $$ 后允许换行。
      const m = /^ {0,3}\$\$([\s\S]+?)\$\$[ \t]*(?:\n|$)/.exec(src);
      if (!m) return undefined;
      return {
        type: 'mathBlock',
        raw: m[0],
        text: m[1].trim(),
        multiline: /^[ \t]*\n/.test(m[1]),
      };
    },
  },
  parseMarkdown: (token, helpers) =>
    helpers.createNode('mathBlock', {
      latex: token.text || '',
      multiline: token.multiline === true,
    }),
  renderMarkdown: (node) => {
    const latex: string = node.attrs?.latex ?? '';
    return node.attrs?.multiline && latex !== '' ? `$$\n${latex}\n$$` : `$$${latex}$$`;
  },

  addNodeView() {
    return ({ node, editor, getPos }) =>
      new MathNodeView({ node, editor, getPos, displayMode: true });
  },
});

import { Editor } from '@tiptap/core';
import { describe, expect, it } from 'vitest';
import TiptapCommentEditor from './comment';
import { buildCommentExtensions } from './comment-extensions';
import { buildExtensions } from './editor-extensions';
import TiptapEditor, { type EditorOptions } from './index';

/**
 * buildExtensions 工厂测试：comment 是 full 的真子集（装配级断言 + schema 冒烟）。
 *
 * 装配级：数组层只能看到顶层扩展名（StarterKit 的子扩展在内部配置，
 * 不出现在数组里），故 heading/hr 的裁剪靠 schema 冒烟断言兜底。
 * schema 冒烟：真实 Editor（happy-dom）验证节点/标记最终形态——
 * 评论渲染器不支持的东西（标题/表格/任务列表/脚注）不得进 schema。
 */

const base = { getCoordinator: () => null };

function names(extensions: ReadonlyArray<{ name: string }>): string[] {
  return extensions.map((e) => e.name);
}

describe('buildExtensions 装配', () => {
  it('comment 变体裁掉 full-only 扩展，保留上传/代码块/评论专属', () => {
    const ns = names(buildCommentExtensions(base.getCoordinator));
    expect(ns).toContain('image');
    expect(ns).toContain('codeBlock');
    expect(ns).toContain('codeBlockSelectAll');
    expect(ns).toContain('codeBlockIndent');
    expect(ns).toContain('placeholder');
    expect(ns).toContain('commentBubbleMenu');
    expect(ns).not.toContain('tableKit');
    expect(ns).not.toContain('taskList');
    expect(ns).not.toContain('slashCommand');
    expect(ns).not.toContain('footnoteRef');
  });

  it('full 变体保留完整扩展且无评论专属', () => {
    const ns = names(buildExtensions(base));
    expect(ns).toContain('tableKit');
    expect(ns).toContain('taskList');
    expect(ns).toContain('slashCommand');
    expect(ns).toContain('footnoteRef');
    expect(ns).toContain('codeBlockSelectAll');
    expect(ns).toContain('codeBlockIndent');
    expect(ns).toContain('image');
    expect(ns).not.toContain('commentBubbleMenu');
    expect(ns).not.toContain('placeholder');
  });
});

describe('comment 变体 schema 冒烟', () => {
  function createCommentEditor(): Editor {
    const el = document.createElement('div');
    document.body.appendChild(el);
    return new Editor({
      element: el,
      extensions: buildCommentExtensions(base.getCoordinator),
    });
  }

  it('schema 无 heading/table/taskList/footnote，保留评论能力集', () => {
    const editor = createCommentEditor();
    // 裁掉：评论渲染器不承载或 UI 过重的节点。
    expect(editor.schema.nodes.heading).toBeUndefined();
    expect(editor.schema.nodes.table).toBeUndefined();
    expect(editor.schema.nodes.taskList).toBeUndefined();
    expect(editor.schema.nodes.horizontalRule).toBeUndefined();
    expect(editor.schema.nodes.footnoteRef).toBeUndefined();
    // 保留：格式/列表/引用/代码块/图片/数学（与服务端评论渲染器能力对齐）。
    expect(editor.schema.nodes.image).toBeDefined();
    expect(editor.schema.nodes.codeBlock).toBeDefined();
    expect(editor.schema.nodes.blockquote).toBeDefined();
    expect(editor.schema.nodes.bulletList).toBeDefined();
    // InlineMath 节点名是 'math'（inline atom），DisplayMath 是 'mathBlock'。
    expect(editor.schema.nodes.math).toBeDefined();
    expect(editor.schema.nodes.mathBlock).toBeDefined();
    expect(editor.schema.marks.bold).toBeDefined();
    expect(editor.schema.marks.italic).toBeDefined();
    expect(editor.schema.marks.strike).toBeDefined();
    expect(editor.schema.marks.code).toBeDefined();
    expect(editor.schema.marks.link).toBeDefined();
    editor.destroy();
  });

  it('markdown 往返：图片/加粗/数学文本不丢失', () => {
    const editor = createCommentEditor();
    editor.commands.setContent('**粗体** $x^2$ ![截图](/uploads/2026/08/a.webp)', {
      contentType: 'markdown',
    });
    const md = editor.getMarkdown();
    expect(md).toContain('**粗体**');
    expect(md).toContain('$x^2$');
    expect(md).toContain('![截图](/uploads/2026/08/a.webp)');
    editor.destroy();
  });
});

describe('TiptapEditor.create 全路径挂载', () => {
  // 回归：init 曾给 full 路径传 `editorProps: undefined`，浅合并冲掉 tiptap
  // 默认的 `editorProps: {}`，createView 读 `editorProps.dispatchTransaction`
  // 抛 TypeError——后台编辑器一挂载就崩。此用例走真实入口覆盖两个变体。
  const entries = [
    ['后台', TiptapEditor, { variant: 'full' }],
    ['旧页面评论', TiptapEditor, { variant: 'comment' }],
    ['独立评论', TiptapCommentEditor, { placeholder: '写下回复' }],
  ] as const;
  for (const [name, library, opts] of entries) {
    it(`${name}编辑器成功挂载并销毁`, async () => {
      const container = document.createElement('div');
      document.body.appendChild(container);
      const options: EditorOptions = opts;
      const inst = library.create(container, options);
      // ProseMirror DOM 已挂进容器（createView 成功）。
      expect(container.querySelector('.ProseMirror')).not.toBeNull();
      await inst.setMarkdown('**粗体** $x^2$');
      expect(inst.getMarkdown()).toBe('**粗体** $x^2$');
      inst.destroy();
      expect(library._instances.has(container)).toBe(false);
      container.remove();
    });
  }

  it('同 ID 替换后旧句柄再次销毁不会移除新实例', () => {
    const container = document.createElement('div');
    container.id = 'editor-replacement';
    document.body.appendChild(container);
    const old = TiptapEditor.create(container);
    const current = TiptapEditor.create(container);
    old.destroy();
    expect(TiptapEditor._instances.get(container)).toBe(current);
    expect(container.querySelector('.ProseMirror')).not.toBeNull();
    current.destroy();
    expect(TiptapEditor._instances.has(container)).toBe(false);
    container.remove();
  });
});

describe('full 变体标题层级', () => {
  it('H4–H6 保持原级别渲染，不回退成 H1', () => {
    const el = document.createElement('div');
    document.body.appendChild(el);
    const editor = new Editor({
      element: el,
      extensions: buildExtensions(base),
    });
    editor.commands.setContent('#### 四\n\n##### 五\n\n###### 六', { contentType: 'markdown' });
    const html = editor.getHTML();
    expect(html).toContain('<h4>');
    expect(html).toContain('<h5>');
    expect(html).toContain('<h6>');
    editor.destroy();
  });
});

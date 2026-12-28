import type { SelectionBookmark } from '@tiptap/pm/state';
import { COMMENT_STICKER_PATH, createInstanceRegistry } from '@yggdrasil/shared';
import { buildCommentExtensions, commentEditorProps } from './comment-extensions';
import { CommentSticker } from './comment-sticker';
import { type CommonEditorOptions, EditorInstance } from './editor-instance';
import './style.css';
import './comment-style.css';
import './code-highlight.css';

class CommentEditor extends EditorInstance {
  private stickerSelection?: SelectionBookmark;

  constructor(container: HTMLElement, options: CommonEditorOptions = {}, onDestroy?: () => void) {
    super(container, options, onDestroy);
    const element = document.createElement('div');
    element.className = 'tiptap-editor tiptap-editor--comment';
    container.appendChild(element);
    const editor = this.mountEditor(element, {
      extensions: buildCommentExtensions(this.getCoordinator, options.placeholder),
      editorProps: commentEditorProps,
    });
    editor.on('transaction', ({ transaction }) => {
      if (transaction.docChanged)
        this.stickerSelection = this.stickerSelection?.map(transaction.mapping);
    });
    editor.on('focus', () => {
      this.stickerSelection = undefined;
    });
    options.onReady?.();
  }

  rememberStickerSelection() {
    this.stickerSelection ??= this.editor?.state.selection.getBookmark();
  }

  insertSticker(src: string, alt: string): boolean {
    if (!this.editor || !COMMENT_STICKER_PATH.test(src)) return false;
    const bookmark = this.stickerSelection;
    this.stickerSelection = undefined;
    const chain = this.editor.chain().focus(undefined, { scrollIntoView: false });
    if (bookmark) {
      chain.command(({ tr }) => {
        tr.setSelection(bookmark.resolve(tr.doc));
        return true;
      });
    }
    return chain.insertContent({ type: CommentSticker.name, attrs: { src, alt } }).run();
  }
}

export default createInstanceRegistry(CommentEditor);

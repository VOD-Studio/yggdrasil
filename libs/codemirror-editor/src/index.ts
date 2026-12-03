import { createInstanceRegistry, syncInstanceTheme } from '@yggdrasil/shared';
import { CodeMirrorInstance } from './editor';

const CodeMirrorEditor = createInstanceRegistry(CodeMirrorInstance);
syncInstanceTheme(CodeMirrorEditor._instances, 'CodeMirrorEditor');

if (typeof window !== 'undefined') {
  Reflect.set(window, 'CodeMirrorEditor', CodeMirrorEditor);
}

export default CodeMirrorEditor;

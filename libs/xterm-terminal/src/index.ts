import { createInstanceRegistry, syncInstanceTheme } from '@yggdrasil/shared';
import { TerminalInstance } from './terminal';

const XtermTerminal = createInstanceRegistry(TerminalInstance);
syncInstanceTheme(XtermTerminal._instances, 'XtermTerminal');

export default XtermTerminal;

/**
 * 推断文本的缩进单元（`'\t'`、`'  '` 或 `'    '`）：
 * 优先按已有非空行的缩进风格检测，空白或无歧义层级增量时返回 `defaultUnit`。
 */
export function detectIndentUnit(text: string, defaultUnit: '  ' | '    '): string {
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
  return defaultUnit;
}

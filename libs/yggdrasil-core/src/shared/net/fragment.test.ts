import { describe, expect, it } from 'vitest';
import { MAX_IMAGE_BYTES, parseMaxImageBytes, validateImageFile } from './fragment';

function fakeFile(size: number, type: string): File {
  return { name: 'pic.png', size, type } as File;
}

describe('validateImageFile 与 parseMaxImageBytes', () => {
  it('解析无效值回退默认 5MB，有效正整数按 MiB 换算', () => {
    expect(parseMaxImageBytes(undefined)).toBe(MAX_IMAGE_BYTES);
    expect(parseMaxImageBytes('')).toBe(MAX_IMAGE_BYTES);
    expect(parseMaxImageBytes('0')).toBe(MAX_IMAGE_BYTES);
    expect(parseMaxImageBytes('-3')).toBe(MAX_IMAGE_BYTES);
    expect(parseMaxImageBytes('abc')).toBe(MAX_IMAGE_BYTES);
    expect(parseMaxImageBytes('20')).toBe(20 * 1024 * 1024);
    expect(parseMaxImageBytes(12)).toBe(12 * 1024 * 1024);
  });

  it('按自定义体积上限校验图片并输出对应 MB 文案', () => {
    expect(validateImageFile(fakeFile(1024, 'text/plain'))).toBe(
      '不支持的文件类型（仅 JPEG / PNG / GIF / WebP）',
    );
    expect(validateImageFile(fakeFile(MAX_IMAGE_BYTES + 1, 'image/png'))).toBe('大小超过 5MB 限制');
    expect(validateImageFile(fakeFile(10 * 1024 * 1024, 'image/png'), 20 * 1024 * 1024)).toBeNull();
    expect(validateImageFile(fakeFile(20 * 1024 * 1024 + 1, 'image/png'), 20 * 1024 * 1024)).toBe(
      '大小超过 20MB 限制',
    );
  });
});

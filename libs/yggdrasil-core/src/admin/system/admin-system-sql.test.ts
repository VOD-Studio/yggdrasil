import { describe, expect, it } from 'vitest';
import { isWriteSql } from './admin-system-sql';

describe('isWriteSql', () => {
  it('不把 updated_at / created_at / deleted_at 等列名误判为写操作', () => {
    expect(isWriteSql('SELECT id, updated_at, created_at, deleted_at FROM posts')).toBe(false);
    expect(isWriteSql('SELECT update_count FROM stats ORDER BY id')).toBe(false);
  });

  it('识别空格、换行、制表符和注释后的写操作关键字', () => {
    expect(isWriteSql('UPDATE\nposts SET title = $1')).toBe(true);
    expect(isWriteSql('DELETE\tFROM comments WHERE id = 1')).toBe(true);
    expect(isWriteSql('/* note */INSERT INTO tags(name) VALUES ($1)')).toBe(true);
    expect(isWriteSql('SELECT 1;DROP TABLE tmp')).toBe(true);
    expect(isWriteSql('TRUNCATE TABLE logs')).toBe(true);
  });
});

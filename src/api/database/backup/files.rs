//! 备份命名、签名、元信息、配对归档与自动轮转。

use super::BackupInfo;
use crate::api::error::AppError;
use chrono::{DateTime, Utc};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};

/// 与 uploads/ 同级且被 Git 忽略的备份目录。
pub(super) const BACKUP_DIR: &str = "backups";
/// 导入与恢复共同要求的备份签名。
pub(super) const BACKUP_SIGNATURE: &str = "-- YGGDRASIL BACKUP v1";
const BACKUP_METADATA_WINDOW: usize = 4 * 1024;
const PG_DUMP_COMPLETE: &[u8] = b"-- PostgreSQL database dump complete";

/// SQL 文件名 → 配对 uploads 打包文件名（`X.sql` → `X_uploads.tar.gz`）。
pub(super) fn uploads_archive_name(sql_filename: &str) -> String {
    format!(
        "{}_uploads.tar.gz",
        sql_filename.strip_suffix(".sql").unwrap_or(sql_filename)
    )
}

/// 备份文件名戳：`YYYYmmdd_HHMMSS_mmm_<6 位十六进制随机>`。
/// 毫秒 + 随机后缀让同一时刻（含多实例共享 backups/）的两次备份不会撞名；
/// 各段定宽，字典序仍即时间序（自动轮转依赖这一点）。
pub(super) fn backup_stamp(now: DateTime<Utc>) -> String {
    let random = uuid::Uuid::new_v4().simple().to_string();
    format!("{}_{}", now.format("%Y%m%d_%H%M%S_%3f"), &random[..6])
}

/// 独占新建备份产物：目标已存在时报错而不是截断，杜绝两个任务写同一文件。
pub(super) fn create_new_backup_file(path: &Path) -> std::io::Result<File> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
}

/// 从已通过完整性检查的自动备份中挑出超出保留份数的最旧者。
fn select_expired_auto_backups(mut names: Vec<String>, keep: usize) -> Vec<String> {
    names.sort_unstable();
    names.truncate(names.len().saturating_sub(keep));
    names
}

/// 执行自动备份轮转：只删除通过完整导出检查的最旧 .sql 与配对 tar.gz。
/// 单个删除失败只记日志，不中断其余。
pub(super) fn rotate_auto_backups(keep: i32) {
    rotate_auto_backups_in(Path::new(BACKUP_DIR), keep);
}

fn rotate_auto_backups_in(directory: &Path, keep: i32) {
    let names: Vec<String> = match std::fs::read_dir(directory) {
        Ok(entries) => entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                if !name.starts_with("auto_")
                    || !name.ends_with(".sql")
                    || !entry.file_type().ok()?.is_file()
                {
                    return None;
                }
                let mut file = File::open(entry.path()).ok()?;
                is_complete_pg_dump(&mut file).ok()?.then_some(name)
            })
            .collect(),
        Err(e) => {
            tracing::warn!("backup rotation: cannot read {}: {e}", directory.display());
            return;
        }
    };
    for sql_name in select_expired_auto_backups(names, keep.max(0) as usize) {
        for path in [
            directory.join(&sql_name),
            directory.join(uploads_archive_name(&sql_name)),
        ] {
            match std::fs::remove_file(&path) {
                Ok(()) => tracing::info!("backup rotation: deleted {}", path.display()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    tracing::warn!("backup rotation: failed to delete {}: {e}", path.display())
                }
            }
        }
    }
}
/// 构造 backups/ 下的安全路径（额外防御：校验规范化后仍在 BACKUP_DIR 内）。
///
/// 纵深防御：即便第一道白名单 `is_valid_backup_filename` 被绕过，这里也要
/// 保证结果不逃出 BACKUP_DIR。直接对 filename 做 components 检查——
/// 含 `..`（ParentDir）、绝对路径前缀（RootDir/Prefix，如 `/etc` 或 `C:\`）
/// 的 filename 一律降级为 BACKUP_DIR 本身。
///
/// 注意：不能用 `[BACKUP_DIR, filename].collect::<PathBuf>()` 后再检——
/// 当 filename 是绝对路径时，PathBuf 语义会丢弃 BACKUP_DIR 前缀（如
/// `["backups", "/etc/passwd"]` → `/etc/passwd`），导致 components 检查
/// 在错位的路径上运行而漏判。必须先检 filename 本身。
pub(super) fn backup_path(filename: &str) -> PathBuf {
    // 直接检查 filename 的 components：只允许 Normal 段。
    let filename_is_safe = std::path::Path::new(filename)
        .components()
        .all(|c| matches!(c, Component::Normal(_)));
    if filename_is_safe {
        let mut p = PathBuf::from(BACKUP_DIR);
        p.push(filename);
        p
    } else {
        // 命中 ParentDir/RootDir/Prefix/CurDir → 降级为 BACKUP_DIR
        PathBuf::from(BACKUP_DIR)
    }
}

/// 校验备份文件名是否符合白名单（非点开头，仅字母数字下划线点连字符）。
/// 拒绝 `.`、`..` 以及 `.staging`/`.import-*.tmp` 等内部隐藏项。
pub(super) fn is_valid_backup_filename(filename: &str) -> bool {
    !filename.is_empty()
        && !filename.starts_with('.')
        && filename
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// 原子入库临时文件且绝不覆盖已有目标，完成后总是清理临时路径。
pub(super) fn publish_no_overwrite(tmp_path: &Path, final_path: &Path) -> std::io::Result<()> {
    let result = std::fs::hard_link(tmp_path, final_path);
    let _ = std::fs::remove_file(tmp_path);
    result
}
/// 查询 backups/ 所在文件系统的可用空间（取最长挂载点前缀的磁盘）。
/// 预检用途：探测失败返回 None，降级为跳过预检（写入失败仍会清理并报错）。
pub(super) fn backup_partition_free_space() -> Option<u64> {
    let dir = std::fs::canonicalize(BACKUP_DIR).ok()?;
    let disks = sysinfo::Disks::new_with_refreshed_list().ok()?;
    disks
        .iter()
        .filter(|d| dir.starts_with(d.mount_point()))
        .max_by_key(|d| d.mount_point().as_os_str().len())
        .map(|d| d.available_space())
}

/// 从备份文件全文提取 `-- mode: <value>` 行的值（如 "pg_dump"/"sql-fallback"）。
/// 提取为纯函数:把文件内容作为参数传入,便于单测。
/// 缺失或格式不符返回 "unknown"。
pub(super) fn parse_backup_mode(content: &str) -> String {
    content
        .lines()
        .find(|l| l.starts_with("-- mode:"))
        .map(|l| l.trim_start_matches("-- mode:").trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_string())
}

/// 校验备份文件首行是否含本系统签名头。
/// 提取为纯函数:把首行(或全文)作为参数传入,便于单测。
pub(super) fn has_valid_signature(content: &str) -> bool {
    content
        .lines()
        .next()
        .map(|l| l.trim().contains(BACKUP_SIGNATURE))
        .unwrap_or(false)
}

/// 仅读取文件首行（上限 4 KiB，避免无换行大文件撑爆内存）。
#[cfg(test)]
pub(super) fn read_first_line(path: impl AsRef<Path>) -> std::io::Result<String> {
    use std::io::BufRead;
    let file = std::fs::File::open(path)?;
    let mut reader = std::io::BufReader::new(file.take(BACKUP_METADATA_WINDOW as u64));
    let mut line = String::new();
    reader.read_line(&mut line)?;
    Ok(line)
}

/// 从文件开头解析最多 4 KiB 内的前三行（签名、created_at、mode）。
pub(super) fn read_backup_header(file: &mut File) -> std::io::Result<(bool, String)> {
    file.rewind()?;
    let mut buffer = [0; BACKUP_METADATA_WINDOW];
    let mut length = 0;
    while length < buffer.len() {
        let read = file.read(&mut buffer[length..])?;
        if read == 0 {
            break;
        }
        length += read;
    }
    let header_len = buffer[..length]
        .split_inclusive(|&byte| byte == b'\n')
        .take(3)
        // 不解析被窗口截断的元信息行。
        .take_while(|line| length < buffer.len() || line.ends_with(b"\n"))
        .map(<[u8]>::len)
        .sum();
    let header = String::from_utf8_lossy(&buffer[..header_len]);
    Ok((has_valid_signature(&header), parse_backup_mode(&header)))
}

fn is_complete_pg_dump(file: &mut File) -> std::io::Result<bool> {
    let (valid_signature, mode) = read_backup_header(file)?;
    if !valid_signature || mode != "pg_dump" {
        return Ok(false);
    }
    let end = file.seek(SeekFrom::End(0))?;
    let start = end.saturating_sub(BACKUP_METADATA_WINDOW as u64);
    file.seek(SeekFrom::Start(start))?;
    let mut buffer = [0; BACKUP_METADATA_WINDOW];
    let tail = &mut buffer[..(end - start) as usize];
    file.read_exact(tail)?;
    // 跳过窗口开头可能被截断的行。结束标记只用来排除半成品，不证明可以恢复。
    Ok(tail
        .split(|&byte| byte == b'\n')
        .skip(usize::from(start != 0))
        .any(|line| line.strip_suffix(b"\r").unwrap_or(line) == PG_DUMP_COMPLETE))
}

pub(crate) fn list_backup_files() -> Vec<BackupInfo> {
    let Ok(entries) = std::fs::read_dir(BACKUP_DIR) else {
        return Vec::new();
    };
    let mut tarballs: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    let mut sql_entries: Vec<(String, PathBuf, std::fs::Metadata)> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if name.ends_with("_uploads.tar.gz") {
            tarballs.insert(name, meta.len());
        } else if name.ends_with(".sql") {
            sql_entries.push((name, entry.path(), meta));
        }
    }
    let mut infos: Vec<BackupInfo> = Vec::with_capacity(sql_entries.len());
    for (name, path, meta) in sql_entries {
        let mode = File::open(&path)
            .and_then(|mut file| read_backup_header(&mut file))
            .map(|(_, mode)| mode)
            .unwrap_or_else(|_| "unknown".to_string());
        let created_at = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| {
                chrono::DateTime::<Utc>::from_timestamp(d.as_secs() as i64, 0)
                    .map(|dt| dt.to_rfc3339())
                    .unwrap_or_default()
            });
        let tar_name = uploads_archive_name(&name);
        let (uploads_filename, uploads_size_bytes) = tarballs
            .get_key_value(&tar_name)
            .map(|(k, v)| (Some(k.clone()), Some(*v)))
            .unwrap_or((None, None));
        infos.push(BackupInfo {
            origin: if name.starts_with("auto_") {
                "auto"
            } else {
                "manual"
            }
            .to_string(),
            filename: name,
            size_bytes: meta.len(),
            mode,
            created_at,
            uploads_filename,
            uploads_size_bytes,
        });
    }
    // 按创建时间降序（新的在前）
    infos.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    infos
}

pub(super) fn delete_backup_files(filename: &str) -> Result<(), AppError> {
    if !is_valid_backup_filename(filename) {
        return Err(AppError::BadRequest("无效的文件名".to_string()));
    }
    let path = backup_path(filename);
    if !path.exists() {
        return Err(AppError::NotFound("备份文件不存在"));
    }
    std::fs::remove_file(&path).map_err(|_| AppError::Internal("删除失败"))?;
    // 成对清理：传 .sql 删配对 tar.gz，传 tar.gz 删配对 .sql。
    let pair = if filename.ends_with(".sql") {
        Some(uploads_archive_name(filename))
    } else {
        filename
            .strip_suffix("_uploads.tar.gz")
            .map(|stem| format!("{stem}.sql"))
    };
    if let Some(pair_name) = pair {
        match std::fs::remove_file(backup_path(&pair_name)) {
            Ok(()) | Err(_) => {} // 配对缺失/删除失败不影响主文件删除结果
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filename_accepts_normal_names() {
        for name in [
            "backup_20260702_120000.sql",
            "backup_20260702_120000_sqlfallback.sql",
            "a.sql",
            "A-B_C.123",
        ] {
            assert!(is_valid_backup_filename(name), "正常文件名应通过: {name}");
        }
    }

    #[test]
    fn filename_rejects_path_traversal() {
        // 路径穿越与点开头隐藏文件：白名单拒绝 /、..、. 及内部 .staging/.import-*.tmp。
        for evil in [
            "../etc/passwd",
            "..\\windows\\win.ini",
            "/etc/passwd",
            "a/../../b",
            "backup.sql/../../etc",
            ".",
            "..",
            ".staging",
            ".import-123.tmp",
        ] {
            assert!(!is_valid_backup_filename(evil), "路径穿越应被拒: {evil}");
        }
    }

    #[test]
    fn filename_rejects_spaces_and_special_chars() {
        // 空格、中文、shell 元字符等都不在白名单。
        for evil in [
            "backup with space.sql",
            "备份.sql",
            "a;rm -rf.sql",
            r"a\$b.sql",
            "a`b`.sql",
            "",
        ] {
            assert!(!is_valid_backup_filename(evil), "特殊字符应被拒: {evil:?}");
        }
    }

    #[test]
    fn backup_path_stays_in_backup_dir_for_normal_name() {
        let p = backup_path("backup_20260702.sql");
        assert!(p.starts_with(BACKUP_DIR), "应在 {BACKUP_DIR}/ 下");
        assert_eq!(
            p.file_name().and_then(|n| n.to_str()),
            Some("backup_20260702.sql")
        );
    }

    #[test]
    fn backup_path_collapses_traversal_to_backup_dir() {
        // 即便绕过白名单调用 backup_path(纵深防御),../ 也应被规约回 BACKUP_DIR,
        // 而非指向 backups/ 之外。Component::ParentDir / RootDir 命中即降级。
        for evil in ["../etc/passwd", "../../etc/shadow"] {
            let p = backup_path(evil);
            // 不应逃出 BACKUP_DIR(应为 BACKUP_DIR 本身,不含文件名)
            assert_eq!(
                p,
                PathBuf::from(BACKUP_DIR),
                "穿越应被规约回 {BACKUP_DIR}: {evil}"
            );
        }
    }

    #[test]
    fn backup_path_rejects_absolute_path() {
        // Component::RootDir 命中也应降级。
        let p = backup_path("/etc/passwd");
        assert_eq!(p, PathBuf::from(BACKUP_DIR));
    }

    #[test]
    fn signature_matches_exact_header() {
        let content = "-- YGGDRASIL BACKUP v1\n-- mode: pg_dump\nSELECT 1;\n";
        assert!(has_valid_signature(content));
    }

    #[test]
    fn signature_matches_with_leading_whitespace() {
        // 首行允许前导空白(trim 后匹配),容忍编辑器缩进。
        let content = "  -- YGGDRASIL BACKUP v1\nrest\n";
        assert!(has_valid_signature(content));
    }

    #[test]
    fn signature_rejects_non_system_file() {
        // 普通 SQL 文件首行不含签名 → 拒绝恢复(防任意文件读取/执行)。
        let content = "SELECT * FROM users;\n-- YGGDRASIL BACKUP v1\n";
        // 注意:签名必须在首行。第二行有签名不算。
        assert!(!has_valid_signature(content));
    }

    #[test]
    fn signature_rejects_empty_and_garbage() {
        assert!(!has_valid_signature(""));
        assert!(!has_valid_signature("garbage\n"));
        assert!(!has_valid_signature("\n\n-- YGGDRASIL BACKUP v1"));
    }

    #[test]
    fn parse_mode_pg_dump() {
        let content = "-- YGGDRASIL BACKUP v1\n-- mode: pg_dump\n...\n";
        assert_eq!(parse_backup_mode(content), "pg_dump");
    }

    #[test]
    fn parse_mode_sql_fallback() {
        let content = "-- YGGDRASIL BACKUP v1\n-- mode: sql-fallback\n\n-- table: posts\n";
        assert_eq!(parse_backup_mode(content), "sql-fallback");
    }

    #[test]
    fn parse_mode_unknown_when_absent() {
        let content = "-- YGGDRASIL BACKUP v1\nSELECT 1;\n";
        assert_eq!(parse_backup_mode(content), "unknown");
    }

    #[test]
    fn parse_mode_unknown_when_empty_value() {
        // "-- mode:" 后无值 → unknown(防空字符串显示)
        let content = "-- mode:\nrest\n";
        assert_eq!(parse_backup_mode(content), "unknown");
    }

    #[test]
    fn parse_mode_only_matches_first_occurrence() {
        // 多个 -- mode: 行取第一个。
        let content = "-- mode: pg_dump\n-- mode: sql-fallback\n";
        assert_eq!(parse_backup_mode(content), "pg_dump");
    }

    #[test]
    fn uploads_archive_name_pairs_with_sql() {
        assert_eq!(
            uploads_archive_name("backup_20260810_040000.sql"),
            "backup_20260810_040000_uploads.tar.gz"
        );
        assert_eq!(
            uploads_archive_name("auto_20260810_040000_sqlfallback.sql"),
            "auto_20260810_040000_sqlfallback_uploads.tar.gz"
        );
        // 仅剥离最后一个 `.sql` 后缀，避免双后缀文件名剥多。
        assert_eq!(
            uploads_archive_name("weird.sql.sql"),
            "weird.sql_uploads.tar.gz"
        );
    }

    #[test]
    fn backup_stamp_is_unique_within_same_instant_and_sorts_by_time() {
        use chrono::TimeZone;
        let t0 = Utc
            .with_ymd_and_hms(2026, 11, 3, 4, 0, 0)
            .single()
            .expect("合法时间");
        let first = backup_stamp(t0);
        let second = backup_stamp(t0);
        assert_ne!(first, second, "同一时刻的两次备份不得撞名");
        assert!(first.starts_with("20261103_040000_000_"), "{first}");

        // 晚 1 毫秒的备份必须排在后面，否则自动轮转会删错文件。
        let later = backup_stamp(t0 + chrono::Duration::milliseconds(1));
        let names = vec![format!("auto_{later}.sql"), format!("auto_{first}.sql")];
        assert_eq!(
            select_expired_auto_backups(names, 1),
            vec![format!("auto_{first}.sql")]
        );
    }

    #[test]
    fn create_new_backup_file_refuses_existing_file() {
        let dir = std::env::temp_dir().join(format!(
            "yggdrasil_backup_create_new_{}_{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("创建测试目录");
        let path = dir.join("backup.sql");
        std::fs::write(&path, b"existing").expect("写测试文件");

        let err = create_new_backup_file(&path).expect_err("已存在的备份不得被重新打开");
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(
            std::fs::read(&path).expect("读回"),
            b"existing",
            "原内容不得被截断"
        );
        std::fs::remove_dir_all(&dir).expect("清理测试目录");
    }

    #[test]
    fn rotation_keeps_newest_and_deletes_oldest() {
        let names: Vec<String> = [
            "auto_20260808_040000.sql",
            "auto_20260810_040000.sql",
            "auto_20260809_040000.sql",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        // 文件名时间戳定宽，乱序输入也应按时间排序。
        assert_eq!(
            select_expired_auto_backups(names, 2),
            vec!["auto_20260808_040000.sql".to_string()]
        );
    }

    #[test]
    fn rotation_empty_and_exact_keep() {
        assert!(select_expired_auto_backups(Vec::new(), 5).is_empty());
        let names: Vec<String> = ["auto_20260808_040000.sql"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert!(select_expired_auto_backups(names.clone(), 1).is_empty());
        // keep=0 全删
        assert_eq!(select_expired_auto_backups(names, 0).len(), 1);
    }
    #[test]
    fn rotation_removes_expired_sql_and_pair_but_preserves_manual_backups() {
        let dir = std::env::temp_dir().join(format!(
            "yggdrasil-backup-rotation-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir(&dir).expect("create rotation fixture directory");
        let complete = "\n-- mode: pg_dump\nSELECT 1;\n-- PostgreSQL database dump complete\n";
        let complete_crlf = "\r\n-- created_at: 2026-08-10\r\n-- mode: pg_dump\r\n\
                             SELECT 1;\r\n-- PostgreSQL database dump complete\r\n\
                             \r\n\\unrestrict token\r\n";
        let names = [
            ("backup_20260101_000000.sql", complete),
            ("auto_20260808_040000.sql", complete),
            ("auto_20260809_040000.sql", complete),
            ("auto_20260810_040000.sql", complete_crlf),
            (
                "auto_20260811_040000_sqlfallback.sql",
                "\n-- mode: sql-fallback\n1,旧数据\n",
            ),
            (
                "auto_20260812_040000.sql",
                "\n-- created_at: 2026-08-12\n-- mode: sql-fallback\n-- PostgreSQL database dump complete\n",
            ),
            (
                "auto_20260813_040000.sql",
                "\n-- mode: pg_dump\nSELECT 1;\n-- PostgreSQL database dump complete [截断]\n",
            ),
        ];
        for (name, body) in names {
            std::fs::write(dir.join(name), format!("{BACKUP_SIGNATURE}{body}"))
                .expect("write SQL fixture");
            std::fs::write(dir.join(uploads_archive_name(name)), b"uploads")
                .expect("write paired uploads fixture");
        }
        let incomplete = dir.join(".import-test.tmp");
        std::fs::write(&incomplete, b"partial").expect("write temporary import fixture");
        rotate_auto_backups_in(&dir, 2);
        for (name, _) in names {
            let should_remain = name != "auto_20260808_040000.sql";
            assert_eq!(dir.join(name).exists(), should_remain, "{name}");
            assert_eq!(
                dir.join(uploads_archive_name(name)).exists(),
                should_remain,
                "paired archive of {name}"
            );
        }
        assert!(
            incomplete.exists(),
            "rotation only removes completed automatic backups"
        );
        std::fs::remove_dir_all(&dir).expect("clean rotation fixture");
    }
}

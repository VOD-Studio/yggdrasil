//! 图片磁盘缓存定期清理任务。
//!
//! 每小时运行一次。
//! 删除超过保留时间的文件，并在总大小超过上限时按修改时间删除最旧的文件。

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const CACHE_DIR: &str = "uploads/.cache";
const BYTES_PER_MB: u64 = 1024 * 1024;
const SECS_PER_HOUR: u64 = 3600;
/// 保留期上限（小时）：防止误配极大值导致 `max_age_hours * SECS_PER_HOUR` 溢出，
/// 或 `now - max_age` 在 SystemTime 上下溢 panic（panic 会让清理任务终止进程，
/// 见 `tasks::spawn_supervised`）。10 年对图片磁盘缓存已远超合理范围。
const MAX_AGE_HOURS_CAP: u64 = 87_600; // 10 年

/// 启动图片磁盘缓存清理循环，每小时触发一次。
pub async fn run_cleanup() {
    super::run_periodic(
        "image_cache_cleanup",
        Duration::from_secs(SECS_PER_HOUR),
        cleanup_image_cache,
    )
    .await;
}

/// 读取环境变量并清理默认磁盘缓存目录。
pub async fn cleanup_image_cache() -> io::Result<()> {
    let base = Path::new(CACHE_DIR);
    let settings = crate::api::settings::runtime_image_cache_settings().await;
    let max_mb = settings.disk_cache_max_mb;
    let max_age_hours = settings.disk_cache_max_age_hours;
    let (deleted, bytes_freed) =
        cleanup_image_cache_at(base, max_mb as u64, max_age_hours as u64).await?;
    if !deleted.is_empty() {
        tracing::info!(
            "Image disk cache cleanup: removed {} files, freed {} bytes",
            deleted.len(),
            bytes_freed
        );
    }
    Ok(())
}

/// 返回配对缓存文件路径（`.dat` ↔ `.ct`），确保清理时成对移除，不留下无 `.ct` 的孤立条目。
fn cache_pair_sibling(path: &Path) -> Option<PathBuf> {
    match path.extension().and_then(|e| e.to_str()) {
        Some("dat") => Some(path.with_extension("ct")),
        Some("ct") => Some(path.with_extension("dat")),
        _ => None,
    }
}

/// 删除缓存文件并尽力一并删除配对的 `.ct`/`.dat` 兄弟文件，记录已删路径和释放字节数。
async fn remove_cache_entry_with_sibling(
    path: PathBuf,
    size: u64,
    removed_set: &mut std::collections::HashSet<PathBuf>,
    deleted: &mut Vec<PathBuf>,
    bytes_freed: &mut u64,
) -> u64 {
    if !removed_set.insert(path.clone()) {
        return 0;
    }
    let mut freed = 0u64;
    match tokio::fs::remove_file(&path).await {
        Ok(_) => {
            deleted.push(path.clone());
            *bytes_freed += size;
            freed += size;
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => return 0,
        Err(e) => {
            tracing::warn!("Failed to remove cache file {:?}: {:?}", path, e);
            return 0;
        }
    }
    if let Some(sibling) = cache_pair_sibling(&path) {
        if removed_set.insert(sibling.clone()) {
            let sibling_size = tokio::fs::metadata(&sibling)
                .await
                .map(|m| m.len())
                .unwrap_or(0);
            if tokio::fs::remove_file(&sibling).await.is_ok() {
                deleted.push(sibling);
                *bytes_freed += sibling_size;
                freed += sibling_size;
            }
        }
    }
    freed
}

/// 清理指定目录下的图片磁盘缓存。
///
/// 返回被删除文件的路径列表以及释放的总字节数。
pub async fn cleanup_image_cache_at(
    base: &Path,
    max_mb: u64,
    max_age_hours: u64,
) -> io::Result<(Vec<PathBuf>, u64)> {
    if !base.exists() {
        return Ok((Vec::new(), 0));
    }

    // C5 防护：clamp 上限防止乘法溢出；saturating_mul 双保险；checked_sub 防 SystemTime
    // 下溢 panic（极端配置/时钟回拨时 max_age 可能超过 now 距 UNIX_EPOCH 的时长）。
    let max_age_hours = max_age_hours.min(MAX_AGE_HOURS_CAP);
    let max_age = Duration::from_secs(max_age_hours.saturating_mul(SECS_PER_HOUR));
    let now = SystemTime::now();
    let cutoff = now.checked_sub(max_age).unwrap_or(SystemTime::UNIX_EPOCH);

    let mut entries: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    collect_files(base, &mut entries).await?;

    let mut deleted = Vec::new();
    let mut removed_set = std::collections::HashSet::new();
    let mut bytes_freed: u64 = 0;

    // 第一轮：删除超过保留期限的文件及其配对文件。
    let mut remaining: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    for (path, size, mtime) in entries {
        if mtime < cutoff {
            remove_cache_entry_with_sibling(
                path,
                size,
                &mut removed_set,
                &mut deleted,
                &mut bytes_freed,
            )
            .await;
        } else {
            remaining.push((path, size, mtime));
        }
    }
    remaining.retain(|(path, _, _)| !removed_set.contains(path));

    // 第二轮：若总大小仍超过上限，按修改时间从旧到新成对删除。
    let max_bytes = max_mb.saturating_mul(BYTES_PER_MB);
    let mut total: u64 = remaining.iter().map(|(_, size, _)| size).sum();
    if total > max_bytes {
        remaining.sort_by_key(|a| a.2);
        for (path, size, _) in remaining {
            if total <= max_bytes {
                break;
            }
            let freed = remove_cache_entry_with_sibling(
                path,
                size,
                &mut removed_set,
                &mut deleted,
                &mut bytes_freed,
            )
            .await;
            total = total.saturating_sub(freed);
        }
    }

    Ok((deleted, bytes_freed))
}

/// 递归收集目录下的所有常规文件，返回路径、大小与修改时间。
///
/// 跳过符号链接，避免 traversal 到 `uploads/.cache/` 外部。
async fn collect_files(
    base: &Path,
    entries: &mut Vec<(PathBuf, u64, SystemTime)>,
) -> io::Result<()> {
    let mut stack = vec![base.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let mut reader = tokio::fs::read_dir(&dir).await?;
        while let Some(entry) = reader.next_entry().await? {
            let file_type = entry.file_type().await?;
            if file_type.is_symlink() {
                continue;
            } else if file_type.is_file() {
                let metadata = entry.metadata().await?;
                let mtime = metadata.modified()?;
                entries.push((entry.path(), metadata.len(), mtime));
            } else if file_type.is_dir() {
                stack.push(entry.path());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp_cache_dir() -> PathBuf {
        std::env::temp_dir().join(format!(
            "yggdrasil_image_cache_test_{}",
            uuid::Uuid::new_v4()
        ))
    }

    fn write_with_mtime(path: &Path, content: &[u8], modified: SystemTime) {
        let mut file = std::fs::File::create_new(path).unwrap();
        file.write_all(content).unwrap();
        file.set_modified(modified).unwrap();
    }

    #[tokio::test]
    async fn cleanup_ignores_missing_directory() {
        let dir = temp_cache_dir();
        let (deleted, freed) = cleanup_image_cache_at(&dir, 1024, 168).await.unwrap();
        assert!(deleted.is_empty());
        assert_eq!(freed, 0);
    }

    #[tokio::test]
    async fn cleanup_removes_expired_files_by_age() {
        let dir = temp_cache_dir();
        tokio::fs::create_dir_all(&dir).await.unwrap();

        let old = dir.join("old.dat");
        write_with_mtime(&old, b"old content", SystemTime::UNIX_EPOCH);

        let (deleted, freed) = cleanup_image_cache_at(&dir, 1024, 0).await.unwrap();
        assert_eq!(deleted.len(), 1);
        assert!(!old.exists());
        assert!(freed > 0);

        tokio::fs::remove_dir_all(&dir).await.unwrap();
    }

    #[tokio::test]
    async fn cleanup_keeps_recent_files() {
        let dir = temp_cache_dir();
        tokio::fs::create_dir_all(&dir).await.unwrap();

        let recent = dir.join("recent.dat");
        tokio::fs::write(&recent, b"recent content").await.unwrap();

        let (deleted, freed) = cleanup_image_cache_at(&dir, 1024, 168).await.unwrap();
        assert!(deleted.is_empty());
        assert_eq!(freed, 0);
        assert!(recent.exists());

        tokio::fs::remove_dir_all(&dir).await.unwrap();
    }

    #[tokio::test]
    async fn cleanup_enforces_size_cap_by_mtime() {
        let dir = temp_cache_dir();
        tokio::fs::create_dir_all(&dir).await.unwrap();

        let f1 = dir.join("oldest.dat");
        let f2 = dir.join("middle.dat");
        let f3 = dir.join("newest.dat");
        let content = vec![0u8; 1024 * 1024];
        let now = SystemTime::now();
        for (path, seconds_ago) in [(&f1, 90), (&f2, 60), (&f3, 30)] {
            write_with_mtime(path, &content, now - Duration::from_secs(seconds_ago));
        }

        // 上限 2 MB，当前 3 MB，应删除最旧的一个文件。
        let (deleted, freed) = cleanup_image_cache_at(&dir, 2, 1000).await.unwrap();
        assert_eq!(deleted.len(), 1);
        assert!(!f1.exists());
        assert!(f2.exists());
        assert!(f3.exists());
        assert_eq!(freed, 1024 * 1024);

        tokio::fs::remove_dir_all(&dir).await.unwrap();
    }

    #[tokio::test]
    async fn cleanup_recurses_into_subdirectories() {
        let dir = temp_cache_dir();
        let sub = dir.join("nested");
        tokio::fs::create_dir_all(&sub).await.unwrap();

        let nested = sub.join("nested.dat");
        write_with_mtime(&nested, b"nested content", SystemTime::UNIX_EPOCH);

        let (deleted, _freed) = cleanup_image_cache_at(&dir, 1024, 0).await.unwrap();
        assert_eq!(deleted.len(), 1);
        assert!(!nested.exists());

        tokio::fs::remove_dir_all(&dir).await.unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cleanup_skips_links_to_files_and_directories() {
        let root = temp_cache_dir();
        let cache = root.join("cache");
        let outside = root.join("outside");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::create_dir(&outside).unwrap();
        let original = outside.join("original.webp");
        let cached = cache.join("cached.webp");
        std::fs::write(&original, b"original").unwrap();
        std::fs::write(&cached, b"cache").unwrap();
        let linked_dir = cache.join("linked-dir");
        let linked_file = cache.join("linked.webp");
        std::os::unix::fs::symlink(&outside, &linked_dir).unwrap();
        std::os::unix::fs::symlink(&original, &linked_file).unwrap();

        let (deleted, freed) = cleanup_image_cache_at(&cache, 0, 24).await.unwrap();
        assert_eq!(deleted, vec![cached]);
        assert_eq!(freed, 5);
        assert_eq!(std::fs::read(&original).unwrap(), b"original");
        assert!(linked_dir.is_symlink());
        assert!(linked_file.is_symlink());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[tokio::test]
    async fn cleanup_removes_dat_and_ct_sibling_pairs_together() {
        let dir = temp_cache_dir();
        tokio::fs::create_dir_all(&dir).await.unwrap();

        let dat = dir.join("cache_abc.dat");
        let ct = dir.join("cache_abc.ct");
        write_with_mtime(&dat, b"image-bytes", SystemTime::UNIX_EPOCH);
        // 即使 .ct 修改时间较新，删除过期 .dat 时也必须一并清理 .ct，不留半截缓存对。
        tokio::fs::write(&ct, b"image/webp").await.unwrap();

        let (deleted, _) = cleanup_image_cache_at(&dir, 1024, 1).await.unwrap();
        assert_eq!(deleted.len(), 2);
        assert!(!dat.exists());
        assert!(!ct.exists());

        tokio::fs::remove_dir_all(&dir).await.unwrap();
    }

    #[tokio::test]
    async fn cleanup_with_huge_max_age_does_not_panic() {
        // C5 回归：极大保留期不得导致 u64 乘法溢出或 SystemTime 下溢 panic。
        // 旧代码 `max_age_hours * SECS_PER_HOUR` 在 debug 溢出 panic、release 回绕；
        // 回绕后的巨大 max_age 又使 `now - max_age` 下溢 panic。
        let dir = temp_cache_dir();
        tokio::fs::create_dir_all(&dir).await.unwrap();
        let recent = dir.join("recent.dat");
        tokio::fs::write(&recent, b"recent").await.unwrap();

        // u64::MAX 小时：未加防护时会溢出/下溢；加防护后被 clamp 到 10 年上限，
        // recent 文件（刚写入）应保留。
        let (deleted, _freed) = cleanup_image_cache_at(&dir, 1024, u64::MAX).await.unwrap();
        assert!(
            deleted.is_empty(),
            "巨大 max_age 不应删除任何文件, got: {deleted:?}"
        );
        assert!(recent.exists());

        tokio::fs::remove_dir_all(&dir).await.unwrap();
    }
}

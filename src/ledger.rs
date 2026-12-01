//! 本地计费账本：把各会话的累计费用按「自然日」拆成增量，
//! 从而能汇总出「今日 / 本月」本机所有会话的总花费。
//!
//! 布局（每个会话各写各的文件，多会话并发无锁也不会互相覆盖）：
//!   ledger/last/<session_id>            该会话上次看到的累计费用
//!   ledger/days/<YYYY-MM-DD>/<session>  该会话在当天产生的费用

use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::util::{local_ymd, write_atomic};

const KEEP_DAYS: i64 = 62;

fn read_f64(p: &Path) -> Option<f64> {
    fs::read_to_string(p).ok()?.trim().parse().ok()
}

fn sanitize(session_id: &str) -> String {
    session_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(80)
        .collect()
}

pub fn update(dir: &Path, session_id: &str, cumulative: f64, today: &str, now: i64) {
    let sid = sanitize(session_id);
    if sid.is_empty() || !cumulative.is_finite() || cumulative < 0.0 {
        return;
    }
    let last_path = dir.join("last").join(&sid);
    let last = read_f64(&last_path).unwrap_or(0.0);
    if (cumulative - last).abs() < 1e-9 {
        return;
    }
    // 累计值回退说明计数被重置（如 resume），此时把当前值整体视为新增。
    let delta = if cumulative >= last {
        cumulative - last
    } else {
        cumulative
    };

    let day_dir = dir.join("days").join(today);
    if !day_dir.exists() {
        prune(dir, now);
    }
    let day_path = day_dir.join(&sid);
    let acc = read_f64(&day_path).unwrap_or(0.0);
    write_atomic(&day_path, &format!("{:.6}", acc + delta));
    write_atomic(&last_path, &format!("{cumulative:.6}"));
}

/// 汇总日期目录名以 `prefix` 开头的所有费用（`YYYY-MM-DD` 为当日，`YYYY-MM` 为当月）。
pub fn sum(dir: &Path, prefix: &str) -> f64 {
    let Ok(days) = fs::read_dir(dir.join("days")) else {
        return 0.0;
    };
    days.flatten()
        .filter(|d| d.file_name().to_string_lossy().starts_with(prefix))
        .filter_map(|d| fs::read_dir(d.path()).ok())
        .flat_map(|files| files.flatten())
        .filter_map(|f| read_f64(&f.path()))
        .sum()
}

/// 每天首次记账时清理过期数据，避免账本无限增长。
fn prune(dir: &Path, now: i64) {
    let (y, m, d) = local_ymd(now - KEEP_DAYS * 86400);
    let cutoff = format!("{y:04}-{m:02}-{d:02}");
    if let Ok(days) = fs::read_dir(dir.join("days")) {
        for e in days.flatten() {
            if e.file_name().to_string_lossy().as_ref() < cutoff.as_str() {
                let _ = fs::remove_dir_all(e.path());
            }
        }
    }
    let Some(old) = SystemTime::now().checked_sub(Duration::from_secs((KEEP_DAYS * 86400) as u64))
    else {
        return;
    };
    if let Ok(files) = fs::read_dir(dir.join("last")) {
        for e in files.flatten() {
            if e.metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|t| t < old)
            {
                let _ = fs::remove_file(e.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> std::path::PathBuf {
        let p =
            std::env::temp_dir().join(format!("one-statusline-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        p
    }

    #[test]
    fn splits_cost_by_day_and_sums_sessions() {
        let dir = tmp("ledger");
        let now = 1_795_000_000;
        update(&dir, "a", 1.0, "2026-11-20", now);
        update(&dir, "a", 1.5, "2026-11-20", now);
        update(&dir, "b", 2.0, "2026-11-20", now);
        // 会话 a 跨天：只有新增的 0.75 计入 21 日。
        update(&dir, "a", 2.25, "2026-11-21", now);
        // 重复渲染同一个值不重复记账。
        update(&dir, "a", 2.25, "2026-11-21", now);

        assert!((sum(&dir, "2026-11-20") - 3.5).abs() < 1e-6);
        assert!((sum(&dir, "2026-11-21") - 0.75).abs() < 1e-6);
        assert!((sum(&dir, "2026-11") - 4.25).abs() < 1e-6);
        assert_eq!(sum(&dir, "2026-12"), 0.0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn counter_reset_counts_as_new_spend() {
        let dir = tmp("reset");
        update(&dir, "s", 5.0, "2026-11-21", 1_795_000_000);
        update(&dir, "s", 0.5, "2026-11-21", 1_795_000_000);
        assert!((sum(&dir, "2026-11-21") - 5.5).abs() < 1e-6);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_id_is_sanitized() {
        assert_eq!(sanitize("../../etc/passwd"), "etcpasswd");
        assert_eq!(sanitize("5b905e52-7ee3"), "5b905e52-7ee3");
    }
}

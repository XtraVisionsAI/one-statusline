//! 本地计费账本：把各会话的累计费用按「自然日」切分，
//! 从而能汇总出「今日 / 本月」本机所有会话的总花费。
//!
//! 布局：
//!   ledger/last/<session_id>            该会话见过的最大累计费用
//!   ledger/days/<YYYY-MM-DD>/<session>  `起点 最大值`：当天第一次记账前的累计值，
//!                                       和当天见过的最大累计值；当天费用 = 两者之差
//!
//! 只记录「状态」而不累加「增量」，所以记账是幂等的：
//! - 同一个值渲染多次、多个渲染进程并发、旧进程晚到（累计值看起来回退）、
//!   进程在两次写入之间被杀，都不会重复记账；
//! - 并发写入最坏只会让最大值暂时偏小，下一次渲染即自愈。

use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::util::{local_ymd, write_atomic};

const KEEP_DAYS: i64 = 62;

fn read_f64(p: &Path) -> Option<f64> {
    fs::read_to_string(p).ok()?.trim().parse().ok()
}

/// 当天记录：(起点, 最大值)。兼容旧格式（单个数字 = 当天已记的增量）。
fn read_day(p: &Path) -> Option<Day> {
    let text = fs::read_to_string(p).ok()?;
    let nums: Vec<f64> = text
        .split_whitespace()
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    match nums[..] {
        [base, max] => Some(Day::Range(base, max)),
        [acc] => Some(Day::Legacy(acc)),
        _ => None,
    }
}

enum Day {
    Range(f64, f64),
    Legacy(f64),
}

impl Day {
    fn cost(&self) -> f64 {
        match *self {
            Day::Range(base, max) => (max - base).max(0.0),
            Day::Legacy(acc) => acc,
        }
    }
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
    let last = read_f64(&last_path);
    let day_dir = dir.join("days").join(today);
    let day_path = day_dir.join(&sid);

    let (base, max) = match read_day(&day_path) {
        Some(Day::Range(base, max)) => (base, max),
        // 旧格式：由「上次累计值 - 当天增量」反推当天起点，保留已记的费用。
        Some(Day::Legacy(acc)) => {
            let max = last.unwrap_or(acc).max(acc);
            (max - acc, max)
        }
        // 当天第一次记账：起点为前一天结束时的累计值（新会话为 0）。
        None => {
            if !day_dir.exists() {
                prune(dir, now);
            }
            let base = last.unwrap_or(0.0);
            (base, base)
        }
    };

    // 累计值只增不减；看起来回退的通常是晚到的旧渲染进程，直接忽略。
    if cumulative > max + 1e-9 {
        write_atomic(&day_path, &format!("{base:.6} {cumulative:.6}"));
    }
    // 先写当天记录再写 last：即使中途被杀，下次渲染也会补上 last，不会重复记账。
    if last.is_none_or(|l| cumulative > l + 1e-9) {
        write_atomic(&last_path, &format!("{cumulative:.6}"));
    }
}

/// 账本文件名就是清洗过的 session id，不含 `.`；带 `.` 的是写入中途残留的临时文件。
fn is_entry(name: &std::ffi::OsStr) -> bool {
    !name.to_string_lossy().contains('.')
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
        .filter(|f| is_entry(&f.file_name()))
        .filter_map(|f| read_day(&f.path()))
        .map(|d| d.cost())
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
    fn stale_render_arriving_late_is_ignored() {
        let dir = tmp("stale");
        let now = 1_795_000_000;
        update(&dir, "s", 1.0, "2026-11-21", now);
        update(&dir, "s", 1.5, "2026-11-21", now);
        // 旧渲染进程晚到，累计值看起来回退，不应计为新增。
        update(&dir, "s", 1.0, "2026-11-21", now);
        update(&dir, "s", 1.6, "2026-11-21", now);
        assert!((sum(&dir, "2026-11-21") - 1.6).abs() < 1e-6);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn killed_between_writes_does_not_double_count() {
        let dir = tmp("killed");
        let now = 1_795_000_000;
        update(&dir, "s", 1.0, "2026-11-21", now);
        // 模拟写完当天记录、写 last 之前被杀：last 停在旧值。
        write_atomic(&dir.join("days/2026-11-21/s"), "0.000000 2.000000");
        update(&dir, "s", 2.0, "2026-11-21", now);
        assert!((sum(&dir, "2026-11-21") - 2.0).abs() < 1e-6);
        // last 已被补上，跨天起点正确。
        update(&dir, "s", 2.5, "2026-11-22", now);
        assert!((sum(&dir, "2026-11-22") - 0.5).abs() < 1e-6);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn leftover_temp_files_are_not_summed() {
        let dir = tmp("orphan");
        update(&dir, "s", 1.0, "2026-11-21", 1_795_000_000);
        write_atomic(&dir.join("days/2026-11-21/s.tmp12345"), "0.000000 9.990000");
        assert!((sum(&dir, "2026-11-21") - 1.0).abs() < 1e-6);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_entries_are_kept_and_migrated() {
        let dir = tmp("legacy");
        let now = 1_795_000_000;
        // 旧格式：last = 累计值，当天文件 = 当天增量。
        write_atomic(&dir.join("last/s"), "3.000000");
        write_atomic(&dir.join("days/2026-11-20/s"), "2.000000");
        write_atomic(&dir.join("days/2026-11-21/s"), "1.000000");
        assert!((sum(&dir, "2026-11") - 3.0).abs() < 1e-6);
        update(&dir, "s", 3.5, "2026-11-21", now);
        assert!((sum(&dir, "2026-11-21") - 1.5).abs() < 1e-6);
        assert!((sum(&dir, "2026-11") - 3.5).abs() < 1e-6);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_id_is_sanitized() {
        assert_eq!(sanitize("../../etc/passwd"), "etcpasswd");
        assert_eq!(sanitize("5b905e52-7ee3"), "5b905e52-7ee3");
    }
}

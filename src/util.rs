use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn paint(color: u8, s: &str) -> String {
    format!("\x1b[{color}m{s}\x1b[0m")
}

pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 用户主目录：Unix 用 `HOME`；Windows 通常没有 `HOME`，只有 `USERPROFILE`。
pub fn home() -> PathBuf {
    ["HOME", "USERPROFILE"]
        .iter()
        .find_map(|k| env::var_os(k).filter(|v| !v.is_empty()))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 启动控制台子进程（git、curl）时不让 Windows 为它新开窗口。
/// 没有控制台的父进程（如后台刷新进程）启动控制台程序时，系统会
/// 分配一个新窗口，表现为周期性闪出黑框。其它平台什么也不做。
pub fn hide_console(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

/// 原子写：先写临时文件再 rename，避免并发渲染读到半截内容。
pub fn write_atomic(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    if fs::write(&tmp, content).is_ok() && fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(&tmp);
    }
}

/// 本地时区的 (年, 月, 日)。
pub fn local_ymd(t: i64) -> (i32, u32, u32) {
    // SAFETY: localtime_r / localtime_s 只写入我们提供的 tm 结构体。
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        let tt = t as libc::time_t;
        #[cfg(unix)]
        libc::localtime_r(&tt, &mut tm);
        #[cfg(windows)]
        libc::localtime_s(&mut tm, &tt);
        tm
    };
    (tm.tm_year + 1900, (tm.tm_mon + 1) as u32, tm.tm_mday as u32)
}

/// 公历日期 → 自 1970-01-01 起的天数（Howard Hinnant 算法）。
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// 自 1970-01-01 起的天数 → UTC (年, 月, 日)。
pub fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + if m <= 2 { 1 } else { 0 }, m, d)
}

/// 解析 RFC3339 / ISO8601 时间戳为 epoch 秒。
/// 兼容小数秒、`Z`、`UTC` 后缀（旧版 AWS CLI）和 `±hh:mm` 偏移。
pub fn parse_rfc3339(s: &str) -> Option<i64> {
    let s = s.trim();
    let b = s.as_bytes();
    if b.len() < 19 || !s.is_char_boundary(19) {
        return None;
    }
    let num = |a: usize, z: usize| s.get(a..z)?.parse::<i64>().ok();
    let (y, mo, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (h, mi, sec) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    if b[4] != b'-' || b[7] != b'-' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let mut rest = &s[19..];
    if let Some(frac) = rest.strip_prefix('.') {
        rest = frac.trim_start_matches(|c: char| c.is_ascii_digit());
    }
    let offset = match rest {
        "" | "Z" | "z" | "UTC" => 0,
        r if r.starts_with('+') || r.starts_with('-') => {
            let sign = if r.starts_with('-') { -1 } else { 1 };
            let digits: String = r[1..].chars().filter(|c| c.is_ascii_digit()).collect();
            if digits.len() != 4 {
                return None;
            }
            let hh: i64 = digits[..2].parse().ok()?;
            let mm: i64 = digits[2..].parse().ok()?;
            sign * (hh * 3600 + mm * 60)
        }
        _ => return None,
    };
    Some(days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + sec - offset)
}

/// 90.4k / 1M / 1.2M 风格的 token 数。
pub fn fmt_tokens(n: f64) -> String {
    let trim = |s: String| s.strip_suffix(".0").map(String::from).unwrap_or(s);
    if n < 1000.0 {
        format!("{n:.0}")
    } else if n < 999_950.0 {
        format!("{}k", trim(format!("{:.1}", n / 1000.0)))
    } else {
        format!("{}M", trim(format!("{:.1}", n / 1_000_000.0)))
    }
}

pub fn fmt_usd(v: f64) -> String {
    if v >= 100.0 {
        format!("${v:.0}")
    } else {
        format!("${v:.2}")
    }
}

/// 剩余时长：3d4h / 5h12m / 42m / <1m。
pub fn fmt_duration(secs: i64) -> String {
    let (d, h, m) = (secs / 86400, secs % 86400 / 3600, secs % 3600 / 60);
    if d > 0 {
        if h > 0 {
            format!("{d}d{h}h")
        } else {
            format!("{d}d")
        }
    } else if h > 0 {
        if m > 0 {
            format!("{h}h{m}m")
        } else {
            format!("{h}h")
        }
    } else if m > 0 {
        format!("{m}m")
    } else {
        "<1m".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339_variants() {
        let base = 1_795_247_895; // 2026-11-21T07:58:15Z
        assert_eq!(parse_rfc3339("2026-11-21T07:58:15Z"), Some(base));
        assert_eq!(parse_rfc3339("2026-11-21T07:58:15.317Z"), Some(base));
        assert_eq!(parse_rfc3339("2026-11-21T07:58:15.564611Z"), Some(base));
        assert_eq!(parse_rfc3339("2026-11-21T07:58:15UTC"), Some(base));
        assert_eq!(parse_rfc3339("2026-11-21T15:58:15+08:00"), Some(base));
        assert_eq!(parse_rfc3339("2026-11-21T07:58:15"), Some(base));
        assert_eq!(parse_rfc3339("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_rfc3339("garbage"), None);
        assert_eq!(parse_rfc3339("2026-11-21T07:58:15 nope"), None);
    }

    #[test]
    fn civil_roundtrip() {
        for days in [-1, 0, 59, 60, 365, 19_000, 20_778, 30_000] {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m, d), days);
        }
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(days_from_civil(2028, 2, 29)), (2028, 2, 29));
    }

    #[test]
    fn formatting() {
        assert_eq!(fmt_tokens(0.0), "0");
        assert_eq!(fmt_tokens(999.0), "999");
        assert_eq!(fmt_tokens(90_400.0), "90.4k");
        assert_eq!(fmt_tokens(200_000.0), "200k");
        assert_eq!(fmt_tokens(1_000_000.0), "1M");
        assert_eq!(fmt_tokens(1_250_000.0), "1.2M");
        assert_eq!(fmt_usd(1.234), "$1.23");
        assert_eq!(fmt_usd(123.4), "$123");
        assert_eq!(fmt_duration(30), "<1m");
        assert_eq!(fmt_duration(42 * 60), "42m");
        assert_eq!(fmt_duration(5 * 3600 + 12 * 60), "5h12m");
        assert_eq!(fmt_duration(3 * 86400 + 4 * 3600), "3d4h");
        assert_eq!(fmt_duration(2 * 86400), "2d");
    }
}

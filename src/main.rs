//! one-statusline — Claude Code status line.
//!
//! 从 stdin 读取 Claude Code 传入的 JSON，输出一行：
//!   ◐ 目录 │ ※ worktree/分支 │ ✽ 模型 │ ◐ 上下文 │ 💰 计费 │ 🔑 凭证有效期
//!
//! 渲染路径不做任何网络请求：one-router 的数据由后台子进程
//! (`--refresh-router`) 拉取并写入缓存，渲染时只读缓存。

mod aws;
mod config;
mod git;
mod install;
mod ledger;
mod router;
mod util;

use serde_json::Value;
use std::env;
use std::io::{self, Read};
use std::path::Path;

use config::{Action, Config, Mode, Seg, Total};
use util::{fmt_duration, fmt_tokens, fmt_usd, local_ymd, now_secs, paint};

const SEP: &str = "\x1b[37m │ \x1b[0m";

// 只用终端的 16 色，跟随用户的终端配色方案。
const C_DIR_ICON: u8 = 93;
const C_DIR: u8 = 92;
const C_GIT: u8 = 94;
const C_MODEL: u8 = 96;
const C_CTX: u8 = 95;
const C_COST: u8 = 33;
const C_OK: u8 = 32;
const C_WARN: u8 = 93;
const C_BAD: u8 = 91;

/// 凭证的有效期状态。
pub enum Expiry {
    /// 到期时间（epoch 秒）；bool 表示到期后可自动续期（如 SSO refresh token）。
    At(i64, bool),
    /// 长期凭证，不会过期。
    Never,
    /// 由 SDK 自动刷新的临时凭证（assume role、instance role、容器凭证等），无需人工续期。
    AutoRefresh,
    /// 有凭证，但本地无法得知到期时间。
    Unknown,
    /// 凭证不可用（未登录 / 已停用 / 无效），附说明。
    Invalid(String),
    /// 数据尚未就绪（后台正在拉取）。
    Pending,
    /// 凭证当前可用，但服务端不提供有效期信息（旧版 one-router）。
    Valid,
    /// 已轮换出新 key：这把只在宽限期内可用，附宽限期截止时间。
    Rotated(Option<i64>),
}

pub struct Credential {
    pub label: String,
    pub expiry: Expiry,
}

fn seg(icon: &str, icon_color: u8, text: &str, text_color: u8) -> String {
    format!("{} {}", paint(icon_color, icon), paint(text_color, text))
}

fn str_at<'a>(v: &'a Value, path: &[&str]) -> Option<&'a str> {
    let mut cur = v;
    for p in path {
        cur = cur.get(p)?;
    }
    cur.as_str().filter(|s| !s.is_empty())
}

fn basename(p: &str) -> String {
    Path::new(p)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.to_string())
}

fn context_segment(input: &Value) -> Option<String> {
    let cw = input.get("context_window")?;
    let size = cw.get("context_window_size").and_then(Value::as_f64);
    let used = cw.get("current_usage").filter(|u| u.is_object()).map(|u| {
        [
            "input_tokens",
            "cache_creation_input_tokens",
            "cache_read_input_tokens",
        ]
        .iter()
        .filter_map(|k| u.get(k).and_then(Value::as_f64))
        .sum::<f64>()
    });
    let pct = cw
        .get("used_percentage")
        .and_then(Value::as_f64)
        .or_else(|| match (used, size) {
            (Some(u), Some(s)) if s > 0.0 => Some(u / s * 100.0),
            _ => None,
        });
    let used = used.or_else(|| match (pct, size) {
        (Some(p), Some(s)) => Some(p * s / 100.0),
        _ => None,
    });

    // 会话刚开始、尚无 API 调用时 used/pct 都为空，按 0 显示。
    let pct_v = pct.unwrap_or(0.0);
    let mut text = format!("{:.0}% · {}", pct_v, fmt_tokens(used.unwrap_or(0.0)));
    if let Some(s) = size {
        text.push('/');
        text.push_str(&fmt_tokens(s));
    }
    let color = if pct_v >= 90.0 {
        C_BAD
    } else if pct_v >= 80.0 {
        C_WARN
    } else {
        C_CTX
    };
    Some(seg("◐", color, &text, color))
}

fn cost_segment(
    cfg: &Config,
    input: &Value,
    now: i64,
    router: Option<&router::Snapshot>,
) -> String {
    let session = input
        .get("cost")
        .and_then(|c| c.get("total_cost_usd"))
        .and_then(Value::as_f64);
    let mut text = fmt_usd(session.unwrap_or(0.0));
    let mut color = C_COST;

    let (y, m, d) = local_ymd(now);
    let today = format!("{y:04}-{m:02}-{d:02}");
    let dir = cfg.state_dir.join("ledger");

    // 无论显示哪种汇总，都持续记账，切换模式后数据不断档。
    if let (Some(sid), Some(cum)) = (str_at(input, &["session_id"]), session) {
        ledger::update(&dir, sid, cum, &today, now);
    }

    if cfg.total == Total::Off {
        return seg("💰", color, &text, color);
    }

    // 接入 one-router 时，以服务端的当期用量/预算为准（含 cost_rate，跨机器准确）。
    // 显示的是最接近用尽的那一层（key / user / team）。
    if let Some(b) = router.and_then(|r| r.budget.as_ref()) {
        let period = match b.period.as_deref() {
            Some("weekly") => "week",
            Some("daily") => "today",
            _ => "month",
        };
        // user / team 层的用量不只是这把 key 的，标出层名以免误读。
        let layer = if b.scope == "key" {
            String::new()
        } else {
            format!("{} ", b.scope)
        };
        text.push_str(&format!(" · {layer}{period} {}", fmt_usd(b.used)));
        if let Some(limit) = b.budget {
            text.push_str(&format!("/{}", fmt_usd(limit)));
            if b.exhausted || (limit > 0.0 && b.used / limit >= 0.9) {
                color = C_BAD;
                // 快用完或已用尽时，告诉用户额度何时恢复。
                if let Some(rem) = b.resets_at.map(|t| t - now).filter(|r| *r > 0) {
                    text.push_str(&format!(" · resets in {}", fmt_duration(rem)));
                }
            }
        }
        return seg("💰", color, &text, color);
    }

    // 否则用本地账本汇总本机所有会话。
    if cfg.total == Total::Month {
        let total = ledger::sum(&dir, &today[..7]);
        text.push_str(&format!(" · month {}", fmt_usd(total)));
    } else {
        let total = ledger::sum(&dir, &today);
        text.push_str(&format!(" · today {}", fmt_usd(total)));
    }
    seg("💰", color, &text, color)
}

fn credential_segment(cred: &Credential, now: i64) -> String {
    let (suffix, color) = match &cred.expiry {
        Expiry::At(exp, renewable) => {
            let rem = exp - now;
            if rem > 0 {
                let d = fmt_duration(rem);
                if *renewable {
                    (format!("{d}↻"), C_OK)
                } else if rem < 600 {
                    (d, C_BAD)
                } else if rem < 1800 {
                    (d, C_WARN)
                } else {
                    (d, C_OK)
                }
            } else if *renewable {
                ("renewing↻".to_string(), C_WARN)
            } else {
                ("expired".to_string(), C_BAD)
            }
        }
        Expiry::Never => ("no expiry".to_string(), C_OK),
        Expiry::AutoRefresh => ("auto↻".to_string(), C_OK),
        Expiry::Unknown => ("?".to_string(), C_OK),
        Expiry::Invalid(why) => (why.clone(), C_BAD),
        Expiry::Pending => ("…".to_string(), C_OK),
        Expiry::Valid => ("valid".to_string(), C_OK),
        Expiry::Rotated(exp) => {
            let rem = exp.map(|t| t - now).filter(|r| *r > 0);
            let text = match rem {
                Some(r) => format!("rotated, switch key {}", fmt_duration(r)),
                None => "rotated, switch key".to_string(),
            };
            // 不到一天就要失效时升级为红色。
            (
                text,
                if rem.is_some_and(|r| r >= 86400) {
                    C_WARN
                } else {
                    C_BAD
                },
            )
        }
    };
    seg("🔑", color, &format!("{} {}", cred.label, suffix), color)
}

const HELP: &str = "\
Usage: invoked by Claude Code via statusLine.command in settings.json.
Reads the session state as JSON from stdin and prints one status line.

Commands:
  install [--force]                    copy this binary to ~/.claude/one-statusline/ and point
                                       statusLine in ~/.claude/settings.json at it (the file is
                                       backed up first); --force replaces another status line
  uninstall                            remove that statusLine entry and the installed binary

Options (precedence: flags > environment > config file > defaults):
  --mode <auto|bedrock|router|plain>   where credential/cost data comes from (default: auto)
  --total <today|month|off>            local ledger total (default: today)
  --segments <a,b,...>                 segments to show, in order:
                                       dir,git,model,context,cost,credential
  --router-url <url>                   gateway URL (default: ANTHROPIC_BASE_URL)
  --router-key-env <VAR>               environment variable holding the API key
  --router-cache-ttl <seconds>         gateway data cache lifetime (default: 180)
  --aws-profile <name>                 override AWS_PROFILE
  --state-dir <dir>                    state/cache directory (default: ~/.cache/one-statusline)
  --config <file>                      config file (default: ~/.claude/one-statusline/config.toml)
  --print-config                       print the effective configuration and exit
  -V, --version, version               print version
  -h, --help, help                     print this help

Environment: ONE_STATUSLINE_MODE / _TOTAL / _SEGMENTS / _DIR / _CONFIG";

/// auto 模式按环境判断：Bedrock 开关 > 已配置网关 > plain。
fn resolve_mode(cfg: &Config) -> Mode {
    if cfg.mode != Mode::Auto {
        return cfg.mode;
    }
    let bedrock = env::var("CLAUDE_CODE_USE_BEDROCK").is_ok_and(|v| v == "1" || v == "true");
    if bedrock {
        Mode::Bedrock
    } else if router::configured(cfg) {
        Mode::Router
    } else {
        Mode::Plain
    }
}

fn main() {
    let cfg = Config::load(env::args().skip(1).collect());
    let mode = resolve_mode(&cfg);
    match cfg.action {
        Action::RefreshRouter => return router::refresh(&cfg),
        Action::Version => return println!("one-statusline {}", env!("CARGO_PKG_VERSION")),
        Action::Help => return println!("one-statusline {}\n\n{HELP}", env!("CARGO_PKG_VERSION")),
        Action::PrintConfig => return print!("{}", cfg.describe(mode)),
        Action::Install => std::process::exit(install::install(cfg.force)),
        Action::Uninstall => std::process::exit(install::uninstall(&cfg.state_dir)),
        Action::Render => {}
    }

    let mut raw = String::new();
    let _ = io::stdin().read_to_string(&mut raw);
    let input: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
    let now = now_secs();

    let cwd = str_at(&input, &["workspace", "current_dir"])
        .or_else(|| str_at(&input, &["cwd"]))
        .map(String::from)
        .or_else(|| {
            env::current_dir()
                .ok()
                .map(|p| p.to_string_lossy().into_owned())
        })
        .unwrap_or_default();

    // 只在需要时才调用 git / 读取网关缓存。
    let git = (cfg.has(Seg::Dir) || cfg.has(Seg::Git))
        .then(|| git::info(&cwd))
        .flatten();
    let router_snap = (mode == Mode::Router && (cfg.has(Seg::Cost) || cfg.has(Seg::Credential)))
        .then(|| router::snapshot(&cfg, now))
        .flatten();

    let mut segs: Vec<String> = Vec::new();
    for s in &cfg.segments {
        match s {
            // 工作目录名（在 linked worktree 中显示主仓库名，worktree 名放到 git 段）。
            Seg::Dir => {
                let name = git
                    .as_ref()
                    .and_then(|g| g.main_repo.clone())
                    .unwrap_or_else(|| basename(&cwd));
                segs.push(seg("◐", C_DIR_ICON, &name, C_DIR));
            }
            // worktree 或 git 分支。
            Seg::Git => {
                if let Some(g) = &git {
                    let wt = str_at(&input, &["worktree", "name"])
                        .map(String::from)
                        .or_else(|| g.worktree.clone());
                    segs.push(seg("※", C_GIT, &g.label(wt.as_deref()), C_GIT));
                }
            }
            Seg::Model => {
                if let Some(model) = str_at(&input, &["model", "display_name"])
                    .or_else(|| str_at(&input, &["model", "id"]))
                {
                    segs.push(seg("✽", C_MODEL, model, C_MODEL));
                }
            }
            Seg::Context => segs.extend(context_segment(&input)),
            Seg::Cost => segs.push(cost_segment(&cfg, &input, now, router_snap.as_ref())),
            Seg::Credential => {
                let cred = match mode {
                    Mode::Bedrock => Some(aws::credential(cfg.aws_profile.as_deref())),
                    // 显式 router 模式但缺地址或 key 时要明确提示，而不是悄悄不显示。
                    Mode::Router => Some(router_snap.as_ref().map(|r| r.credential()).unwrap_or(
                        Credential {
                            label: "router".into(),
                            expiry: Expiry::Invalid("not configured".into()),
                        },
                    )),
                    Mode::Plain | Mode::Auto => None,
                };
                segs.extend(cred.map(|c| credential_segment(&c, now)));
            }
        }
    }

    // 配置有问题时状态栏照常显示，并在行尾提示。
    if let Some(first) = cfg.warnings.first() {
        let more = match cfg.warnings.len() {
            1 => String::new(),
            n => format!(" (+{})", n - 1),
        };
        segs.push(paint(C_BAD, &format!("⚠ {first}{more}")));
    }

    println!("{}", segs.join(SEP));
}

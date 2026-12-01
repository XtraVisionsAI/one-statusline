//! one-router 接入：通过 `GET /v1/key` 获取 API Key 的有效期、轮换状态
//! 和各层当期预算；旧版网关（没有 `/v1/key`）退回 `GET /v1/usage`。
//!
//! `/v1/key` 不计限流、不写 usage、不刷新 last_used_at，适合轮询；
//! 注意它对已过期或预算用尽的 key 也返回 200，必须看 `expired` / `exhausted`。
//!
//! 渲染进程只读缓存；缓存过期时派生一个脱离的 `--refresh-router`
//! 子进程用 curl 拉取，下次渲染生效，因此状态栏永不被网络阻塞。

use serde_json::{json, Value};
use std::env;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use crate::config::{Config, Mode};
use crate::util::{civil_from_days, hide_console, now_secs, write_atomic};
use crate::{Credential, Expiry};

const LOCK_TTL: i64 = 15;

/// 要在计费段显示的那一层预算。
#[derive(Debug, PartialEq)]
pub struct Budget {
    /// key / user / team。
    pub scope: String,
    /// monthly / weekly / daily；旧版网关未返回时为 None。
    pub period: Option<String>,
    pub used: f64,
    /// None = 该层没设预算。
    pub budget: Option<f64>,
    pub exhausted: bool,
    /// 下个周期开始的时间（已换算到本机时钟）。
    pub resets_at: Option<i64>,
}

#[derive(Debug)]
pub struct Snapshot {
    host: String,
    /// HTTP 状态码；0 表示请求失败（不可达/超时）；None 表示尚无缓存。
    http: Option<i64>,
    /// 数据来自旧版网关的 `/v1/usage`：只知道 key 可用，不知道有效期。
    legacy: bool,
    /// key 过期时间（已换算到本机时钟）。
    expires_at: Option<i64>,
    expired: bool,
    /// 已轮换出新 key，这把只在宽限期内可用。
    rotated: bool,
    /// 鉴权失败时的 `error.code` / `error.scope` / `error.message`（小写）。
    error_code: Option<String>,
    error_scope: Option<String>,
    error_message: Option<String>,
    pub budget: Option<Budget>,
}

/// 返回 (base_url, api_key)。未配置网关或缺少 key 时返回 None。
fn endpoint(cfg: &Config) -> Option<(String, String)> {
    let nonempty = |k: &str| env::var(k).ok().filter(|v| !v.is_empty());
    let base = cfg
        .router_url
        .clone()
        .or_else(|| nonempty("ANTHROPIC_BASE_URL"))?;
    let base = base
        .trim_end_matches('/')
        .trim_end_matches("/v1")
        .to_string();
    // auto 模式下，直连官方 API 不算网关；显式 router 模式则尊重用户的选择。
    if cfg.mode != Mode::Router && host_of(&base).ends_with("anthropic.com") {
        return None;
    }
    let key = match &cfg.router_key_env {
        Some(var) => nonempty(var)?,
        None => nonempty("ANTHROPIC_AUTH_TOKEN").or_else(|| nonempty("ANTHROPIC_API_KEY"))?,
    };
    Some((base, key))
}

/// auto 模式用它判断是否接入了网关。
pub fn configured(cfg: &Config) -> bool {
    endpoint(cfg).is_some()
}

fn host_of(base: &str) -> String {
    let rest = base.split_once("://").map(|(_, r)| r).unwrap_or(base);
    let authority = rest.split(['/', '?']).next().unwrap_or(rest);
    authority
        .rsplit('@')
        .next()
        .unwrap_or(authority)
        .to_string()
}

fn cache_path(cfg: &Config, base: &str, key: &str) -> PathBuf {
    // FNV-1a：缓存按 (网关, key) 区分，文件名中不出现 key 本身。
    let mut h: u64 = 0xcbf29ce484222325;
    for b in base.bytes().chain(*b"\n").chain(key.bytes()) {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    cfg.state_dir.join(format!("router-{h:016x}.json"))
}

pub fn snapshot(cfg: &Config, now: i64) -> Option<Snapshot> {
    let (base, key) = endpoint(cfg)?;
    let path = cache_path(cfg, &base, &key);
    let cached: Option<Value> = fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());

    let fetched_at = cached
        .as_ref()
        .and_then(|c| c.get("fetched_at"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if now - fetched_at > cfg.router_cache_ttl {
        spawn_refresh(cfg, &path, now);
    }
    Some(parse(host_of(&base), cached.as_ref()))
}

/// 在设了预算的层里选最接近（或已经）用尽的一层；都没设预算时显示 key 层的用量。
fn pick_budget(layers: Vec<Budget>) -> Option<Budget> {
    let ratio = |b: &Budget| match b.budget {
        _ if b.exhausted => f64::INFINITY,
        Some(limit) if limit > 0.0 => b.used / limit,
        _ => -1.0,
    };
    // 比例相同时保留靠前的层（key → user → team）。
    layers
        .into_iter()
        .reduce(|best, b| if ratio(&b) > ratio(&best) { b } else { best })
}

/// 把缓存记录解析成快照。`cached` 是 `--refresh-router` 写下的
/// `{fetched_at, api, http, body}`。
fn parse(host: String, cached: Option<&Value>) -> Snapshot {
    let field = |k: &str| cached.and_then(|c| c.get(k));
    let body = field("body");
    let http = field("http").and_then(Value::as_i64);
    // 没有 api 标记的是升级前写下的缓存，内容来自 /v1/usage。
    let legacy = field("api").and_then(Value::as_str) != Some("key");
    let fetched_at = field("fetched_at").and_then(Value::as_i64).unwrap_or(0);
    let ok = http == Some(200);

    let error = body.and_then(|b| b.get("error"));
    let error_str = |k: &str| {
        error
            .and_then(|e| e.get(k))
            .and_then(Value::as_str)
            .map(str::to_lowercase)
    };
    let mut snap = Snapshot {
        host,
        http,
        legacy,
        expires_at: None,
        expired: false,
        rotated: false,
        error_code: error_str("code"),
        error_scope: error_str("scope"),
        error_message: error_str("message"),
        budget: None,
    };
    let Some(body) = body.filter(|_| ok) else {
        return snap;
    };

    if legacy {
        let summary = body.get("summary");
        let num = |k: &str| summary.and_then(|s| s.get(k)).and_then(Value::as_f64);
        snap.budget = num("budget_used_mtd").map(|used| Budget {
            scope: "key".to_string(),
            period: summary
                .and_then(|s| s.get("budget_period"))
                .and_then(Value::as_str)
                .map(String::from),
            used,
            budget: num("monthly_budget"),
            exhausted: false,
            resets_at: None,
        });
        return snap;
    }

    // 服务端时间戳换算到本机时钟：剩余时间以拉取那一刻的 server_time 为准，
    // 之后只用本机时钟计流逝时间，本机与网关的时钟偏差不影响结果。
    let server_time = body
        .get("server_time")
        .and_then(Value::as_i64)
        .unwrap_or(fetched_at);
    let to_local = |t: i64| fetched_at + (t - server_time);
    let flag = |k: &str| body.get(k).and_then(Value::as_bool).unwrap_or(false);

    snap.expires_at = body.get("expires_at").and_then(Value::as_i64).map(to_local);
    snap.expired = flag("expired");
    snap.rotated = flag("rotated");
    let layers = body
        .get("budgets")
        .and_then(Value::as_array)
        .map(|layers| {
            layers
                .iter()
                .map(|l| Budget {
                    scope: l
                        .get("scope")
                        .and_then(Value::as_str)
                        .unwrap_or("key")
                        .to_string(),
                    period: l.get("period").and_then(Value::as_str).map(String::from),
                    used: l.get("used").and_then(Value::as_f64).unwrap_or(0.0),
                    budget: l.get("budget").and_then(Value::as_f64),
                    exhausted: l.get("exhausted").and_then(Value::as_bool).unwrap_or(false),
                    resets_at: l.get("resets_at").and_then(Value::as_i64).map(to_local),
                })
                .collect()
        })
        .unwrap_or_default();
    snap.budget = pick_budget(layers);
    snap
}

impl Snapshot {
    /// 401/403 的原因：优先用机器可读的 `error.code`，旧版网关没有时退回匹配消息文本。
    fn auth_failure(&self) -> String {
        let msg = self.error_message.as_deref().unwrap_or("");
        let text = match self.error_code.as_deref() {
            Some("expired_key") => "expired",
            Some("inactive_key" | "inactive_owner" | "inactive_team") => "disabled",
            Some("budget_exceeded") => {
                return match &self.error_scope {
                    Some(scope) => format!("over budget ({scope})"),
                    None => "over budget".to_string(),
                }
            }
            Some("ip_not_allowed") => "IP not allowed",
            Some(_) => "invalid key",
            None if msg.contains("expired") => "expired",
            None if msg.contains("inactive") || msg.contains("deactivated") => "disabled",
            None if msg.contains("budget") => "over budget",
            None if msg.contains("address is not allowed") => "IP not allowed",
            None => "invalid key",
        };
        text.to_string()
    }

    pub fn credential(&self) -> Credential {
        let expiry = match self.http {
            None => Expiry::Pending,
            // 旧版网关：只能确认 key 可用。
            Some(200) if self.legacy => Expiry::Valid,
            // /v1/key 的 200 不代表可用，按 过期 > 预算用尽 > 已轮换 > 正常 判断。
            Some(200) if self.expired => Expiry::Invalid("expired".to_string()),
            Some(200) => match &self.budget {
                Some(b) if b.exhausted => Expiry::Invalid(format!("over budget ({})", b.scope)),
                _ if self.rotated => Expiry::Rotated(self.expires_at),
                _ => match self.expires_at {
                    Some(t) => Expiry::At(t, false),
                    None => Expiry::Never,
                },
            },
            Some(401) | Some(403) => Expiry::Invalid(self.auth_failure()),
            Some(0) => Expiry::Invalid("unreachable".to_string()),
            // /v1/key 和 /v1/usage 都没有：不是 one-router，只显示网关名。
            Some(404) | Some(405) => Expiry::Unknown,
            Some(code) => Expiry::Invalid(format!("HTTP {code}")),
        };
        Credential {
            label: self.host.clone(),
            expiry,
        }
    }
}

fn spawn_refresh(cfg: &Config, cache: &std::path::Path, now: i64) {
    // 简单的防抖锁：多个会话同时渲染时只拉取一次。
    let lock = cache.with_extension("lock");
    let locked_at = fs::read_to_string(&lock)
        .ok()
        .and_then(|s| s.trim().parse::<i64>().ok());
    if locked_at.is_some_and(|t| now - t < LOCK_TTL) {
        return;
    }
    write_atomic(&lock, &now.to_string());
    let Ok(exe) = env::current_exe() else { return };
    let mut cmd = Command::new(exe);
    cmd.args(&cfg.raw_args) // 子进程用同一份参数加载配置。
        .arg("--refresh-router")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    detach(&mut cmd);
    let _ = cmd.spawn();
}

/// 让后台刷新进程脱离状态栏：渲染进程退出或被取消后它仍能完成。
fn detach(cmd: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        // 新进程组：不随状态栏进程收到 Ctrl+C；同时不弹出控制台窗口。
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | crate::util::CREATE_NO_WINDOW);
    }
}

/// `--refresh-router` 入口：同步拉取并写缓存。
pub fn refresh(cfg: &Config) {
    let Some((base, key)) = endpoint(cfg) else {
        return;
    };
    let now = now_secs();

    let mut api = "key";
    let mut result = fetch(&format!("{base}/v1/key"), &key);
    // 旧版网关没有 /v1/key：退回 /v1/usage（它计入限流，仅作兼容）。
    if matches!(result, Some((404 | 405, _))) {
        let (y, m, _) = civil_from_days(now.div_euclid(86400));
        api = "usage";
        result = fetch(
            &format!("{base}/v1/usage?group_by=month&start_time={y:04}-{m:02}-01T00:00:00Z"),
            &key,
        );
    }

    let (http, body) = result.unwrap_or((0, Value::Null));
    let record = json!({ "fetched_at": now, "api": api, "http": http, "body": body });
    write_atomic(&cache_path(cfg, &base, &key), &record.to_string());
}

fn fetch(url: &str, key: &str) -> Option<(i64, Value)> {
    // Windows 10 1803 起系统自带 curl.exe。
    let mut cmd = Command::new("curl");
    cmd.args([
        "-sS",
        "--max-time",
        "5",
        "-w",
        "\n%{http_code}",
        "-K",
        "-",
        url,
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    hide_console(&mut cmd);
    let mut child = cmd.spawn().ok()?;
    // key 通过 stdin 的 curl 配置传入，不出现在进程参数（ps）里。
    let escaped = key.replace('\\', "\\\\").replace('"', "\\\"");
    child
        .stdin
        .take()?
        .write_all(format!("header = \"x-api-key: {escaped}\"\n").as_bytes())
        .ok()?;
    let out = child.wait_with_output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let (body, code) = text.rsplit_once('\n')?;
    Some((
        code.trim().parse().ok()?,
        serde_json::from_str(body).unwrap_or(Value::Null),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FETCHED: i64 = 2_000_000;
    const SERVER: i64 = 1_000_000; // 网关时钟与本机相差很大，结果不应受影响。

    fn key_snap(http: i64, body: Value) -> Snapshot {
        let rec = json!({ "fetched_at": FETCHED, "api": "key", "http": http, "body": body });
        parse("h".into(), Some(&rec))
    }

    fn key_body(extra: Value) -> Value {
        let mut body = json!({
            "object": "key", "key_id": "kid", "name": "laptop", "key_display": "sk-ab••cd",
            "server_time": SERVER, "expires_at": null, "expired": false, "rotated": false,
            "budgets": [
                { "scope": "key", "period": "monthly", "period_key": "2026-11", "used": 45.6,
                  "budget": 100.0, "exhausted": false, "resets_at": SERVER + 86400 * 10 },
                { "scope": "user", "name": "alice", "period": "weekly", "period_key": "2026-W47",
                  "used": 40.0, "budget": 50.0, "exhausted": false, "resets_at": SERVER + 86400 * 2 },
            ],
        });
        for (k, v) in extra.as_object().unwrap() {
            body[k] = v.clone();
        }
        body
    }

    fn invalid(s: &Snapshot) -> String {
        match s.credential().expiry {
            Expiry::Invalid(why) => why,
            _ => panic!("expected Invalid for {s:?}"),
        }
    }

    #[test]
    fn host_extraction() {
        assert_eq!(host_of("https://agent.example.com"), "agent.example.com");
        assert_eq!(host_of("http://0.0.0.0:8000/v1"), "0.0.0.0:8000");
        assert_eq!(host_of("https://u:p@h.io/x?y"), "h.io");
    }

    #[test]
    fn no_cache_is_pending() {
        assert!(matches!(
            parse("h".into(), None).credential().expiry,
            Expiry::Pending
        ));
    }

    #[test]
    fn key_without_expiry_and_most_used_layer() {
        let s = key_snap(200, key_body(json!({})));
        assert!(matches!(s.credential().expiry, Expiry::Never));
        // user 层 80% 高于 key 层 45.6%。
        let b = s.budget.unwrap();
        assert_eq!(
            (b.scope.as_str(), b.period.as_deref()),
            ("user", Some("weekly"))
        );
        assert_eq!((b.used, b.budget, b.exhausted), (40.0, Some(50.0), false));
        assert_eq!(b.resets_at, Some(FETCHED + 86400 * 2));
    }

    #[test]
    fn expiry_uses_server_clock() {
        let s = key_snap(200, key_body(json!({ "expires_at": SERVER + 3600 })));
        assert!(matches!(s.credential().expiry, Expiry::At(t, false) if t == FETCHED + 3600));
    }

    #[test]
    fn ok_status_does_not_mean_usable() {
        // 已过期：200 + expired，budgets 为空，name 省略。
        let expired = key_snap(
            200,
            json!({ "object": "key", "key_id": "kid", "key_display": "sk", "server_time": SERVER,
                    "expires_at": SERVER - 60, "expired": true, "rotated": true, "budgets": [] }),
        );
        assert_eq!(invalid(&expired), "expired");
        assert_eq!(expired.budget, None);

        // 预算用尽：200 + 某层 exhausted，即使比例更低的层排在前面。
        let mut body = key_body(json!({}));
        body["budgets"][1]["used"] = json!(50.0);
        body["budgets"][1]["exhausted"] = json!(true);
        assert_eq!(invalid(&key_snap(200, body)), "over budget (user)");
    }

    #[test]
    fn rotated_key_in_grace_period() {
        let s = key_snap(
            200,
            key_body(json!({ "rotated": true, "expires_at": SERVER + 7200 })),
        );
        assert!(matches!(s.credential().expiry, Expiry::Rotated(Some(t)) if t == FETCHED + 7200));
    }

    #[test]
    fn budget_selection() {
        let layer = |scope: &str, used: f64, budget: Option<f64>, exhausted: bool| Budget {
            scope: scope.into(),
            period: None,
            used,
            budget,
            exhausted,
            resets_at: None,
        };
        let pick = |layers| pick_budget(layers).map(|b: Budget| b.scope);
        assert_eq!(pick(vec![]), None);
        // 都没设预算：显示 key 层用量。
        assert_eq!(
            pick(vec![
                layer("key", 1.0, None, false),
                layer("user", 9.0, None, false)
            ])
            .as_deref(),
            Some("key")
        );
        // 只有 team 设了预算。
        assert_eq!(
            pick(vec![
                layer("key", 9.0, None, false),
                layer("user", 9.0, None, false),
                layer("team", 1.0, Some(100.0), false)
            ])
            .as_deref(),
            Some("team")
        );
        // 用尽的层优先于比例更高但未标记的层。
        assert_eq!(
            pick(vec![
                layer("key", 99.0, Some(100.0), false),
                layer("user", 0.0, Some(0.0), true)
            ])
            .as_deref(),
            Some("user")
        );
    }

    #[test]
    fn auth_failures_prefer_error_code() {
        let err = |code: Option<&str>, scope: Option<&str>, msg: &str| {
            let mut e = json!({ "type": "authentication_error", "message": msg });
            if let Some(c) = code {
                e["code"] = json!(c);
            }
            if let Some(s) = scope {
                e["scope"] = json!(s);
            }
            invalid(&key_snap(403, json!({ "type": "error", "error": e })))
        };
        // code 与 message 矛盾时以 code 为准。
        assert_eq!(err(Some("expired_key"), None, "whatever budget"), "expired");
        for code in ["inactive_key", "inactive_owner", "inactive_team"] {
            assert_eq!(err(Some(code), None, ""), "disabled");
        }
        assert_eq!(
            err(Some("budget_exceeded"), Some("team"), ""),
            "over budget (team)"
        );
        assert_eq!(err(Some("budget_exceeded"), None, ""), "over budget");
        assert_eq!(err(Some("ip_not_allowed"), None, ""), "IP not allowed");
        assert_eq!(err(Some("invalid_key"), None, ""), "invalid key");
        // 旧版网关没有 code：退回文本匹配。
        assert_eq!(err(None, None, "API key expired."), "expired");
        assert_eq!(
            err(None, None, "API key is inactive: budget_exceeded"),
            "disabled"
        );
        assert_eq!(
            err(None, None, "Budget exceeded for this API key."),
            "over budget"
        );
        assert_eq!(
            err(
                None,
                None,
                "Client address is not allowed for this API key."
            ),
            "IP not allowed"
        );
        assert_eq!(err(None, None, "Invalid API key."), "invalid key");
    }

    #[test]
    fn legacy_usage_fallback() {
        let summary =
            json!({ "budget_used_mtd": 3.2, "monthly_budget": 50.0, "budget_period": "weekly" });
        // 带 api=usage 标记的，以及升级前没有标记的缓存，都按 /v1/usage 解析。
        for rec in [
            json!({ "fetched_at": FETCHED, "api": "usage", "http": 200, "body": { "summary": summary } }),
            json!({ "fetched_at": FETCHED, "http": 200, "body": { "summary": summary } }),
        ] {
            let s = parse("h".into(), Some(&rec));
            assert!(matches!(s.credential().expiry, Expiry::Valid));
            let b = s.budget.unwrap();
            assert_eq!(
                (b.used, b.budget, b.period.as_deref()),
                (3.2, Some(50.0), Some("weekly"))
            );
        }
    }

    #[test]
    fn transport_and_non_router_states() {
        let usage = |http: i64| {
            parse(
                "h".into(),
                Some(&json!({ "fetched_at": FETCHED, "api": "usage", "http": http, "body": null })),
            )
        };
        assert_eq!(invalid(&usage(0)), "unreachable");
        assert_eq!(invalid(&usage(502)), "HTTP 502");
        // /v1/key 404 之后 /v1/usage 也 404：不是 one-router。
        assert!(matches!(usage(404).credential().expiry, Expiry::Unknown));
    }
}

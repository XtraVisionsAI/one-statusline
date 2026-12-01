//! 配置：命令行参数 > 环境变量 > 配置文件 > 默认值。
//!
//! 配置出错不会让状态栏消失：无效项被忽略并记入 `warnings`，
//! 渲染时在行尾显示 `⚠`，`--print-config` 可查看全部细节。

use std::env;
use std::fs;
use std::path::PathBuf;

use crate::util::home;

/// 凭证/计费的数据来源。
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    /// 按环境变量自动判断（默认）。
    Auto,
    /// AWS Bedrock：凭证有效期读本地 AWS 配置，计费用本地账本。
    Bedrock,
    /// one-router 网关：key 有效期与用量/预算来自服务端。
    Router,
    /// 不显示凭证段，计费用本地账本（官方 API / 订阅）。
    Plain,
}

/// 本地账本的汇总口径。
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Total {
    Today,
    Month,
    Off,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Seg {
    Dir,
    Git,
    Model,
    Context,
    Cost,
    Credential,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    Render,
    RefreshRouter,
    PrintConfig,
    Version,
    Help,
    Install,
    Uninstall,
}

impl Mode {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "auto" => Mode::Auto,
            "bedrock" | "aws" => Mode::Bedrock,
            "router" | "one-router" => Mode::Router,
            "plain" | "none" => Mode::Plain,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Mode::Auto => "auto",
            Mode::Bedrock => "bedrock",
            Mode::Router => "router",
            Mode::Plain => "plain",
        }
    }
}

impl Total {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "today" | "day" => Total::Today,
            "month" => Total::Month,
            "off" | "session" | "none" => Total::Off,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Total::Today => "today",
            Total::Month => "month",
            Total::Off => "off",
        }
    }
}

impl Seg {
    const ALL: [Seg; 6] = [
        Seg::Dir,
        Seg::Git,
        Seg::Model,
        Seg::Context,
        Seg::Cost,
        Seg::Credential,
    ];

    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "dir" | "directory" => Seg::Dir,
            "git" | "branch" | "worktree" => Seg::Git,
            "model" => Seg::Model,
            "context" | "ctx" => Seg::Context,
            "cost" => Seg::Cost,
            "credential" | "cred" => Seg::Credential,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Seg::Dir => "dir",
            Seg::Git => "git",
            Seg::Model => "model",
            Seg::Context => "context",
            Seg::Cost => "cost",
            Seg::Credential => "credential",
        }
    }
}

pub struct Config {
    pub action: Action,
    /// `install --force`：替换已有的其它状态栏。
    pub force: bool,
    pub mode: Mode,
    pub total: Total,
    pub segments: Vec<Seg>,
    /// 网关地址；未设置时用 `ANTHROPIC_BASE_URL`。
    pub router_url: Option<String>,
    /// 存放 API key 的环境变量名；未设置时依次取
    /// `ANTHROPIC_AUTH_TOKEN`、`ANTHROPIC_API_KEY`。key 本身不写入配置文件。
    pub router_key_env: Option<String>,
    pub router_cache_ttl: i64,
    /// 覆盖 `AWS_PROFILE`。
    pub aws_profile: Option<String>,
    pub state_dir: PathBuf,
    /// 实际加载的配置文件。
    pub config_path: Option<PathBuf>,
    pub warnings: Vec<String>,
    /// 原始命令行参数，派生后台刷新进程时原样传递，保证两边配置一致。
    pub raw_args: Vec<String>,
}

/// 命令行 `--<key>` 接受的配置项（`--config` 另行处理）。
const KEYS: [&str; 8] = [
    "mode",
    "total",
    "segments",
    "router-url",
    "router-key-env",
    "router-cache-ttl",
    "aws-profile",
    "state-dir",
];

const ENV: [(&str, &str); 4] = [
    ("ONE_STATUSLINE_MODE", "mode"),
    ("ONE_STATUSLINE_TOTAL", "total"),
    ("ONE_STATUSLINE_SEGMENTS", "segments"),
    ("ONE_STATUSLINE_DIR", "state-dir"),
];

fn expand(path: &str) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => home().join(rest),
        None => PathBuf::from(path),
    }
}

fn toml_to_string(v: &toml::Value) -> String {
    match v {
        toml::Value::String(s) => s.clone(),
        toml::Value::Array(a) => a.iter().map(toml_to_string).collect::<Vec<_>>().join(","),
        other => other.to_string(),
    }
}

impl Config {
    fn defaults() -> Self {
        Config {
            action: Action::Render,
            force: false,
            mode: Mode::Auto,
            total: Total::Today,
            segments: Seg::ALL.to_vec(),
            router_url: None,
            router_key_env: None,
            router_cache_ttl: 180,
            aws_profile: None,
            state_dir: home().join(".cache").join("one-statusline"),
            config_path: None,
            warnings: Vec::new(),
            raw_args: Vec::new(),
        }
    }

    pub fn load(args: Vec<String>) -> Self {
        let get_env = |k: &str| env::var(k).ok().filter(|v| !v.is_empty());
        let default_file = [
            ".claude/one-statusline/config.toml",
            ".config/one-statusline/config.toml",
        ]
        .iter()
        .map(|p| home().join(p))
        .find(|p| p.is_file());
        Self::load_from(args, get_env, default_file)
    }

    /// `default_file` 是未显式指定配置文件时使用的默认位置（已确认存在）。
    fn load_from(
        args: Vec<String>,
        get_env: impl Fn(&str) -> Option<String>,
        default_file: Option<PathBuf>,
    ) -> Self {
        let mut cfg = Self::defaults();
        cfg.raw_args = args
            .iter()
            .filter(|a| *a != "--refresh-router")
            .cloned()
            .collect();

        // 1. 先扫一遍命令行：确定动作和配置文件位置，配置项留到最后应用。
        let mut cli: Vec<(String, String)> = Vec::new();
        let mut explicit: Option<String> = None;
        let mut it = args.into_iter().peekable();
        while let Some(arg) = it.next() {
            match arg.as_str() {
                "--refresh-router" => cfg.action = Action::RefreshRouter,
                "--print-config" => cfg.action = Action::PrintConfig,
                "--version" | "-V" | "version" => cfg.action = Action::Version,
                "--help" | "-h" | "help" => cfg.action = Action::Help,
                "install" => cfg.action = Action::Install,
                "uninstall" => cfg.action = Action::Uninstall,
                "--force" => cfg.force = true,
                _ => {
                    let Some(body) = arg.strip_prefix("--") else {
                        cfg.warnings.push(format!("unknown argument {arg}"));
                        continue;
                    };
                    let (key, inline) = match body.split_once('=') {
                        Some((k, v)) => (k.to_string(), Some(v.to_string())),
                        None => (body.to_string(), None),
                    };
                    if key != "config" && !KEYS.contains(&key.as_str()) {
                        cfg.warnings.push(format!("unknown option --{key}"));
                        continue;
                    }
                    // 下一个参数若是另一个选项，说明当前选项漏了值。
                    let Some(value) = inline.or_else(|| it.next_if(|n| !n.starts_with("--")))
                    else {
                        cfg.warnings.push(format!("--{key} requires a value"));
                        continue;
                    };
                    if key == "config" {
                        explicit = Some(value);
                    } else {
                        cli.push((key, value));
                    }
                }
            }
        }

        // 2. 配置文件。
        let path = explicit
            .or_else(|| get_env("ONE_STATUSLINE_CONFIG"))
            .map(|p| expand(&p))
            .or(default_file);
        if let Some(path) = path {
            match fs::read_to_string(&path) {
                Ok(text) => cfg.apply_toml(&text),
                Err(e) => cfg
                    .warnings
                    .push(format!("cannot read {}: {e}", path.display())),
            }
            cfg.config_path = Some(path);
        }

        // 3. 环境变量，4. 命令行。
        for (var, key) in ENV {
            if let Some(v) = get_env(var) {
                cfg.set(key, &v, var);
            }
        }
        for (key, value) in cli {
            cfg.set(&key, &value, &format!("--{key}"));
        }
        cfg
    }

    fn apply_toml(&mut self, text: &str) {
        let table = match text.parse::<toml::Table>() {
            Ok(t) => t,
            Err(e) => {
                let msg = e.to_string();
                self.warnings.push(format!(
                    "invalid config file: {}",
                    msg.lines().next().unwrap_or("")
                ));
                return;
            }
        };
        for (k, v) in &table {
            match (k.as_str(), v) {
                ("mode" | "segments", _) => self.set(k, &toml_to_string(v), k),
                ("state_dir", _) => self.set("state-dir", &toml_to_string(v), k),
                ("cost" | "router" | "aws", toml::Value::Table(sub)) => {
                    for (sk, sv) in sub {
                        let key = match (k.as_str(), sk.as_str()) {
                            ("cost", "total") => "total",
                            ("router", "url") => "router-url",
                            ("router", "key_env") => "router-key-env",
                            ("router", "cache_ttl") => "router-cache-ttl",
                            ("aws", "profile") => "aws-profile",
                            _ => {
                                self.warnings.push(format!("unknown config key {k}.{sk}"));
                                continue;
                            }
                        };
                        self.set(key, &toml_to_string(sv), &format!("{k}.{sk}"));
                    }
                }
                _ => self.warnings.push(format!("unknown config key {k}")),
            }
        }
    }

    /// 校验并应用一个配置项；`src` 是它的来源，用于报错。
    fn set(&mut self, key: &str, val: &str, src: &str) {
        let val = val.trim();
        let invalid = |expect: &str| format!("invalid {src}={val} (expected {expect})");
        let problem = match key {
            "mode" => match Mode::parse(val) {
                Some(m) => {
                    self.mode = m;
                    None
                }
                None => Some(invalid("auto|bedrock|router|plain")),
            },
            "total" => match Total::parse(val) {
                Some(t) => {
                    self.total = t;
                    None
                }
                None => Some(invalid("today|month|off")),
            },
            "segments" => {
                let names: Vec<&str> = val
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect();
                let parsed: Option<Vec<Seg>> = names.iter().map(|n| Seg::parse(n)).collect();
                match parsed {
                    Some(mut segs) if !segs.is_empty() => {
                        let mut seen = Vec::new();
                        segs.retain(|s| {
                            !seen.contains(s) && {
                                seen.push(*s);
                                true
                            }
                        });
                        self.segments = segs;
                        None
                    }
                    _ => Some(invalid("a subset of dir,git,model,context,cost,credential")),
                }
            }
            "router-cache-ttl" => match val.parse::<i64>() {
                Ok(n) if n >= 30 => {
                    self.router_cache_ttl = n;
                    None
                }
                _ => Some(invalid("seconds, at least 30")),
            },
            _ if val.is_empty() => Some(invalid("a non-empty value")),
            "router-url" => {
                self.router_url = Some(val.to_string());
                None
            }
            "router-key-env" => {
                self.router_key_env = Some(val.to_string());
                None
            }
            "aws-profile" => {
                self.aws_profile = Some(val.to_string());
                None
            }
            "state-dir" => {
                self.state_dir = expand(val);
                None
            }
            _ => Some(format!("unknown setting {src}")),
        };
        self.warnings.extend(problem);
    }

    pub fn has(&self, seg: Seg) -> bool {
        self.segments.contains(&seg)
    }

    /// `--print-config` 的输出：生效的配置及其问题。`resolved` 是 auto 判定后的模式。
    pub fn describe(&self, resolved: Mode) -> String {
        let opt =
            |v: &Option<String>, fallback: &str| v.clone().unwrap_or_else(|| fallback.to_string());
        let segs: Vec<&str> = self.segments.iter().map(|s| s.name()).collect();
        let mut out = format!(
            "config file      : {}\nmode             : {}{}\nsegments         : {}\ncost.total       : {}\nrouter.url       : {}\nrouter.key_env   : {}\nrouter.cache_ttl : {}\naws.profile      : {}\nstate_dir        : {}\n",
            self.config_path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "(none)".into()),
            self.mode.name(),
            if self.mode == Mode::Auto { format!(" → {}", resolved.name()) } else { String::new() },
            segs.join(","),
            self.total.name(),
            opt(&self.router_url, "(ANTHROPIC_BASE_URL)"),
            opt(&self.router_key_env, "(ANTHROPIC_AUTH_TOKEN / ANTHROPIC_API_KEY)"),
            self.router_cache_ttl,
            opt(&self.aws_profile, "(AWS_PROFILE)"),
            self.state_dir.display(),
        );
        for w in &self.warnings {
            out.push_str(&format!("warning          : {w}\n"));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(args: &[&str], env: &[(&str, &str)], file: Option<&str>) -> Config {
        let env: Vec<(String, String)> = env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let path = file.map(|text| {
            static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let p = std::env::temp_dir().join(format!(
                "one-statusline-cfg-{}-{n}.toml",
                std::process::id()
            ));
            fs::write(&p, text).unwrap();
            p
        });
        let cfg = Config::load_from(
            args.iter().map(|s| s.to_string()).collect(),
            |k| env.iter().find(|(ek, _)| ek == k).map(|(_, v)| v.clone()),
            path.clone(),
        );
        if let Some(p) = path {
            let _ = fs::remove_file(p);
        }
        cfg
    }

    const FILE: &str = r#"
mode = "router"
segments = ["dir", "model", "cost"]

[cost]
total = "month"

[router]
url = "https://gw.example.com"
key_env = "MY_KEY"
cache_ttl = 60

[aws]
profile = "work"
"#;

    #[test]
    fn defaults_without_any_input() {
        let c = load(&[], &[], None);
        assert_eq!(
            (c.mode, c.total, c.action),
            (Mode::Auto, Total::Today, Action::Render)
        );
        assert_eq!(c.segments, Seg::ALL.to_vec());
        assert!(c.warnings.is_empty());
    }

    #[test]
    fn reads_config_file() {
        let c = load(&[], &[], Some(FILE));
        assert_eq!((c.mode, c.total), (Mode::Router, Total::Month));
        assert_eq!(c.segments, vec![Seg::Dir, Seg::Model, Seg::Cost]);
        assert_eq!(c.router_url.as_deref(), Some("https://gw.example.com"));
        assert_eq!(c.router_key_env.as_deref(), Some("MY_KEY"));
        assert_eq!(c.router_cache_ttl, 60);
        assert_eq!(c.aws_profile.as_deref(), Some("work"));
        assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    }

    #[test]
    fn precedence_cli_over_env_over_file() {
        let env = [
            ("ONE_STATUSLINE_MODE", "plain"),
            ("ONE_STATUSLINE_TOTAL", "off"),
        ];
        let c = load(&[], &env, Some(FILE));
        assert_eq!((c.mode, c.total), (Mode::Plain, Total::Off));

        let c = load(
            &["--mode", "bedrock", "--segments=git,ctx"],
            &env,
            Some(FILE),
        );
        assert_eq!((c.mode, c.total), (Mode::Bedrock, Total::Off));
        assert_eq!(c.segments, vec![Seg::Git, Seg::Context]);
        assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    }

    #[test]
    fn invalid_values_are_ignored_with_warnings() {
        let c = load(
            &[
                "--mode",
                "nope",
                "--bogus",
                "x",
                "--total",
                "--segments",
                "dir,wat",
                "stray",
            ],
            &[],
            Some("mode = \"router\"\nunknown = 1\n[router]\ncache_ttl = 5\nwat = 1\n"),
        );
        // 无效的命令行值不覆盖配置文件里的有效值。
        assert_eq!(c.mode, Mode::Router);
        assert_eq!(c.total, Total::Today);
        assert_eq!(c.segments, Seg::ALL.to_vec());
        assert_eq!(c.router_cache_ttl, 180);
        assert_eq!(c.warnings.len(), 9, "{:?}", c.warnings);
    }

    #[test]
    fn broken_toml_falls_back_to_defaults() {
        let c = load(&[], &[], Some("mode = [unterminated"));
        assert_eq!(c.mode, Mode::Auto);
        assert_eq!(c.warnings.len(), 1);
    }

    #[test]
    fn actions_and_refresh_args() {
        let c = load(&["--mode", "router", "--refresh-router"], &[], None);
        assert_eq!(c.action, Action::RefreshRouter);
        // 派生子进程时由调用方追加 --refresh-router，这里不重复保留。
        assert_eq!(c.raw_args, vec!["--mode", "router"]);
        assert_eq!(
            load(&["--print-config"], &[], None).action,
            Action::PrintConfig
        );
        assert_eq!(load(&["-V"], &[], None).action, Action::Version);
        for flag in ["--help", "-h", "help"] {
            assert_eq!(load(&[flag], &[], None).action, Action::Help);
        }
        let c = load(&["install", "--force"], &[], None);
        assert_eq!(
            (c.action, c.force, c.warnings.len()),
            (Action::Install, true, 0)
        );
        assert_eq!(load(&["uninstall"], &[], None).action, Action::Uninstall);
        assert!(!load(&["install"], &[], None).force);
    }

    #[test]
    fn segments_are_deduplicated() {
        let c = load(&["--segments", "cost,dir,cost"], &[], None);
        assert_eq!(c.segments, vec![Seg::Cost, Seg::Dir]);
    }
}

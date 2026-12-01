//! AWS 凭证有效期（Bedrock 模式）。只读本地文件，不调用 AWS API。

use serde_json::Value;
use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::PathBuf;

use crate::util::{home, parse_rfc3339};
use crate::{Credential, Expiry};

type Ini = HashMap<String, HashMap<String, String>>;

fn parse_ini(text: &str) -> Ini {
    let mut out: Ini = HashMap::new();
    let mut section = String::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.trim().to_string();
            out.entry(section.clone()).or_default();
        } else if let Some((k, v)) = line.split_once('=') {
            out.entry(section.clone())
                .or_default()
                .insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    out
}

fn env_path(var: &str, default: &[&str]) -> PathBuf {
    match env::var(var) {
        Ok(p) if !p.is_empty() => PathBuf::from(p),
        _ => default.iter().fold(home(), |p, s| p.join(s)),
    }
}

fn nonempty_env(var: &str) -> Option<String> {
    env::var(var).ok().filter(|v| !v.is_empty())
}

/// 临时凭证写入 credentials 文件时，各工具使用的到期时间字段名。
const EXPIRY_KEYS: [&str; 5] = [
    "expiration",
    "aws_expiration",
    "aws_session_expiration",
    "x_security_token_expires",
    "aws_credential_expiration",
];

fn static_or_session(section: &HashMap<String, String>) -> Option<Expiry> {
    if !section.contains_key("aws_access_key_id") {
        return None;
    }
    if !section.contains_key("aws_session_token") {
        return Some(Expiry::Never);
    }
    Some(
        EXPIRY_KEYS
            .iter()
            .find_map(|k| section.get(*k).and_then(|v| parse_rfc3339(v)))
            .map(|t| Expiry::At(t, false))
            .unwrap_or(Expiry::Unknown),
    )
}

/// 在 SSO token 缓存中找到与 start URL 匹配、到期最晚的 access token。
fn sso_token(start_url: &str) -> Expiry {
    let dir = home().join(".aws").join("sso").join("cache");
    let want = start_url.trim_end_matches('/');
    let mut best: Option<(i64, bool)> = None;
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry.path().extension().is_none_or(|e| e != "json") {
            continue;
        }
        let Some(v) = fs::read_to_string(entry.path())
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        else {
            continue;
        };
        if v.get("accessToken").and_then(Value::as_str).is_none() {
            continue; // 客户端注册文件，不是 token。
        }
        let url_matches = ["startUrl", "issuerUrl"].iter().any(|k| {
            v.get(k)
                .and_then(Value::as_str)
                .is_some_and(|u| u.trim_end_matches('/') == want)
        });
        let Some(exp) = v
            .get("expiresAt")
            .and_then(Value::as_str)
            .and_then(parse_rfc3339)
        else {
            continue;
        };
        if url_matches && best.is_none_or(|(b, _)| exp > b) {
            let renewable = v.get("refreshToken").and_then(Value::as_str).is_some();
            best = Some((exp, renewable));
        }
    }
    match best {
        Some((exp, renewable)) => Expiry::At(exp, renewable),
        None => Expiry::Invalid("not logged in".to_string()),
    }
}

/// 环境变量里的密钥（`AWS_ACCESS_KEY_ID` 等）。没有时返回 `None`。
fn env_keys() -> Option<Expiry> {
    nonempty_env("AWS_ACCESS_KEY_ID")?;
    if nonempty_env("AWS_SESSION_TOKEN").is_none() {
        return Some(Expiry::Never);
    }
    Some(
        nonempty_env("AWS_CREDENTIAL_EXPIRATION")
            .and_then(|v| parse_rfc3339(&v))
            .map(|t| Expiry::At(t, false))
            .unwrap_or(Expiry::Unknown),
    )
}

/// 用源凭证 assume role 后的有效期：源凭证长期有效时，SDK 会自动重新 assume。
fn assumed(source: Expiry) -> Expiry {
    match source {
        Expiry::Never => Expiry::AutoRefresh,
        other => other,
    }
}

/// Web identity token 文件由平台（EKS、CI 等）轮换，存在即可自动换取 role 凭证。
fn web_identity(token_file: &str) -> Expiry {
    if fs::metadata(token_file).is_ok_and(|m| m.is_file()) {
        Expiry::AutoRefresh
    } else {
        Expiry::Invalid("token file missing".to_string())
    }
}

fn config_section<'a>(profile: &str, config: &'a Ini) -> Option<&'a HashMap<String, String>> {
    if profile == "default" {
        config
            .get("default")
            .or_else(|| config.get("profile default"))
    } else {
        config.get(&format!("profile {profile}"))
    }
}

/// 解析 profile 的凭证有效期。profile 里没有任何凭证来源时返回 `None`，
/// 此时 SDK 会继续尝试默认链的后续环节（见 [`default_chain`]）。
fn resolve(profile: &str, config: &Ini, creds: &Ini, depth: u8) -> Option<Expiry> {
    if depth > 5 {
        return Some(Expiry::Invalid("source_profile loop".to_string()));
    }
    let cfg_section = config_section(profile, config);
    let static_keys = || {
        creds
            .get(profile)
            .and_then(static_or_session)
            .or_else(|| cfg_section.and_then(static_or_session))
    };

    if let Some(sec) = cfg_section {
        if sec.contains_key("role_arn") {
            let expiry = if let Some(src) = sec.get("source_profile") {
                // source_profile 指向自身时，用的是自身的静态密钥。
                let source = if src == profile {
                    static_keys()
                } else {
                    resolve(src, config, creds, depth + 1)
                };
                source
                    .map(assumed)
                    .unwrap_or_else(|| Expiry::Invalid(format!("no credentials in {src}")))
            } else if let Some(cs) = sec.get("credential_source") {
                match cs.as_str() {
                    "Environment" => env_keys()
                        .map(assumed)
                        .unwrap_or_else(|| Expiry::Invalid("no env credentials".to_string())),
                    "Ec2InstanceMetadata" | "EcsContainer" => Expiry::AutoRefresh,
                    _ => Expiry::Invalid(format!("bad credential_source {cs}")),
                }
            } else if let Some(file) = sec.get("web_identity_token_file") {
                web_identity(file)
            } else {
                Expiry::Invalid("role_arn without source".to_string())
            };
            // 需要 MFA 时 SDK 无法在后台自动重新 assume，何时要重新输入验证码本地无从得知。
            return Some(match expiry {
                Expiry::AutoRefresh if sec.contains_key("mfa_serial") => Expiry::Unknown,
                e => e,
            });
        }

        // SSO：新式 sso_session 引用，或旧式直接写在 profile 里的 sso_start_url。
        let start_url = sec
            .get("sso_session")
            .and_then(|name| config.get(&format!("sso-session {name}")))
            .and_then(|s| s.get("sso_start_url"))
            .or_else(|| sec.get("sso_start_url"));
        if let Some(url) = start_url {
            return Some(sso_token(url));
        }
    }

    static_keys().or_else(|| {
        // credential_process 等外部来源，本地无法得知有效期。
        cfg_section
            .is_some_and(|s| s.contains_key("credential_process"))
            .then_some(Expiry::Unknown)
    })
}

/// role profile 链上是否有 `mfa_serial`。
fn needs_mfa(profile: &str, config: &Ini, depth: u8) -> bool {
    let Some(sec) = config_section(profile, config).filter(|_| depth <= 5) else {
        return false;
    };
    if !sec.contains_key("role_arn") {
        return false;
    }
    sec.contains_key("mfa_serial")
        || sec
            .get("source_profile")
            .filter(|src| *src != profile)
            .is_some_and(|src| needs_mfa(src, config, depth + 1))
}

/// 本机是否为 EC2 实例（只读 DMI / hypervisor 信息，不访问 IMDS）。
fn on_ec2() -> bool {
    if cfg!(not(target_os = "linux")) {
        return false;
    }
    let read = |p: &str| fs::read_to_string(p).unwrap_or_default();
    read("/sys/devices/virtual/dmi/id/sys_vendor").trim() == "Amazon EC2"
        || read("/sys/devices/virtual/dmi/id/board_asset_tag")
            .trim()
            .starts_with("i-")
        || read("/sys/hypervisor/uuid")
            .to_ascii_lowercase()
            .starts_with("ec2")
}

/// 配置文件里找不到凭证时，SDK 默认链的后续环节：web identity、容器凭证、EC2 instance role。
fn default_chain() -> Option<(&'static str, Expiry)> {
    if let (Some(file), Some(_)) = (
        nonempty_env("AWS_WEB_IDENTITY_TOKEN_FILE"),
        nonempty_env("AWS_ROLE_ARN"),
    ) {
        return Some(("aws:web-identity", web_identity(&file)));
    }
    if nonempty_env("AWS_CONTAINER_CREDENTIALS_RELATIVE_URI").is_some()
        || nonempty_env("AWS_CONTAINER_CREDENTIALS_FULL_URI").is_some()
    {
        return Some(("aws:container", Expiry::AutoRefresh));
    }
    let imds_disabled =
        nonempty_env("AWS_EC2_METADATA_DISABLED").is_some_and(|v| v.eq_ignore_ascii_case("true"));
    if !imds_disabled && on_ec2() {
        return Some(("aws:ec2-role", Expiry::AutoRefresh));
    }
    None
}

/// `profile_override` 来自配置（`aws.profile` / `--aws-profile`），优先于 `AWS_PROFILE`。
pub fn credential(profile_override: Option<&str>) -> Credential {
    // Bedrock API Key（bearer token）优先于 SigV4 凭证。
    if nonempty_env("AWS_BEARER_TOKEN_BEDROCK").is_some() {
        return Credential {
            label: "bedrock-key".into(),
            expiry: Expiry::Unknown,
        };
    }

    let profile = profile_override
        .map(String::from)
        .or_else(|| nonempty_env("AWS_PROFILE"));

    // 未指定 profile 时，环境变量里的密钥优先（与 AWS SDK 默认链一致）。
    if profile.is_none() {
        if let Some(expiry) = env_keys() {
            return Credential {
                label: "aws:env".into(),
                expiry,
            };
        }
    }

    let profile = profile.unwrap_or_else(|| "default".to_string());
    let read = |p: PathBuf| parse_ini(&fs::read_to_string(p).unwrap_or_default());
    let config = read(env_path("AWS_CONFIG_FILE", &[".aws", "config"]));
    let creds = read(env_path(
        "AWS_SHARED_CREDENTIALS_FILE",
        &[".aws", "credentials"],
    ));

    if let Some(expiry) = resolve(&profile, &config, &creds, 0) {
        let mfa = if needs_mfa(&profile, &config, 0) {
            "(mfa)"
        } else {
            ""
        };
        return Credential {
            label: format!("aws:{profile}{mfa}"),
            expiry,
        };
    }
    if let Some((label, expiry)) = default_chain() {
        return Credential {
            label: label.into(),
            expiry,
        };
    }
    let exists = config_section(&profile, &config).is_some() || creds.contains_key(&profile);
    let why = if exists {
        "no credentials"
    } else {
        "no such profile"
    };
    Credential {
        label: format!("aws:{profile}"),
        expiry: Expiry::Invalid(why.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = "
[default]
region = us-east-1

[sso-session corp]
sso_start_url = https://example.awsapps.com/start

[profile sso]
sso_session = corp
sso_account_id = 123

[profile chained]
role_arn = arn:aws:iam::123:role/x
source_profile = static

[profile proc]
credential_process = /usr/bin/true

[profile chained-temp]
role_arn = arn:aws:iam::123:role/x
source_profile = temp

[profile chained-mfa]
role_arn = arn:aws:iam::123:role/x
source_profile = static
mfa_serial = arn:aws:iam::123:mfa/me

[profile chained-twice]
role_arn = arn:aws:iam::123:role/y
source_profile = chained-mfa

[profile self]
role_arn = arn:aws:iam::123:role/x
source_profile = self

[profile ec2]
role_arn = arn:aws:iam::123:role/x
credential_source = Ec2InstanceMetadata

[profile bad-source]
role_arn = arn:aws:iam::123:role/x
credential_source = Nowhere

[profile web]
role_arn = arn:aws:iam::123:role/x
web_identity_token_file = /nonexistent/token

[profile dangling]
role_arn = arn:aws:iam::123:role/x
source_profile = missing

[profile loop-a]
role_arn = arn:aws:iam::123:role/x
source_profile = loop-b

[profile loop-b]
role_arn = arn:aws:iam::123:role/x
source_profile = loop-a

[profile region-only]
region = us-west-2
";
    const CREDS: &str = "
[static]
aws_access_key_id = AKIA
aws_secret_access_key = s

[temp]
aws_access_key_id = ASIA
aws_secret_access_key = s
aws_session_token = t
expiration = 2026-11-21T07:58:15Z

[temp-unknown]
aws_access_key_id = ASIA
aws_session_token = t

[self]
aws_access_key_id = AKIA
aws_secret_access_key = s
";

    fn r(profile: &str) -> Option<Expiry> {
        resolve(profile, &parse_ini(CONFIG), &parse_ini(CREDS), 0)
    }

    #[test]
    fn resolves_profile_kinds() {
        assert!(matches!(r("static"), Some(Expiry::Never)));
        assert!(matches!(r("temp"), Some(Expiry::At(1_795_247_895, false))));
        assert!(matches!(r("temp-unknown"), Some(Expiry::Unknown)));
        assert!(matches!(r("proc"), Some(Expiry::Unknown)));
    }

    #[test]
    fn profiles_without_credentials_fall_through() {
        // SDK 会继续尝试默认链的后续环节，因此这里不能直接报错。
        assert!(r("default").is_none());
        assert!(r("region-only").is_none());
        assert!(r("missing").is_none());
    }

    #[test]
    fn resolves_assume_role() {
        // 源为长期密钥：SDK 自动重新 assume。
        assert!(matches!(r("chained"), Some(Expiry::AutoRefresh)));
        assert!(matches!(r("self"), Some(Expiry::AutoRefresh)));
        // 源凭证有期限：受源凭证限制。
        assert!(matches!(
            r("chained-temp"),
            Some(Expiry::At(1_795_247_895, false))
        ));
        // 需要 MFA：无法自动续期。
        assert!(matches!(r("chained-mfa"), Some(Expiry::Unknown)));
        assert!(matches!(r("chained-twice"), Some(Expiry::Unknown)));
        assert!(matches!(r("ec2"), Some(Expiry::AutoRefresh)));
        assert!(matches!(r("bad-source"), Some(Expiry::Invalid(_))));
        assert!(matches!(r("web"), Some(Expiry::Invalid(ref w)) if w == "token file missing"));
        assert!(matches!(r("dangling"), Some(Expiry::Invalid(_))));
        assert!(matches!(r("loop-a"), Some(Expiry::Invalid(_))));
    }

    #[test]
    fn detects_mfa_in_role_chain() {
        let config = parse_ini(CONFIG);
        assert!(needs_mfa("chained-mfa", &config, 0));
        assert!(needs_mfa("chained-twice", &config, 0));
        assert!(!needs_mfa("chained", &config, 0));
        assert!(!needs_mfa("static", &config, 0));
        assert!(!needs_mfa("loop-a", &config, 0));
    }

    #[test]
    fn ini_sections_and_comments() {
        let ini = parse_ini("# c\n[profile a]\nk = v=w\n; c\n[b]\nx=1\n");
        assert_eq!(ini["profile a"]["k"], "v=w");
        assert_eq!(ini["b"]["x"], "1");
    }
}

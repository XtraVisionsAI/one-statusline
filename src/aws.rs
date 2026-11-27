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
        let Some(exp) = v.get("expiresAt").and_then(Value::as_str).and_then(parse_rfc3339) else {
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

fn resolve(profile: &str, config: &Ini, creds: &Ini, depth: u8) -> Expiry {
    let cfg_section = if profile == "default" {
        config.get("default").or_else(|| config.get("profile default"))
    } else {
        config.get(&format!("profile {profile}"))
    };

    if let Some(sec) = cfg_section {
        // SSO：新式 sso_session 引用，或旧式直接写在 profile 里的 sso_start_url。
        let start_url = sec
            .get("sso_session")
            .and_then(|name| config.get(&format!("sso-session {name}")))
            .and_then(|s| s.get("sso_start_url"))
            .or_else(|| sec.get("sso_start_url"));
        if let Some(url) = start_url {
            return sso_token(url);
        }
        // assume-role 链：有效期取决于源 profile。
        if let Some(src) = sec.get("source_profile").filter(|_| depth < 5) {
            return resolve(src, config, creds, depth + 1);
        }
    }

    creds
        .get(profile)
        .and_then(static_or_session)
        .or_else(|| cfg_section.and_then(static_or_session))
        .unwrap_or(match cfg_section {
            Some(_) => Expiry::Unknown, // credential_process 等，本地无法得知。
            None if creds.contains_key(profile) => Expiry::Unknown,
            None => Expiry::Invalid("no such profile".to_string()),
        })
}

/// `profile_override` 来自配置（`aws.profile` / `--aws-profile`），优先于 `AWS_PROFILE`。
pub fn credential(profile_override: Option<&str>) -> Credential {
    // Bedrock API Key（bearer token）优先于 SigV4 凭证。
    if nonempty_env("AWS_BEARER_TOKEN_BEDROCK").is_some() {
        return Credential { label: "bedrock-key".into(), expiry: Expiry::Unknown };
    }

    let profile = profile_override.map(String::from).or_else(|| nonempty_env("AWS_PROFILE"));

    // 未指定 profile 时，环境变量里的密钥优先（与 AWS SDK 默认链一致）。
    if profile.is_none() && nonempty_env("AWS_ACCESS_KEY_ID").is_some() {
        let expiry = if nonempty_env("AWS_SESSION_TOKEN").is_none() {
            Expiry::Never
        } else {
            nonempty_env("AWS_CREDENTIAL_EXPIRATION")
                .and_then(|v| parse_rfc3339(&v))
                .map(|t| Expiry::At(t, false))
                .unwrap_or(Expiry::Unknown)
        };
        return Credential { label: "aws:env".into(), expiry };
    }

    let profile = profile.unwrap_or_else(|| "default".to_string());
    let read = |p: PathBuf| parse_ini(&fs::read_to_string(p).unwrap_or_default());
    let config = read(env_path("AWS_CONFIG_FILE", &[".aws", "config"]));
    let creds = read(env_path("AWS_SHARED_CREDENTIALS_FILE", &[".aws", "credentials"]));

    Credential {
        expiry: resolve(&profile, &config, &creds, 0),
        label: format!("aws:{profile}"),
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
";

    fn r(profile: &str) -> Expiry {
        resolve(profile, &parse_ini(CONFIG), &parse_ini(CREDS), 0)
    }

    #[test]
    fn resolves_profile_kinds() {
        assert!(matches!(r("static"), Expiry::Never));
        assert!(matches!(r("chained"), Expiry::Never));
        assert!(matches!(r("temp"), Expiry::At(1_795_247_895, false)));
        assert!(matches!(r("temp-unknown"), Expiry::Unknown));
        assert!(matches!(r("proc"), Expiry::Unknown));
        assert!(matches!(r("missing"), Expiry::Invalid(_)));
    }

    #[test]
    fn ini_sections_and_comments() {
        let ini = parse_ini("# c\n[profile a]\nk = v=w\n; c\n[b]\nx=1\n");
        assert_eq!(ini["profile a"]["k"], "v=w");
        assert_eq!(ini["b"]["x"], "1");
    }
}

<div align="center">

# one-statusline

**Everything about your Claude Code session in one line: where you are, which model, how much context is left, what it has cost, and how long your credentials will last.**

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-2021-orange.svg)](https://www.rust-lang.org)
[![Platform](https://img.shields.io/badge/platform-macOS%20%7C%20Linux-lightgrey.svg)](#installation)

**English** | [简体中文](README_CN.md)

</div>

```
◐ one-router │ ※ main ● ↑1 │ ✽ Fable 5.2 │ ◐ 45% · 90.4k/200k │ 💰 $1.23 · 今日 $8.40 │ 🔑 aws:global 44m↻
```

> **Note:** status labels are currently printed in Chinese (for example `今日` = today, `已过期` = expired). Every label is explained in the tables below.

## Features

- **Six segments, one line** — directory, git branch / worktree, model, context usage, cost, and credential expiry. Show any subset in any order.
- **Credential expiry at a glance** — remaining lifetime of AWS Bedrock credentials (SSO, session keys, static keys) and [one-router](https://github.com/XtraVisionsAI/one-router) API keys, with colour warnings as expiry approaches.
- **More than the current session's cost** — today's or this month's total across every session on the machine; with one-router, the server-side usage and budget for the current period.
- **Fast and non-blocking** — a single Rust binary that renders in about 30 ms. Rendering never touches the network; gateway data is refreshed by a background process.
- **Zero configuration** — detects Bedrock, a gateway, or the official API automatically. Pin the behaviour with a config file, environment variables, or command-line flags when you need to.
- **A bad config never blanks the line** — invalid settings are ignored and a `⚠ reason` is appended.

## Segments

| Segment | Content |
| --- | --- |
| `◐` directory | Working directory name. Inside a linked worktree, the main repository name |
| `※` git | Branch; `●` uncommitted changes; `↑n ↓n` ahead of / behind upstream. Inside a worktree: `⎇ <worktree>`. Hidden outside a git repository |
| `✽` model | Current model name |
| `◐` context | `percentage · used/window`. Yellow at ≥80%, red at ≥90% |
| `💰` cost | `current session · total`. See [Cost](#cost) |
| `🔑` credential | Active credential and its remaining lifetime. See [Credential expiry](#credential-expiry) |

## Installation

Requires the [Rust toolchain](https://rustup.rs). `git` is needed at runtime, and `curl` for router mode. macOS and Linux are supported.

```sh
cargo install --git https://github.com/XtraVisionsAI/one-statusline
```

Or build from source:

```sh
git clone https://github.com/XtraVisionsAI/one-statusline.git
cd one-statusline
cargo build --release
mkdir -p ~/.claude/one-statusline
cp target/release/one-statusline ~/.claude/one-statusline/
```

## Quick start

Point the status line at the binary in `~/.claude/settings.json` (`cargo install` puts it at `~/.cargo/bin/one-statusline`):

```json
{
  "statusLine": {
    "type": "command",
    "command": "~/.claude/one-statusline/one-statusline",
    "padding": 0
  }
}
```

Restart Claude Code. No configuration is required — the mode is chosen from your environment.

## Modes

The mode decides where the credential and cost-total data come from.

| Mode | Credential segment | Cost total |
| --- | --- | --- |
| `auto` (default) | Detected: `CLAUDE_CODE_USE_BEDROCK=1` → `bedrock`; `ANTHROPIC_BASE_URL` pointing at a non-Anthropic host → `router`; otherwise `plain` | Same as the detected mode |
| `bedrock` | AWS credential expiry | Local ledger |
| `router` | one-router API key expiry | Server-side usage / budget for the current period |
| `plain` | Hidden | Local ledger |

## Configuration

Precedence: **command-line flags > environment variables > config file > defaults**.

The config file lives at `~/.claude/one-statusline/config.toml` by default. See [config.example.toml](config.example.toml) for every option:

```toml
mode = "router"
segments = ["dir", "git", "model", "context", "cost", "credential"]

[cost]
total = "today"        # today | month | off

[router]
cache_ttl = 180        # seconds to cache gateway data
```

Command-line flags are handy for per-project overrides, for example in a project's `.claude/settings.json`:

```json
"statusLine": { "type": "command", "command": "~/.claude/one-statusline/one-statusline --mode router --segments dir,git,cost,credential" }
```

| Flag | Config file | Environment variable | Description |
| --- | --- | --- | --- |
| `--mode` | `mode` | `ONE_STATUSLINE_MODE` | `auto` \| `bedrock` \| `router` \| `plain` |
| `--segments a,b` | `segments` | `ONE_STATUSLINE_SEGMENTS` | Segments to show, in order: `dir,git,model,context,cost,credential` |
| `--total` | `cost.total` | `ONE_STATUSLINE_TOTAL` | Local ledger total: `today` \| `month` \| `off` |
| `--router-url` | `router.url` | | Gateway URL. Defaults to `ANTHROPIC_BASE_URL` |
| `--router-key-env` | `router.key_env` | | Name of the environment variable holding the API key. Defaults to `ANTHROPIC_AUTH_TOKEN`, then `ANTHROPIC_API_KEY`. The key itself never goes in the config file |
| `--router-cache-ttl` | `router.cache_ttl` | | Seconds to cache gateway data. Default 180 |
| `--aws-profile` | `aws.profile` | | Overrides `AWS_PROFILE` |
| `--state-dir` | `state_dir` | `ONE_STATUSLINE_DIR` | State / cache directory. Default `~/.cache/one-statusline` |
| `--config` | | `ONE_STATUSLINE_CONFIG` | Config file path |

Troubleshooting:

```sh
one-statusline --print-config   # effective config, what auto resolved to, and all warnings
one-statusline --help
```

## Cost

The first number is always the **current session**. The second is a total:

- **bedrock / plain mode** — today's total across all sessions on this machine, labelled `今日` (`--total month` switches to this month, `本月`; `--total off` shows the session only). It comes from a local ledger, so it only covers spend on this machine since installation. Amounts are Claude Code's list-price estimates, not your cloud bill.
- **router mode** — the usage / budget for the current period as reported by the server, accurate across machines.
  - Of the key, user, and team budget layers, the one closest to its limit is shown. Layers other than the key are named, e.g. `team 今日 $93.00/$100`.
  - The period label follows that layer's budget period: `本月` (this month), `本周` (this week), or `今日` (today).
  - At 90% of the budget the segment turns red and shows when the budget resets: `· 5h1m后重置` (resets in 5h1m).

## Credential expiry

### bedrock mode

Reads local AWS configuration only; no AWS API calls are made.

| Display | Meaning |
| --- | --- |
| `aws:<profile> 44m↻` | Time left on the SSO access token. `↻` means it renews automatically |
| `aws:<profile> 待续期↻` | Token has expired and is waiting to be renewed |
| `aws:<profile> 已过期` | Expired and cannot renew — run `aws sso login` |
| `aws:<profile> 2h10m` | Time left on temporary credentials (yellow under 30 min, red under 10 min) |
| `aws:<profile> 长期` | Long-lived static key |
| `aws:<profile> ?` | Credentials exist, but their expiry is not available locally (e.g. `credential_process`) |
| `aws:<profile> 未登录` | No SSO token found for the profile |

> When an SSO session must be re-authenticated depends on the session duration set in IAM Identity Center, which is not available locally. The time shown is therefore that of the access token.

### router mode

Polls one-router's `GET /v1/key` in the background every 180 seconds. That endpoint is not rate limited and records no usage.

| Display | Meaning |
| --- | --- |
| `<host> 3d4h` | Time left before the key expires (yellow under 30 min, red under 10 min). Computed from gateway time, so local clock skew does not matter |
| `<host> 长期` | The key never expires |
| `<host> 已轮换·请更换 key 2d1h` | The key has been rotated — switch to the new one. This key only works for the remaining grace period (red under one day) |
| `<host> 已过期` | Key expired |
| `<host> 已停用` | Key, its owner, or its team is deactivated |
| `<host> 预算用尽(user)` | Budget exhausted; the layer in parentheses is the one that ran out |
| `<host> IP 不允许` | Client address is not on the key's allowlist |
| `<host> key 无效` | Invalid key |
| `<host> 不可达` / `…` | Gateway unreachable / first fetch in progress |
| `router 未配置` | Router mode was requested but no gateway URL or key is available |

Older one-router versions without `/v1/key` fall back to `GET /v1/usage` automatically: the segment shows `有效` (valid) and key-level usage only, with no countdown.

## How it works

Each time Claude Code refreshes the status line it pipes the session state as JSON to stdin, and one-statusline prints a single line:

- **git** — two `git` calls (`rev-parse` and `status --porcelain=v2`) with `--no-optional-locks`, so it never interferes with a git operation in progress.
- **Local ledger** — each session's cumulative cost is split into per-day deltas under `~/.cache/one-statusline/ledger/`. Every session writes its own files, so concurrent sessions need no locking. Data older than 62 days is pruned.
- **Gateway data** — rendering only reads a cache. When the cache is stale, a detached background process fetches fresh data with `curl` for the next render. The API key is passed to `curl` over stdin, so it never appears in process arguments and is never written to the cache.

## Development

```sh
cargo test

echo '{"cwd":"'$PWD'","model":{"display_name":"Fable 5.2"},"cost":{"total_cost_usd":1.23},"context_window":{"context_window_size":200000,"used_percentage":45}}' \
  | cargo run -q -- --state-dir /tmp/one-statusline-dev
```

`--state-dir` isolates test data so the real ledger is left untouched.

## License

[MIT](LICENSE)

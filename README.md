<div align="center">

# one-statusline

**Everything about your Claude Code session in one line: where you are, which model, how much context is left, what it has cost, and how long your credentials will last.**

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-2021-orange.svg)](https://www.rust-lang.org)
[![Platform](https://img.shields.io/badge/platform-macOS%20%7C%20Linux%20%7C%20Windows-lightgrey.svg)](#installation)

**English** | [简体中文](README_CN.md)

</div>

```
◐ one-router │ ※ main ● ↑1 │ ✽ Fable 5.2 │ ◐ 45% · 90.4k/200k │ 💰 $1.23 · today $8.40 │ 🔑 aws:global 44m↻
```

## Features

- **Six segments, one line** — directory, git branch / worktree, model, context usage, cost, and credential expiry. Show any subset in any order.
- **Credential expiry at a glance** — remaining lifetime of AWS Bedrock credentials (SSO, assumed roles, instance and container roles, session keys, static keys) and [one-router](https://github.com/XtraVisionsAI/one-router) API keys, with colour warnings as expiry approaches.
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

### macOS and Linux

```sh
curl -fsSL https://raw.githubusercontent.com/XtraVisionsAI/one-statusline/main/install.sh | sh
```

The installer downloads the prebuilt binary for your platform from [GitHub Releases](https://github.com/XtraVisionsAI/one-statusline/releases), verifies its SHA-256 checksum, copies it to `~/.claude/one-statusline/one-statusline`, and points `statusLine` in `~/.claude/settings.json` at it. The previous `settings.json` is backed up as `settings.json.bak-<timestamp>`; nothing else in the file changes. Start a new Claude Code session to see it. No configuration is required — the mode is chosen from your environment.

If `settings.json` already has a different status line, the installer stops and shows it. To replace it:

```sh
curl -fsSL https://raw.githubusercontent.com/XtraVisionsAI/one-statusline/main/install.sh | sh -s -- --force
```

Run the same command again to upgrade.

| Environment variable | Description |
| --- | --- |
| `ONE_STATUSLINE_VERSION` | Version to install, e.g. `0.2.0`. Default: the latest release |
| `ONE_STATUSLINE_DOWNLOAD_URL` | Base URL to download from instead of GitHub, e.g. an internal mirror. It must serve `<base>/latest/download/<file>` and `<base>/download/v<version>/<file>`, the same layout as `https://github.com/XtraVisionsAI/one-statusline/releases` |

Prefer to read the script first? Download it, inspect it, then run `sh install.sh`.

Runtime requirements: `git`, and `curl` for router mode.

### Windows, or from source

Requires the [Rust toolchain](https://rustup.rs). Windows 10 and later ship the `curl.exe` that router mode needs.

```sh
cargo install --git https://github.com/XtraVisionsAI/one-statusline
one-statusline install
```

`one-statusline install` does the same setup as the installer: it copies itself to `~/.claude/one-statusline/` and updates `settings.json`.

### Manual setup

To manage `settings.json` yourself, point `statusLine` at the binary:

```json
{
  "statusLine": {
    "type": "command",
    "command": "~/.claude/one-statusline/one-statusline",
    "padding": 0
  }
}
```

### Uninstall

```sh
~/.claude/one-statusline/one-statusline uninstall
```

This removes the `statusLine` entry (only if it points to one-statusline, backing up `settings.json` first) and the installed binary. The cost ledger in `~/.cache/one-statusline` is kept; delete it if you no longer need it.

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

- **bedrock / plain mode** — today's total across all sessions on this machine, labelled `today` (`--total month` switches to this month, `month`; `--total off` shows the session only). It comes from a local ledger, so it only covers spend on this machine since installation. Amounts are Claude Code's list-price estimates, not your cloud bill.
- **router mode** — the usage / budget for the current period as reported by the server, accurate across machines.
  - Of the key, user, and team budget layers, the one closest to its limit is shown. Layers other than the key are named, e.g. `team today $93.00/$100`.
  - The period label follows that layer's budget period: `month`, `week`, or `today`.
  - At 90% of the budget the segment turns red and shows when the budget resets: `· resets in 5h1m`.

## Credential expiry

### bedrock mode

Reads local AWS configuration only; no AWS API calls are made.

| Display | Meaning |
| --- | --- |
| `aws:<profile> 44m↻` | Time left on the SSO access token. `↻` means it renews automatically |
| `aws:<profile> renewing↻` | Token has expired and is waiting to be renewed |
| `aws:<profile> expired` | Expired and cannot renew — run `aws sso login` |
| `aws:<profile> 2h10m` | Time left on temporary credentials (yellow under 30 min, red under 10 min) |
| `aws:<profile> no expiry` | Long-lived static key |
| `aws:<profile> ?` | Credentials exist, but their expiry is not available locally (e.g. `credential_process`) |
| `aws:<profile> not logged in` | No SSO token found for the profile |
| `aws:<profile> auto↻` | Assumed role (`role_arn` with `source_profile` on a long-lived key, `credential_source`, or `web_identity_token_file`); the SDK re-assumes it automatically. With a temporary or SSO source, the source's time left is shown instead |
| `aws:<profile>(mfa) ?` | Assumed role that requires MFA; it cannot renew unattended and its session lifetime is not available locally |
| `aws:web-identity auto↻` | `AWS_ROLE_ARN` + `AWS_WEB_IDENTITY_TOKEN_FILE` (EKS IRSA, CI OIDC). `token file missing` if the file does not exist |
| `aws:container auto↻` | ECS / EKS Pod Identity container credentials (`AWS_CONTAINER_CREDENTIALS_*_URI`) |
| `aws:ec2-role auto↻` | EC2 instance role, detected from local DMI data (Linux) without calling IMDS |
| `aws:<profile> no credentials` / `no such profile` | The profile has no credential source, or does not exist, and none of the above apply |

> When an SSO session must be re-authenticated depends on the session duration set in IAM Identity Center, which is not available locally. The time shown is therefore that of the access token.

> As in the AWS SDK, when the profile provides no credentials (e.g. `default` only sets `region`), web identity, container credentials and the EC2 instance role are tried in that order.

### router mode

Polls one-router's `GET /v1/key` in the background every 180 seconds. That endpoint is not rate limited and records no usage.

| Display | Meaning |
| --- | --- |
| `<host> 3d4h` | Time left before the key expires (yellow under 30 min, red under 10 min). Computed from gateway time, so local clock skew does not matter |
| `<host> no expiry` | The key never expires |
| `<host> rotated, switch key 2d1h` | The key has been rotated — switch to the new one. This key only works for the remaining grace period (red under one day) |
| `<host> expired` | Key expired |
| `<host> disabled` | Key, its owner, or its team is deactivated |
| `<host> over budget (user)` | Budget exhausted; the layer in parentheses is the one that ran out |
| `<host> IP not allowed` | Client address is not on the key's allowlist |
| `<host> invalid key` | Invalid key |
| `<host> unreachable` / `…` | Gateway unreachable / first fetch in progress |
| `router not configured` | Router mode was requested but no gateway URL or key is available |

Older one-router versions without `/v1/key` fall back to `GET /v1/usage` automatically: the segment shows `valid` and key-level usage only, with no countdown.

## How it works

Each time Claude Code refreshes the status line it pipes the session state as JSON to stdin, and one-statusline prints a single line:

- **git** — two `git` calls (`rev-parse` and `status --porcelain=v2`) with `--no-optional-locks`, so it never interferes with a git operation in progress.
- **Local ledger** — for each session and day, the starting and highest cumulative cost are recorded under `~/.cache/one-statusline/ledger/` (that day's cost is the difference). Recording is idempotent, so repeated, concurrent, late-arriving or killed renders never double-count, and no locking is needed. Data older than 62 days is pruned.
- **Gateway data** — rendering only reads a cache. When the cache is stale, a detached background process fetches fresh data with `curl` for the next render. The API key is passed to `curl` over stdin, so it never appears in process arguments and is never written to the cache.

## Development

```sh
cargo test

echo '{"cwd":"'$PWD'","model":{"display_name":"Fable 5.2"},"cost":{"total_cost_usd":1.23},"context_window":{"context_window_size":200000,"used_percentage":45}}' \
  | cargo run -q -- --state-dir /tmp/one-statusline-dev
```

`--state-dir` isolates test data so the real ledger is left untouched.

### Releasing

Commit messages follow [Conventional Commits](https://www.conventionalcommits.org) (`feat:`, `fix:`, `docs:`, ...). Versions, `CHANGELOG.md` and tags are managed with [Commitizen](https://commitizen-tools.github.io/commitizen/) (see `.cz.toml`):

```sh
cz bump --dry-run        # preview the next version and changelog
cz bump                  # update Cargo.toml, Cargo.lock and CHANGELOG.md, commit, tag vX.Y.Z
git push --follow-tags   # push the bump commit and the tag
```

`cz bump` derives the increment from the commit types since the last tag: `feat` bumps the minor version and `fix` the patch version; while the version is `0.x`, breaking changes bump the minor version too.

Pushing the tag starts the [Release workflow](.github/workflows/release.yml). It checks that the tag matches `Cargo.toml`, builds macOS (arm64, x86_64) and Linux (x86_64, arm64; statically linked against musl), and publishes a GitHub Release with the tag's `CHANGELOG.md` section as release notes and one `.tar.gz` per platform plus `SHA256SUMS`. For a pre-release, run `cz bump --prerelease rc`: tags with a hyphen are published as pre-releases, which the installer's default "latest" ignores.

## License

[MIT](LICENSE)

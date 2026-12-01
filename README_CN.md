<div align="center">

# one-statusline

**一行看清 Claude Code 的工作状态：在哪、用什么模型、上下文还剩多少、花了多少钱、凭证还能用多久。**

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-2021-orange.svg)](https://www.rust-lang.org)
[![Platform](https://img.shields.io/badge/platform-macOS%20%7C%20Linux%20%7C%20Windows-lightgrey.svg)](#安装)

[English](README.md) | **简体中文**

</div>

```
◐ one-router │ ※ main ● ↑1 │ ✽ Fable 5.2 │ ◐ 45% · 90.4k/200k │ 💰 $1.23 · today $8.40 │ 🔑 aws:global 44m↻
```

## 特性

- **六段信息，一行显示** — 目录、git 分支 / worktree、模型、上下文用量、计费、凭证有效期，可任意裁剪和排序。
- **凭证到期提醒** — AWS Bedrock（SSO、assume role、实例 / 容器角色、临时密钥、长期密钥）和 [one-router](https://github.com/XtraVisionsAI/one-router) API Key 的剩余有效期，快到期时变色。
- **不只是当前会话的花费** — 本机所有会话的今日 / 本月合计；接入 one-router 时显示服务端的当期用量与预算。
- **快，且不阻塞** — 单个 Rust 二进制，单次渲染约 30ms；渲染路径不做任何网络请求，网关数据由后台进程刷新。
- **零配置可用** — 自动识别 Bedrock / 网关 / 官方 API；也可以用配置文件、环境变量或命令行参数固定行为。
- **配置写错也不会消失** — 无效项被忽略，行尾提示 `⚠ 原因`。

## 各段含义

| 段 | 内容 |
| --- | --- |
| `◐` 目录 | 工作目录名；在 linked worktree 中显示主仓库名 |
| `※` git | 分支；`●` 有未提交改动；`↑n ↓n` 领先 / 落后上游。worktree 中显示 `⎇ <worktree>`。非 git 目录不显示 |
| `✽` 模型 | 当前模型名 |
| `◐` 上下文 | `比例 · 已用/窗口`；≥80% 变黄，≥90% 变红 |
| `💰` 计费 | `当前会话 · 汇总`，见[计费](#计费) |
| `🔑` 凭证 | 当前凭证及剩余有效期，见[凭证有效期](#凭证有效期) |

## 安装

### macOS 和 Linux

```sh
curl -fsSL https://raw.githubusercontent.com/XtraVisionsAI/one-statusline/main/install.sh | sh
```

安装脚本从 [GitHub Releases](https://github.com/XtraVisionsAI/one-statusline/releases) 下载对应平台的预编译程序，校验 SHA-256 后复制到 `~/.claude/one-statusline/one-statusline`，并把 `~/.claude/settings.json` 中的 `statusLine` 指向它。原来的 `settings.json` 会备份为 `settings.json.bak-<时间戳>`，文件里的其它配置不会改动。新开一个 Claude Code 会话即可看到效果。不需要任何配置，它会按环境自动选择模式。

如果 `settings.json` 里已经配了别的状态栏，安装脚本会停下并显示它。要替换的话：

```sh
curl -fsSL https://raw.githubusercontent.com/XtraVisionsAI/one-statusline/main/install.sh | sh -s -- --force
```

升级时再执行一次同样的命令即可。

| 环境变量 | 说明 |
| --- | --- |
| `ONE_STATUSLINE_VERSION` | 要安装的版本，如 `0.2.0`。默认为最新版本 |
| `ONE_STATUSLINE_DOWNLOAD_URL` | 用于替代 GitHub 的下载地址，比如内部镜像。需要提供 `<base>/latest/download/<文件>` 和 `<base>/download/v<版本>/<文件>`，目录结构与 `https://github.com/XtraVisionsAI/one-statusline/releases` 相同 |

想先看过脚本再运行？可以先下载、检查，再执行 `sh install.sh`。

运行时依赖：`git`；router 模式另需 `curl`。

### Windows，或从源码安装

需要 [Rust 工具链](https://rustup.rs)。Windows 10 及以上自带 router 模式需要的 `curl.exe`。

```sh
cargo install --git https://github.com/XtraVisionsAI/one-statusline
one-statusline install
```

`one-statusline install` 做的事和安装脚本相同：把自己复制到 `~/.claude/one-statusline/`，并修改 `settings.json`。

### 手动配置

想自己管理 `settings.json` 的话，把 `statusLine` 指向程序即可：

```json
{
  "statusLine": {
    "type": "command",
    "command": "~/.claude/one-statusline/one-statusline",
    "padding": 0
  }
}
```

### 卸载

```sh
~/.claude/one-statusline/one-statusline uninstall
```

它会删除 `statusLine` 配置（仅当它指向 one-statusline 时，删除前先备份 `settings.json`）和安装的程序。`~/.cache/one-statusline` 里的计费账本会保留，不需要的话可以手动删除。

## 模式

模式决定「凭证」和「计费汇总」的数据来源。

| 模式 | 凭证段 | 计费汇总 |
| --- | --- | --- |
| `auto`（默认） | 自动判断：`CLAUDE_CODE_USE_BEDROCK=1` → `bedrock`；`ANTHROPIC_BASE_URL` 指向非官方地址 → `router`；否则 `plain` | 同判定结果 |
| `bedrock` | AWS 凭证有效期 | 本地账本 |
| `router` | one-router API Key 有效期 | 服务端当期用量 / 预算 |
| `plain` | 不显示 | 本地账本 |

## 配置

优先级：**命令行参数 > 环境变量 > 配置文件 > 默认值**。

配置文件默认位于 `~/.claude/one-statusline/config.toml`，完整示例见 [config.example.toml](config.example.toml)：

```toml
mode = "router"
segments = ["dir", "git", "model", "context", "cost", "credential"]

[cost]
total = "today"        # today | month | off

[router]
cache_ttl = 180        # 网关数据缓存秒数
```

命令行参数适合按项目切换，例如在某个项目的 `.claude/settings.json` 里：

```json
"statusLine": { "type": "command", "command": "~/.claude/one-statusline/one-statusline --mode router --segments dir,git,cost,credential" }
```

| 命令行 | 配置文件 | 环境变量 | 说明 |
| --- | --- | --- | --- |
| `--mode` | `mode` | `ONE_STATUSLINE_MODE` | `auto` \| `bedrock` \| `router` \| `plain` |
| `--segments a,b` | `segments` | `ONE_STATUSLINE_SEGMENTS` | 显示哪些段及顺序：`dir,git,model,context,cost,credential` |
| `--total` | `cost.total` | `ONE_STATUSLINE_TOTAL` | 本地账本汇总口径：`today` \| `month` \| `off` |
| `--router-url` | `router.url` | | 网关地址，默认 `ANTHROPIC_BASE_URL` |
| `--router-key-env` | `router.key_env` | | 存放 key 的环境变量名，默认 `ANTHROPIC_AUTH_TOKEN` / `ANTHROPIC_API_KEY`。key 本身不进配置文件 |
| `--router-cache-ttl` | `router.cache_ttl` | | 网关数据缓存秒数，默认 180 |
| `--aws-profile` | `aws.profile` | | 覆盖 `AWS_PROFILE` |
| `--state-dir` | `state_dir` | `ONE_STATUSLINE_DIR` | 状态 / 缓存目录，默认 `~/.cache/one-statusline` |
| `--config` | | `ONE_STATUSLINE_CONFIG` | 配置文件路径 |

排查问题：

```sh
one-statusline --print-config   # 最终生效的配置、auto 判定结果和全部警告
one-statusline --help
```

## 计费

第一个数字始终是**当前会话**的费用，第二个数字是汇总：

- **bedrock / plain 模式** — 本机所有会话的今日合计，显示为 `today`（`--total month` 改为本月，显示为 `month`；`--total off` 只显示当前会话）。数据来自本地账本，只统计安装之后、本机产生的费用；金额是 Claude Code 按标价的估算值，不是云厂商账单。
- **router 模式** — 服务端返回的当期用量 / 预算，跨机器准确。
  - key / user / team 三层预算中，显示最接近用尽的那一层；非 key 层会标出层名，如 `team today $93.00/$100`。
  - 周期名（`month` / `week` / `today`）取该层的预算周期。
  - 用量达预算 90% 变红，并显示额度何时恢复：`· resets in 5h1m`。

## 凭证有效期

### bedrock 模式

只读本地 AWS 配置，不调用 AWS API。

| 显示 | 含义 |
| --- | --- |
| `aws:<profile> 44m↻` | SSO access token 的剩余时间；`↻` 表示到期会自动续期 |
| `aws:<profile> renewing↻` | token 已到期，等待自动续期 |
| `aws:<profile> expired` | 已到期且无法续期，需要 `aws sso login` |
| `aws:<profile> 2h10m` | 临时密钥的剩余时间（<30 分钟黄，<10 分钟红） |
| `aws:<profile> no expiry` | 长期密钥 |
| `aws:<profile> ?` | 有凭证，但本地无法得知到期时间（如 `credential_process`） |
| `aws:<profile> not logged in` | 没有找到该 profile 的 SSO token |
| `aws:<profile> auto↻` | assume role（`role_arn` 配长期密钥的 `source_profile`、`credential_source` 或 `web_identity_token_file`），SDK 会自动重新 assume。源为临时凭证或 SSO 时显示源凭证的剩余时间 |
| `aws:<profile>(mfa) ?` | 需要 MFA 的 assume role，无法在后台自动续期，本地也无法得知 session 时长 |
| `aws:web-identity auto↻` | `AWS_ROLE_ARN` + `AWS_WEB_IDENTITY_TOKEN_FILE`（EKS IRSA、CI OIDC）；文件不存在时显示 `token file missing` |
| `aws:container auto↻` | ECS / EKS Pod Identity 容器凭证（`AWS_CONTAINER_CREDENTIALS_*_URI`） |
| `aws:ec2-role auto↻` | EC2 instance role，通过本地 DMI 信息识别（Linux），不访问 IMDS |
| `aws:<profile> no credentials` / `no such profile` | profile 没有凭证来源或不存在，且以上情况都不适用 |

> SSO 何时必须重新登录取决于 IAM Identity Center 的会话时长，本地无从得知，所以显示的是 access token 的剩余时间。

> 与 AWS SDK 一致：profile 中找不到凭证（如 `default` 只配了 `region`）时，依次尝试 web identity、容器凭证和 EC2 instance role。

### router 模式

后台每 180 秒请求一次 one-router 的 `GET /v1/key`。该接口不计限流、不产生用量记录。

| 显示 | 含义 |
| --- | --- |
| `<host> 3d4h` | key 的剩余有效期（<30 分钟黄，<10 分钟红），按网关时间计算，不受本机时钟偏差影响 |
| `<host> no expiry` | key 不会过期 |
| `<host> rotated, switch key 2d1h` | 已签发新 key，这把只在宽限期内可用（不足一天变红） |
| `<host> expired` / `disabled` / `IP not allowed` / `invalid key` | key 不可用及原因 |
| `<host> over budget (user)` | 括号里是用尽的那一层 |
| `<host> unreachable` / `…` | 网关连不上 / 首次拉取中 |
| `router not configured` | 指定了 router 模式，但没有网关地址或 key |

不提供 `/v1/key` 的旧版 one-router 会自动退回 `GET /v1/usage`：只显示 `valid` 和 key 层用量，没有倒计时。

## 工作原理

Claude Code 每次刷新状态栏时，把会话状态以 JSON 传给 stdin，one-statusline 输出一行文本：

- **git** — 两次 `git` 调用（`rev-parse` + `status --porcelain=v2`），带 `--no-optional-locks`，不干扰正在进行的 git 操作。
- **本地账本** — 按自然日记录各会话累计费用的起点和最大值（当天费用 = 两者之差），写入 `~/.cache/one-statusline/ledger/`；记账是幂等的，重复渲染、并发渲染、旧进程晚到或中途被杀都不会重复计费，无需加锁。超过 62 天的数据自动清理。
- **网关数据** — 渲染时只读缓存；缓存过期则派生一个脱离的后台进程用 `curl` 拉取，下次渲染生效。API Key 经 stdin 传给 `curl`，不出现在进程参数里，也不写入缓存。

## 开发

```sh
cargo test

echo '{"cwd":"'$PWD'","model":{"display_name":"Fable 5.2"},"cost":{"total_cost_usd":1.23},"context_window":{"context_window_size":200000,"used_percentage":45}}' \
  | cargo run -q -- --state-dir /tmp/one-statusline-dev
```

`--state-dir` 用于隔离测试数据，避免写入真实账本。

### 发版

提交信息遵循 [Conventional Commits](https://www.conventionalcommits.org)（`feat:`、`fix:`、`docs:` 等）。版本号、`CHANGELOG.md` 和 tag 由 [Commitizen](https://commitizen-tools.github.io/commitizen/) 管理（配置见 `.cz.toml`）：

```sh
cz bump --dry-run        # 预览下一个版本号和 changelog
cz bump                  # 更新 Cargo.toml、Cargo.lock 和 CHANGELOG.md，提交并打 tag vX.Y.Z
git push --follow-tags   # 推送 bump 提交和 tag
```

`cz bump` 根据上一个 tag 之后的提交类型决定版本增量：`feat` 升次版本号，`fix` 升修订号；版本还在 `0.x` 时，不兼容改动也只升次版本号。

推送 tag 后会触发 [Release workflow](.github/workflows/release.yml)：检查 tag 与 `Cargo.toml` 的版本一致，编译 macOS（arm64、x86_64）和 Linux（x86_64、arm64，musl 静态链接），然后发布 GitHub Release，以该 tag 在 `CHANGELOG.md` 中的那一节作为发布说明，并附上每个平台的 `.tar.gz` 和 `SHA256SUMS`。要发预发布版本，运行 `cz bump --prerelease rc`：带连字符的 tag 会作为预发布版本发布，安装脚本默认的 latest 不会选中它。

## License

[MIT](LICENSE)

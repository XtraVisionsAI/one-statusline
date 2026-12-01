//! `install` / `uninstall`：把程序放到固定位置，并让 Claude Code 的
//! `statusLine` 指向它。
//!
//! - 已有别的状态栏时默认不覆盖，需要 `--force`；
//! - 已经指向 one-statusline 时只更新程序路径，保留用户加的参数；
//! - 修改前把 settings.json 备份为带时间戳的文件，其它配置与键的顺序保持不变；
//! - settings.json 是软链时写到真实文件，不把软链替换成普通文件。

use serde_json::{json, Map, Value};
use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::util::{home, now_secs};

const EXE_NAME: &str = if cfg!(windows) {
    "one-statusline.exe"
} else {
    "one-statusline"
};
const INSTALLER_URL: &str =
    "https://raw.githubusercontent.com/XtraVisionsAI/one-statusline/main/install.sh";

/// Claude Code 的配置目录：`CLAUDE_CONFIG_DIR`，默认 `~/.claude`。
fn claude_dir() -> PathBuf {
    match env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => home().join(".claude"),
    }
}

fn binary_path(dir: &Path) -> PathBuf {
    dir.join("one-statusline").join(EXE_NAME)
}

/// 把命令拆成（程序, 其余参数）；程序路径含空格时带引号。
fn split_command(cmd: &str) -> (&str, &str) {
    let cmd = cmd.trim();
    if let Some(rest) = cmd.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            return (&rest[..end], rest[end + 1..].trim_start());
        }
    }
    match cmd.split_once(char::is_whitespace) {
        Some((prog, rest)) => (prog, rest.trim_start()),
        None => (cmd, ""),
    }
}

/// statusLine 是否指向某个 one-statusline 程序（不管装在哪）。
fn is_ours(status_line: &Value) -> bool {
    status_line
        .get("command")
        .and_then(Value::as_str)
        .is_some_and(|cmd| {
            let (prog, _) = split_command(cmd);
            let name = prog.rsplit(['/', '\\']).next().unwrap_or(prog);
            name == "one-statusline" || name == "one-statusline.exe"
        })
}

/// 写进 settings.json 的程序路径：Windows 上统一用正斜杠，含空格时加引号。
fn command_for(path: &Path) -> String {
    let mut s = path.to_string_lossy().into_owned();
    if cfg!(windows) {
        s = s.replace('\\', "/");
    }
    if s.contains(char::is_whitespace) {
        format!("\"{s}\"")
    } else {
        s
    }
}

#[derive(Debug, PartialEq)]
enum Change {
    /// 原来没有 statusLine。
    Added,
    /// 原来就指向 one-statusline，更新了程序路径。
    Updated,
    /// 原来就是现在的值。
    Unchanged,
    /// 用 --force 替换了别的状态栏，附原来的命令。
    Replaced(String),
}

/// 把 statusLine 指向 `command`。已有别的状态栏且没有 `force` 时返回
/// `Err(原来的命令)`，settings 保持不变。
fn apply(settings: &mut Map<String, Value>, command: &str, force: bool) -> Result<Change, String> {
    let old = settings.get("statusLine");
    let (new_cmd, mut change) = match old {
        None => (command.to_string(), Change::Added),
        Some(sl) if is_ours(sl) => {
            // 保留用户加的参数，例如 `--mode router`。
            let (_, args) = split_command(sl["command"].as_str().unwrap_or(""));
            let cmd = if args.is_empty() {
                command.to_string()
            } else {
                format!("{command} {args}")
            };
            (cmd, Change::Updated)
        }
        Some(sl) => {
            let prev = match sl.get("command").and_then(Value::as_str) {
                Some(cmd) => cmd.to_string(),
                None => sl.to_string(),
            };
            if !force {
                return Err(prev);
            }
            (command.to_string(), Change::Replaced(prev))
        }
    };

    let mut sl = Map::new();
    sl.insert("type".into(), json!("command"));
    sl.insert("command".into(), json!(new_cmd));
    sl.insert("padding".into(), json!(0));
    if let (Change::Updated, Some(Value::Object(old))) = (&change, old) {
        // 保留用户在原 statusLine 里的其它设置（如 padding）。
        for (k, v) in old {
            if k != "type" && k != "command" {
                sl.insert(k.clone(), v.clone());
            }
        }
        if old == &sl {
            change = Change::Unchanged;
        }
    }
    if change != Change::Unchanged {
        settings.insert("statusLine".into(), Value::Object(sl));
    }
    Ok(change)
}

fn settings_path(dir: &Path) -> PathBuf {
    let path = dir.join("settings.json");
    // 软链（dotfiles 管理）时写到真实文件。
    fs::canonicalize(&path).unwrap_or(path)
}

fn read_settings(path: &Path) -> Result<Map<String, Value>, String> {
    match fs::read_to_string(path) {
        Ok(text) if text.trim().is_empty() => Ok(Map::new()),
        Ok(text) => match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(map)) => Ok(map),
            Ok(_) => Err(format!("{} is not a JSON object", path.display())),
            Err(e) => Err(format!("cannot parse {}: {e}", path.display())),
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Map::new()),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

/// `<file>.bak-<epoch>`；同一秒内多次备份时追加序号，不覆盖已有备份。
fn backup_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let base = format!("{name}.bak-{}", now_secs());
    let mut candidate = path.with_file_name(&base);
    let mut n = 1;
    while candidate.exists() {
        candidate = path.with_file_name(format!("{base}-{n}"));
        n += 1;
    }
    candidate
}

/// 先写临时文件再 rename；沿用原文件的权限。
fn write_atomic(path: &Path, data: &[u8]) -> Result<(), String> {
    let fail = |e: io::Error| format!("cannot write {}: {e}", path.display());
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(fail)?;
    }
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    let result = fs::write(&tmp, data).and_then(|_| {
        if let Ok(meta) = fs::metadata(path) {
            fs::set_permissions(&tmp, meta.permissions())?;
        }
        fs::rename(&tmp, path)
    });
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(fail)
}

/// 备份并写入 settings.json，返回备份路径（原文件不存在时为 None）。
fn write_settings(path: &Path, settings: &Map<String, Value>) -> Result<Option<PathBuf>, String> {
    let backup = if path.exists() {
        let backup = backup_path(path);
        fs::copy(path, &backup).map_err(|e| format!("cannot back up {}: {e}", path.display()))?;
        Some(backup)
    } else {
        None
    };
    let mut text = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    text.push('\n');
    write_atomic(path, text.as_bytes())?;
    Ok(backup)
}

/// 把 `exe` 复制到 `target`；已经是同一个文件时跳过，返回是否复制。
fn copy_binary(exe: &Path, target: &Path) -> Result<bool, String> {
    if let (Ok(a), Ok(b)) = (fs::canonicalize(exe), fs::canonicalize(target)) {
        if a == b {
            return Ok(false);
        }
    }
    let fail = |e: io::Error| format!("cannot install {}: {e}", target.display());
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(fail)?;
    }
    // 先复制到临时文件再 rename：升级时不会打断正在运行的状态栏。
    let tmp = target.with_extension("tmp");
    let result = fs::copy(exe, &tmp).and_then(|_| fs::rename(&tmp, target));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(fail)?;
    Ok(true)
}

struct Report {
    binary: PathBuf,
    copied: bool,
    settings: PathBuf,
    change: Change,
    backup: Option<PathBuf>,
}

fn install_into(dir: &Path, exe: &Path, force: bool) -> Result<Report, String> {
    let binary = binary_path(dir);
    let settings_file = settings_path(dir);
    let mut settings = read_settings(&settings_file)?;

    // 先检查 settings，确认可以修改后再复制程序：被拒绝时不留下任何东西。
    let change = apply(&mut settings, &command_for(&binary), force).map_err(|prev| {
        format!(
            "{} already has a status line:\n    {prev}\n\
             Run again with --force to replace it (settings.json is backed up first).\n\
             With the installer: curl -fsSL {INSTALLER_URL} | sh -s -- --force",
            settings_file.display()
        )
    })?;
    let copied = copy_binary(exe, &binary)?;
    let backup = match change {
        Change::Unchanged => None,
        _ => write_settings(&settings_file, &settings)?,
    };
    Ok(Report {
        binary,
        copied,
        settings: settings_file,
        change,
        backup,
    })
}

/// `install` 子命令，返回进程退出码。
pub fn install(force: bool) -> i32 {
    let exe = match env::current_exe() {
        Ok(exe) => exe,
        Err(e) => {
            eprintln!("one-statusline: cannot locate the running binary: {e}");
            return 1;
        }
    };
    match install_into(&claude_dir(), &exe, force) {
        Ok(r) => {
            if r.copied {
                println!("Installed {}", r.binary.display());
            } else {
                println!("Binary already at {}", r.binary.display());
            }
            match &r.change {
                Change::Added => println!("Set statusLine in {}", r.settings.display()),
                Change::Updated => println!("Updated statusLine in {}", r.settings.display()),
                Change::Unchanged => println!(
                    "statusLine in {} already points to it",
                    r.settings.display()
                ),
                Change::Replaced(prev) => {
                    println!(
                        "Replaced statusLine in {} (was: {prev})",
                        r.settings.display()
                    )
                }
            }
            if let Some(backup) = &r.backup {
                println!("Backup: {}", backup.display());
            }
            println!("Start a new Claude Code session if the status line does not update.");
            0
        }
        Err(msg) => {
            eprintln!("one-statusline: {msg}");
            1
        }
    }
}

fn uninstall_from(dir: &Path, state_dir: &Path) -> Result<Vec<String>, String> {
    let mut lines = Vec::new();

    let settings_file = settings_path(dir);
    let settings = read_settings(&settings_file)?;
    match settings.get("statusLine") {
        Some(sl) if is_ours(sl) => {
            // 重建 map 而不是 remove：保证其它键的顺序不变。
            let kept: Map<String, Value> = settings
                .into_iter()
                .filter(|(k, _)| k != "statusLine")
                .collect();
            let backup = write_settings(&settings_file, &kept)?;
            lines.push(format!(
                "Removed statusLine from {}",
                settings_file.display()
            ));
            if let Some(backup) = backup {
                lines.push(format!("Backup: {}", backup.display()));
            }
        }
        Some(_) => lines.push(format!(
            "statusLine in {} does not point to one-statusline; left unchanged",
            settings_file.display()
        )),
        None => lines.push(format!("No statusLine in {}", settings_file.display())),
    }

    let binary = binary_path(dir);
    match fs::remove_file(&binary) {
        Ok(()) => {
            lines.push(format!("Removed {}", binary.display()));
            if let Some(parent) = binary.parent() {
                let _ = fs::remove_dir(parent); // 只在目录已空时成功。
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => lines.push(format!(
            "Could not remove {}: {e}; delete it manually",
            binary.display()
        )),
    }

    if state_dir.exists() {
        lines.push(format!(
            "Kept local data in {} (cost ledger, caches)",
            state_dir.display()
        ));
    }
    Ok(lines)
}

/// `uninstall` 子命令，返回进程退出码。
pub fn uninstall(state_dir: &Path) -> i32 {
    match uninstall_from(&claude_dir(), state_dir) {
        Ok(lines) => {
            for line in lines {
                println!("{line}");
            }
            0
        }
        Err(msg) => {
            eprintln!("one-statusline: {msg}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_dir(name: &str) -> PathBuf {
        static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = env::temp_dir().join(format!(
            "one-statusline-install-{name}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    fn fake_exe(dir: &Path) -> PathBuf {
        let exe = dir.join("downloaded").join(EXE_NAME);
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, b"binary v2").unwrap();
        exe
    }

    fn obj(v: Value) -> Map<String, Value> {
        match v {
            Value::Object(m) => m,
            _ => panic!("not an object"),
        }
    }

    fn backups(dir: &Path) -> usize {
        fs::read_dir(dir)
            .unwrap()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("settings.json.bak-")
            })
            .count()
    }

    #[test]
    fn splits_commands() {
        assert_eq!(
            split_command("/a/one-statusline"),
            ("/a/one-statusline", "")
        );
        assert_eq!(
            split_command(" ~/x/one-statusline  --mode router "),
            ("~/x/one-statusline", "--mode router")
        );
        assert_eq!(
            split_command("\"/Users/a b/one-statusline\" --mode router"),
            ("/Users/a b/one-statusline", "--mode router")
        );
    }

    #[test]
    fn recognises_our_status_line() {
        let ours = |cmd: &str| is_ours(&json!({ "type": "command", "command": cmd }));
        assert!(ours("~/.claude/one-statusline/one-statusline"));
        assert!(ours(
            "\"/Users/a b/.cargo/bin/one-statusline\" --mode router"
        ));
        assert!(ours("C:/Users/a/.claude/one-statusline/one-statusline.exe"));
        assert!(!ours("~/.claude/ccline/ccline"));
        assert!(!ours("bash -c one-statusline"));
        assert!(!is_ours(&json!({ "type": "static" })));
    }

    #[test]
    fn apply_cases() {
        let cmd = "/home/u/.claude/one-statusline/one-statusline";

        let mut s = Map::new();
        assert_eq!(apply(&mut s, cmd, false), Ok(Change::Added));
        assert_eq!(
            s["statusLine"],
            json!({ "type": "command", "command": cmd, "padding": 0 })
        );

        // 已指向 one-statusline：换成新路径，保留参数和其它字段。
        let mut s = obj(json!({ "statusLine": {
            "type": "command", "command": "~/.cargo/bin/one-statusline --mode router", "padding": 2 } }));
        assert_eq!(apply(&mut s, cmd, false), Ok(Change::Updated));
        assert_eq!(
            s["statusLine"]["command"],
            json!(format!("{cmd} --mode router"))
        );
        assert_eq!(s["statusLine"]["padding"], json!(2));
        assert_eq!(apply(&mut s, cmd, false), Ok(Change::Unchanged));

        // 别的状态栏：默认拒绝且不改动，--force 才替换。
        let ccline =
            json!({ "statusLine": { "type": "command", "command": "~/.claude/ccline/ccline" } });
        let mut s = obj(ccline.clone());
        assert_eq!(
            apply(&mut s, cmd, false),
            Err("~/.claude/ccline/ccline".to_string())
        );
        assert_eq!(Value::Object(s.clone()), ccline);
        assert_eq!(
            apply(&mut s, cmd, true),
            Ok(Change::Replaced("~/.claude/ccline/ccline".into()))
        );
        assert_eq!(s["statusLine"]["command"], json!(cmd));
    }

    #[test]
    fn quotes_paths_with_spaces() {
        assert_eq!(command_for(Path::new("/a/b")), "/a/b");
        assert_eq!(command_for(Path::new("/a b/c")), "\"/a b/c\"");
    }

    #[test]
    fn install_keeps_other_settings_in_order() {
        let dir = tmp_dir("order");
        let original = "{\n  \"$schema\": \"x\",\n  \"env\": { \"B\": \"2\", \"A\": \"1\" },\n  \"statusLine\": { \"type\": \"command\", \"command\": \"~/.claude/ccline/ccline\" },\n  \"language\": \"中文\"\n}\n";
        fs::write(dir.join("settings.json"), original).unwrap();
        let exe = fake_exe(&dir);

        // 没有 --force：拒绝，settings 和程序都不动。
        let err = install_into(&dir, &exe, false).err().unwrap();
        assert!(
            err.contains("~/.claude/ccline/ccline") && err.contains("--force"),
            "{err}"
        );
        assert_eq!(
            fs::read_to_string(dir.join("settings.json")).unwrap(),
            original
        );
        assert!(!binary_path(&dir).exists());

        let r = install_into(&dir, &exe, true).unwrap();
        assert!(r.copied);
        assert_eq!(fs::read(binary_path(&dir)).unwrap(), b"binary v2");
        let text = fs::read_to_string(dir.join("settings.json")).unwrap();
        let keys: Vec<String> = obj(serde_json::from_str(&text).unwrap())
            .keys()
            .cloned()
            .collect();
        assert_eq!(keys, ["$schema", "env", "statusLine", "language"]);
        assert!(text.contains("\"B\": \"2\",\n    \"A\": \"1\""), "{text}");
        assert!(text.contains("中文"));
        assert_eq!(fs::read_to_string(r.backup.unwrap()).unwrap(), original);

        // 再装一次：程序照常更新，settings 不变也不产生新备份。
        let r = install_into(&dir, &exe, false).unwrap();
        assert_eq!(r.change, Change::Unchanged);
        assert!(r.backup.is_none());
        assert_eq!(backups(&dir), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn install_creates_settings_when_missing() {
        let dir = tmp_dir("fresh");
        let exe = fake_exe(&dir);
        let r = install_into(&dir, &exe, false).unwrap();
        assert_eq!(r.change, Change::Added);
        assert!(r.backup.is_none());
        let s = obj(
            serde_json::from_str(&fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap(),
        );
        assert!(is_ours(&s["statusLine"]));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_unparseable_settings() {
        let dir = tmp_dir("broken");
        fs::write(dir.join("settings.json"), "{ not json").unwrap();
        let exe = fake_exe(&dir);
        assert!(install_into(&dir, &exe, true)
            .err()
            .unwrap()
            .contains("cannot parse"));
        assert_eq!(
            fs::read_to_string(dir.join("settings.json")).unwrap(),
            "{ not json"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_settings_stay_symlinked() {
        let dir = tmp_dir("symlink");
        let real = dir.join("dotfiles-settings.json");
        fs::write(&real, "{\"model\": \"x\"}").unwrap();
        std::os::unix::fs::symlink(&real, dir.join("settings.json")).unwrap();
        install_into(&dir, &fake_exe(&dir), false).unwrap();
        assert!(fs::symlink_metadata(dir.join("settings.json"))
            .unwrap()
            .file_type()
            .is_symlink());
        assert!(fs::read_to_string(&real)
            .unwrap()
            .contains("one-statusline"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn uninstall_removes_only_our_status_line() {
        let dir = tmp_dir("uninstall");
        fs::write(
            dir.join("settings.json"),
            "{\"model\": \"x\", \"language\": \"en\"}",
        )
        .unwrap();
        install_into(&dir, &fake_exe(&dir), false).unwrap();

        let lines = uninstall_from(&dir, &dir.join("no-state")).unwrap();
        assert!(
            lines.iter().any(|l| l.starts_with("Removed statusLine")),
            "{lines:?}"
        );
        let s = obj(
            serde_json::from_str(&fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap(),
        );
        assert_eq!(s.keys().collect::<Vec<_>>(), ["model", "language"]);
        assert!(!binary_path(&dir).exists());
        assert!(!dir.join("one-statusline").exists());

        // 别人的状态栏不动。
        let foreign = "{\"statusLine\": {\"type\": \"command\", \"command\": \"ccline\"}}";
        fs::write(dir.join("settings.json"), foreign).unwrap();
        let lines = uninstall_from(&dir, &dir.join("no-state")).unwrap();
        assert!(lines[0].contains("left unchanged"), "{lines:?}");
        assert_eq!(
            fs::read_to_string(dir.join("settings.json")).unwrap(),
            foreign
        );
        let _ = fs::remove_dir_all(&dir);
    }
}

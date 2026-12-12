//! macOS 安装包：`.app` 与 dmg。
//!
//! 复用 `release/macos/package.sh` 的各阶段。签名方式由 `configure-signing.sh`
//! 决定：没有 Apple 签名配置时使用 ad-hoc 签名，配置了证书或外部签名服务时按对应
//! 方式签名；`WINC_UPDATE_PRIVATE_KEY` 存在时才生成 appcast。

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::{root, run};

use super::{Context, bash};

/// 编译前检查 `bash`。
pub(super) fn preflight() -> Result<(), String> {
    super::ensure_tool("bash", &["--version"])
}

/// 编译并打包一个 macOS 目标。
pub(super) fn package(context: &Context) -> Result<(), String> {
    if !context.options.no_build {
        build(context)?;
    }

    let signing = signing_env(context)?;
    let mode = signing.get("SIGNING_MODE").map_or("adhoc", String::as_str);
    let script = root().join("release/macos/package.sh");

    run_phase(context, &script, "app", &signing)?;
    if mode == "external" {
        run_phase(context, &script, "sign-app", &signing)?;
    }
    run_phase(context, &script, "dmg", &signing)?;
    if mode != "adhoc" {
        run_phase(context, &script, "sign-dmg", &signing)?;
    }
    if context.signed {
        run_phase(context, &script, "appcast", &signing)?;
    }
    Ok(())
}

/// 编译主程序与终端辅助进程，并生成打包用图标。
fn build(context: &Context) -> Result<(), String> {
    let mut build = Command::new(cargo());
    build
        .args([
            "build",
            "--release",
            "--locked",
            "--target",
            context.target.triple,
            "-p",
            "winc",
            "-p",
            "winc-pty",
        ])
        .env("CARGO_INCREMENTAL", "0");
    run_in_root(&mut build, context)?;

    let out = root()
        .join("target")
        .join(context.target.triple)
        .join("release/bundle/icons");
    let mut icons = Command::new(cargo());
    icons.args(["xtask", "icons"]).arg(out);
    run_in_root(&mut icons, context)
}

/// 让 `configure-signing.sh` 选择签名方式，并读出后续阶段要用的变量。
fn signing_env(context: &Context) -> Result<BTreeMap<String, String>, String> {
    let file = context.work.join("apple-signing.env");
    let _ = fs::remove_file(&file);
    let mut command = bash(&root().join("release/macos/configure-signing.sh"), &[]);
    command.env("GITHUB_ENV", &file);
    run_in_root(&mut command, context)?;

    let text = fs::read_to_string(&file)
        .map_err(|error| format!("读取 {} 失败：{error}", file.display()))?;
    let parsed = parse_env(&text);
    let mut signing = BTreeMap::new();
    for name in ["SIGNING_MODE", "APPLE_SIGNING_IDENTITY", "APPLE_TEAM_ID"] {
        if let Some(value) = parsed.get(name) {
            signing.insert(name.to_owned(), value.clone());
        }
    }
    Ok(signing)
}

/// 解析 GitHub Actions 的环境文件：支持 `KEY=VALUE` 和 `KEY<<DELIM` 多行值。
fn parse_env(text: &str) -> BTreeMap<String, String> {
    let mut values = BTreeMap::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if let Some((name, delimiter)) = line.split_once("<<") {
            let mut value = String::new();
            for next in lines.by_ref() {
                if next == delimiter {
                    break;
                }
                value.push_str(next);
                value.push('\n');
            }
            values.insert(name.trim().to_owned(), value);
        } else if let Some((name, value)) = line.split_once('=') {
            values.insert(name.trim().to_owned(), value.to_owned());
        }
    }
    values
}

/// 运行 `package.sh` 的一个阶段。
fn run_phase(
    context: &Context,
    script: &Path,
    phase: &str,
    signing: &BTreeMap<String, String>,
) -> Result<(), String> {
    let mut command = bash(script, &[phase, context.target.triple]);
    command.envs(signing).env("RUNNER_TEMP", &context.work);
    run_in_root(&mut command, context)
}

/// `cargo` 的路径。
fn cargo() -> PathBuf {
    env::var_os("CARGO").map_or_else(|| PathBuf::from("cargo"), PathBuf::from)
}

/// 在 workspace 根目录运行命令，并传入目标的环境变量。
fn run_in_root(command: &mut Command, context: &Context) -> Result<(), String> {
    command.current_dir(root());
    command.envs(
        context
            .env
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str())),
    );
    run(command)
}

#[cfg(test)]
mod tests {
    use super::parse_env;

    #[test]
    fn parses_simple_and_multiline_values() {
        let text = "SIGNING_MODE=apple\nAPPLE_CERTIFICATE<<__SIGNING__\nabc\ndef\n__SIGNING__\nAPPLE_TEAM_ID=TEAM\n";
        let values = parse_env(text);
        assert_eq!(values["SIGNING_MODE"], "apple");
        assert_eq!(values["APPLE_CERTIFICATE"], "abc\ndef\n");
        assert_eq!(values["APPLE_TEAM_ID"], "TEAM");
    }
}

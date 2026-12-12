//! Linux 安装包：AppImage、deb、rpm 与 Arch 包。
//!
//! 复用 `release/linux/` 下的脚本。AppImage 和 deb 使用 `linuxdeploy` 与
//! `appimagetool`，rpm 和 Arch 包在容器里生成，因此需要本机有 docker。`--baseline`
//! 会让编译在旧 glibc 的容器里进行，接近正式发版的链接环境。

use std::env;
use std::path::PathBuf;
use std::process::Command;

use crate::{root, run};

use super::{Context, bash};

/// 编译前检查 `bash` 和 docker。
pub(super) fn preflight() -> Result<(), String> {
    super::ensure_tool("bash", &["--version"])?;
    super::ensure_tool("docker", &["--version"])
        .map_err(|error| format!("{error}；rpm 和 Arch 包需要 docker，请先安装并启动 Docker"))
}

/// 编译并打包一个 Linux 目标。
pub(super) fn package(context: &Context) -> Result<(), String> {
    if !context.options.no_build {
        build(context)?;
    }

    for script in [
        "release/linux/arch/package.sh",
        "release/linux/rpm/package.sh",
    ] {
        let mut command = bash(&root().join(script), &[context.target.triple]);
        run_in_root(&mut command, context)?;
    }

    let mut tools = Command::new("node");
    tools
        .arg(root().join("release/linux/download-tools.mjs"))
        .current_dir(root());
    run(&mut tools)?;

    let mut package = bash(
        &root().join("release/linux/package.sh"),
        &[context.target.triple],
    );
    run_in_root(&mut package, context)?;

    if context.signed {
        let mut command = Command::new("node");
        command
            .arg(root().join("release/common/sign-updates.mjs"))
            .arg("--platform")
            .arg(context.target.platform)
            .arg("--bundle")
            .arg(&context.bundle);
        run_in_root(&mut command, context)?;
    }
    Ok(())
}

/// 编译主程序与终端辅助进程。
fn build(context: &Context) -> Result<(), String> {
    if context.options.baseline {
        let mut command = bash(&root().join("release/linux/baseline.sh"), &["cargo"]);
        command.args(build_args(context));
        run_in_root(&mut command, context)?;
        let mut icons = bash(&root().join("release/linux/baseline.sh"), &["cargo"]);
        icons.args(icons_args(context));
        run_in_root(&mut icons, context)?;

        let release = root()
            .join("target")
            .join(context.target.triple)
            .join("release");
        let mut verify = bash(&root().join("release/linux/verify-baseline.sh"), &[]);
        verify
            .arg(release.join("winc"))
            .arg(release.join("winc-pty"));
        run_in_root(&mut verify, context)
    } else {
        println!("    未使用 --baseline：本地产物链接本机 glibc，正式发版仍由 CI 控制最低版本");
        let mut build = Command::new(cargo());
        build
            .args(build_args(context))
            .env("CARGO_INCREMENTAL", "0");
        run_in_root(&mut build, context)?;

        let mut icons = Command::new(cargo());
        icons.args(icons_args(context));
        run_in_root(&mut icons, context)
    }
}

/// `cargo build` 的参数。
fn build_args(context: &Context) -> Vec<String> {
    [
        "build",
        "--release",
        "--locked",
        "--target",
        context.target.triple,
        "-p",
        "winc",
        "-p",
        "winc-pty",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

/// `cargo xtask icons` 的参数。
fn icons_args(context: &Context) -> Vec<String> {
    vec![
        "xtask".to_owned(),
        "icons".to_owned(),
        root()
            .join("target")
            .join(context.target.triple)
            .join("release/bundle/icons")
            .display()
            .to_string(),
    ]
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

//! Windows 安装包：NSIS、MSI 与 portable zip。
//!
//! 复用 `release/windows/` 下的脚本；本模块只负责准备编译环境、决定是否签名并按
//! 发布文件名产出。NSIS 和 `WiX` 默认取 `Program Files (x86)`，也接受 `--tools`、
//! `WINC_DIST_TOOLS` 或仓库里被忽略的 `docs/scripts/tools`。

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::{root, run};

use super::target::{Arch, Target};
use super::{Context, capture};

/// NSIS 与 `WiX` 的安装目录。
struct Tools {
    nsis: PathBuf,
    wix: PathBuf,
}

/// 编译前检查 `pwsh` 和打包工具。
pub(super) fn preflight(explicit: Option<&Path>) -> Result<(), String> {
    super::ensure_tool("pwsh", &["-NoProfile", "-Command", "exit 0"])?;
    tools(explicit).map(|_| ())
}

/// 编译并打包一个 Windows 目标。
pub(super) fn package(context: &Context) -> Result<(), String> {
    let tools = tools(context.options.tools.as_deref())?;
    let thumbprint = certificate_thumbprint(&context.work)?;

    if !context.options.no_build {
        build(context)?;
    }
    icons(context)?;
    conpty(context)?;

    let mut sign = pwsh(&root().join("release/windows/sign.ps1"));
    sign.args(["-Target", context.target.triple]);
    if let Some(thumbprint) = &thumbprint {
        sign.env("WINDOWS_CERTIFICATE_THUMBPRINT", thumbprint);
        run_in_root(&mut sign, context)?;
    }

    for phase in ["installers", "portable"] {
        let mut command = pwsh(&root().join("release/windows/package.ps1"));
        command
            .args(["-Phase", phase, "-Target", context.target.triple])
            .env("RUNNER_TEMP", &context.work)
            .env("NSIS_DIR", &tools.nsis)
            .env("WIX_DIR", &tools.wix);
        if let Some(thumbprint) = &thumbprint {
            command.env("WINDOWS_CERTIFICATE_THUMBPRINT", thumbprint);
        }
        run_in_root(&mut command, context)?;
    }

    if context.signed {
        sign_updates(context)?;
    }
    Ok(())
}

/// 用 MSVC 环境编译主程序、终端辅助进程和 WSL 文件监视器。
fn build(context: &Context) -> Result<(), String> {
    let visual_studio = visual_studio_env(context.target, &context.work)?;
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
    apply(&mut build, &visual_studio);
    run_in_root(&mut build, context)?;

    let watch = context.target.watch_triple();
    ensure_rust_target(watch)?;
    let mut watch_build = Command::new(cargo());
    watch_build
        .args([
            "build",
            "--release",
            "--locked",
            "--target",
            watch,
            "-p",
            "winc-watch",
        ])
        .env("CARGO_INCREMENTAL", "0")
        .env("CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER", "rust-lld")
        .env("CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER", "rust-lld");
    apply(&mut watch_build, &visual_studio);
    run_in_root(&mut watch_build, context)
}

/// 生成安装包需要的 PNG 和 ICO 图标。
fn icons(context: &Context) -> Result<(), String> {
    let out = root()
        .join("target")
        .join(context.target.triple)
        .join("release/bundle/icons");
    let mut command = Command::new(cargo());
    command.args(["xtask", "icons"]).arg(out);
    // `--no-build` 时产物已经在，图标步骤也不该因为缺少 MSVC 而失败。
    let visual_studio = visual_studio_env(context.target, &context.work).unwrap_or_default();
    apply(&mut command, &visual_studio);
    run_in_root(&mut command, context)
}

/// 下载固定版本的 `conpty.dll` 和 `OpenConsole.exe`。
fn conpty(context: &Context) -> Result<(), String> {
    let destination = root()
        .join("target")
        .join(context.target.triple)
        .join("release");
    let mut command = pwsh(&root().join("release/windows/conpty.ps1"));
    command
        .args(["-Destination"])
        .arg(destination)
        .args(["-Target", context.target.triple]);
    run_in_root(&mut command, context)
}

/// 生成并签名 Windows 更新源。
fn sign_updates(context: &Context) -> Result<(), String> {
    let mut command = Command::new("node");
    command
        .arg(root().join("release/common/sign-updates.mjs"))
        .arg("--platform")
        .arg(context.target.platform)
        .arg("--bundle")
        .arg(&context.bundle);
    run_in_root(&mut command, context)
}

/// 找出 NSIS 和 `WiX` 目录。
fn tools(explicit: Option<&Path>) -> Result<Tools, String> {
    if let Some(directory) = explicit {
        return tools_at(directory).ok_or_else(|| {
            format!(
                "{} 里没有 NSIS 和 WiX Toolset v3.14；需要 NSIS/makensis.exe 和 \
                 WiX Toolset v3.14/bin/candle.exe",
                directory.display()
            )
        });
    }

    let mut candidates = Vec::new();
    if let Ok(directory) = env::var("WINC_DIST_TOOLS") {
        candidates.push(PathBuf::from(directory));
    }
    candidates.push(root().join("docs/scripts/tools"));
    if let Ok(program_files) = env::var("ProgramFiles(x86)") {
        candidates.push(PathBuf::from(program_files));
    }

    for directory in candidates {
        if let Some(tools) = tools_at(&directory) {
            return Ok(tools);
        }
    }
    Err(
        "未找到 NSIS 和 WiX Toolset v3.14；请用 --tools 指定目录，或安装到 Program Files (x86)"
            .to_owned(),
    )
}

/// 检查一个候选目录是否同时装有 NSIS 和 `WiX`。
fn tools_at(directory: &Path) -> Option<Tools> {
    let nsis = directory.join("NSIS");
    let wix = directory.join("WiX Toolset v3.14/bin");
    (nsis.join("makensis.exe").is_file()
        && wix.join("candle.exe").is_file()
        && wix.join("light.exe").is_file())
    .then_some(Tools { nsis, wix })
}

/// 读取证书指纹；设置 `WINDOWS_CERTIFICATE` 时先导入证书。
fn certificate_thumbprint(work: &Path) -> Result<Option<String>, String> {
    if let Ok(thumbprint) = env::var("WINDOWS_CERTIFICATE_THUMBPRINT")
        && !thumbprint.trim().is_empty()
    {
        return Ok(Some(thumbprint.trim().to_owned()));
    }
    let Some(certificate) = env::var("WINDOWS_CERTIFICATE")
        .ok()
        .filter(|value| !value.trim().is_empty())
    else {
        return Ok(None);
    };

    let script = r#"
$ErrorActionPreference = 'Stop'
$pfx = Join-Path $env:RUNNER_TEMP 'codesign.pfx'
[IO.File]::WriteAllBytes($pfx, [Convert]::FromBase64String($env:WINDOWS_CERTIFICATE))
try {
    $secure = ConvertTo-SecureString $env:WINDOWS_CERTIFICATE_PASSWORD -AsPlainText -Force
    $cert = Import-PfxCertificate -FilePath $pfx -CertStoreLocation Cert:\CurrentUser\My -Password $secure
    Write-Output $cert.Thumbprint
} finally {
    Remove-Item $pfx -ErrorAction SilentlyContinue
}
"#;
    let output = Command::new("pwsh")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .env("RUNNER_TEMP", work)
        .env("WINDOWS_CERTIFICATE", certificate)
        .env(
            "WINDOWS_CERTIFICATE_PASSWORD",
            env::var("WINDOWS_CERTIFICATE_PASSWORD").unwrap_or_default(),
        )
        .output()
        .map_err(|error| format!("无法导入 Windows 证书：{error}"))?;
    if !output.status.success() {
        return Err(format!(
            "导入 Windows 证书失败：{}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let thumbprint = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if thumbprint.is_empty() {
        return Err("导入 Windows 证书后没有读到指纹".to_owned());
    }
    Ok(Some(thumbprint))
}

/// 读取 Visual Studio 的编译环境。
///
/// rustc 的 MSVC 后端要能找到 `link.exe`；没有安装 Visual Studio 时返回空列表，让
/// 编译本身报告缺什么。
fn visual_studio_env(target: Target, work: &Path) -> Result<Vec<(String, String)>, String> {
    let Some(program_files) = env::var("ProgramFiles(x86)")
        .ok()
        .or_else(|| env::var("ProgramFiles").ok())
    else {
        return Ok(Vec::new());
    };
    let vswhere =
        PathBuf::from(program_files).join("Microsoft Visual Studio/Installer/vswhere.exe");
    if !vswhere.is_file() {
        return Ok(Vec::new());
    }

    let component = match target.arch {
        Arch::X64 => "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
        Arch::Arm64 => "Microsoft.VisualStudio.Component.VC.Tools.ARM64",
    };
    let output = Command::new(&vswhere)
        .args([
            "-latest",
            "-products",
            "*",
            "-requires",
            component,
            "-property",
            "installationPath",
        ])
        .output()
        .map_err(|error| format!("无法运行 vswhere：{error}"))?;
    let installation = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if !output.status.success() || installation.is_empty() {
        return Err("未找到 Visual Studio 的 C++ 生成工具；请安装“使用 C++ 的桌面开发”".to_owned());
    }

    let dev_cmd = Path::new(&installation).join("Common7/Tools/VsDevCmd.bat");
    let host = match env::consts::ARCH {
        "aarch64" => "arm64",
        _ => "x64",
    };
    // cmd 不认 Rust 为参数加的 `\"` 转义，因此把命令写进临时批处理再执行。
    let script = work.join("vsdevcmd.bat");
    let contents = format!(
        "@echo off\r\ncall \"{}\" -no_logo -arch={} -host_arch={host} >nul\r\nset\r\n",
        dev_cmd.display(),
        target.arch.msvc()
    );
    std::fs::write(&script, contents)
        .map_err(|error| format!("写入 {} 失败：{error}", script.display()))?;
    let output = Command::new("cmd.exe")
        .args(["/d", "/c"])
        .arg(&script)
        .output()
        .map_err(|error| format!("无法运行 VsDevCmd：{error}"))?;
    if !output.status.success() {
        return Err(format!(
            "VsDevCmd 失败：{}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }

    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let (name, value) = line.trim_end_matches('\r').split_once('=')?;
            (!name.is_empty()).then(|| (name.to_owned(), value.to_owned()))
        })
        .collect())
}

/// 确保 rustup 安装了编译 WSL 文件监视器所需的 Linux 目标。
fn ensure_rust_target(triple: &str) -> Result<(), String> {
    let mut installed = Command::new("rustup");
    installed.args(["target", "list", "--installed"]);
    let output = capture(&mut installed)?;
    if output.lines().any(|line| line.trim() == triple) {
        return Ok(());
    }
    let mut add = Command::new("rustup");
    add.args(["target", "add", triple]);
    run(&mut add)
}

/// 把 Visual Studio 的环境变量传给命令。
fn apply(command: &mut Command, visual_studio: &[(String, String)]) {
    command.envs(
        visual_studio
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str())),
    );
}

/// 运行 PowerShell 脚本。
fn pwsh(script: &Path) -> Command {
    let mut command = Command::new("pwsh");
    command
        .args(["-NoProfile", "-NonInteractive", "-File"])
        .arg(script);
    command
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

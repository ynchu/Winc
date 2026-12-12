//! `dist` 子命令：按平台打出发布用的安装包。
//!
//! 流程与 GitHub Release 的打包段一致，但只在本地运行：编译、调用 `release/` 下
//! 各平台的打包脚本、按发布文件名暂存到 `target/dist`，最后写 `SHA256SUMS`。它不
//! 创建标签、不上传 GitHub Release。
//!
//! 目标选择参考 boilerplates 的 dist：默认本机，`--target` 可指定完整 triple 或
//! 平台别名。安装包只能在本机可原生打包的平台上生成，因此跨平台目标会直接报错。
//!
//! 具体职责按子模块拆分：
//! - `target`：目标解析与本机校验；
//! - `windows`、`macos`、`linux`：各平台的编译与打包；
//! - `assets`：发布文件名暂存、远端服务进程与校验和。

mod assets;
mod linux;
mod macos;
mod target;
mod windows;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::root;
use crate::run as run_command;

use target::Target;

/// `dist` 的参数。
#[derive(Debug, PartialEq, Eq)]
struct Options {
    /// 要打包的目标；为空时取本机。
    targets: Vec<String>,
    /// 复用已有构建产物，不再编译。
    no_build: bool,
    /// Linux 上通过 baseline 容器编译，链接旧 glibc。
    baseline: bool,
    /// 产物目录。
    out: PathBuf,
    /// NSIS 与 `WiX` 所在目录；`None` 时依次查找环境变量、仓库本地工具和 Program Files。
    tools: Option<PathBuf>,
}

/// 一个目标的打包上下文，供各平台模块共享。
struct Context<'a> {
    target: Target,
    options: &'a Options,
    bundle: PathBuf,
    work: PathBuf,
    /// 编译和签名步骤需要的环境变量（更新通道、远端服务清单等）。
    env: Vec<(String, String)>,
    /// 是否配置了更新签名密钥，决定是否生成 appcast。
    signed: bool,
}

/// 执行 `dist` 子命令。
///
/// 先解析全部目标，再逐个编译、打包；任一目标失败都会立即返回错误。
///
/// # Errors
///
/// 参数无效、目标无法在本机打包、外部工具缺失或打包脚本失败时返回原因。
pub fn run(args: &[String]) -> Result<(), String> {
    let options = parse(args)?;
    let host = target::host()?;
    let selected = resolve(&host, &options.targets)?;
    prepare_out(&options.out)?;
    ensure_tool("node", &["--version"])?;

    let server_manifest = assets::server_manifest()?;
    let mut artifacts = Vec::new();
    for target in selected {
        println!("==> {}（{}）", target.platform, target.triple);
        artifacts.extend(run_target(target, &options, server_manifest.as_deref())?);
    }
    if server_manifest.is_some() {
        artifacts.extend(assets::stage_servers(&options)?);
    }
    let sums = assets::write_checksums(&options.out, &artifacts)?;
    for artifact in &artifacts {
        println!("    {}", artifact.display());
    }
    println!("    {}", sums.display());
    println!("==> {}", options.out.display());
    Ok(())
}

/// 解析命令行参数。
fn parse(args: &[String]) -> Result<Options, String> {
    let mut options = Options {
        targets: Vec::new(),
        no_build: false,
        baseline: false,
        out: root().join("target/dist"),
        tools: None,
    };

    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--target" => {
                let value = args.next().ok_or("--target 后面要跟目标")?;
                for name in value
                    .split(',')
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                {
                    options.targets.push(name.to_owned());
                }
            }
            "--no-build" => options.no_build = true,
            "--baseline" => options.baseline = true,
            "--out" => {
                options.out = PathBuf::from(args.next().ok_or("--out 后面要跟目录")?);
            }
            "--tools" => {
                options.tools = Some(PathBuf::from(args.next().ok_or("--tools 后面要跟目录")?));
            }
            other => return Err(format!("dist 不认识参数 {other}")),
        }
    }

    Ok(options)
}

/// 把请求的目标名解析为目标列表；未指定时取本机。
fn resolve(host: &Target, requested: &[String]) -> Result<Vec<Target>, String> {
    if requested.is_empty() {
        return Ok(vec![*host]);
    }

    let mut selected: Vec<Target> = Vec::new();
    for name in requested {
        let target = target::resolve(name).ok_or_else(|| {
            let available = target::available()
                .iter()
                .map(|target| target.platform)
                .collect::<Vec<_>>()
                .join("、");
            format!("不支持的目标 '{name}'；可用目标：{available}")
        })?;
        target::assert_native(*host, target)?;
        if !selected
            .iter()
            .any(|existing| existing.triple == target.triple)
        {
            selected.push(target);
        }
    }
    Ok(selected)
}

/// 清空并创建产物目录。
///
/// `target` 下的目录视为构建产物，可以直接重建；其他位置只接受不存在的目录或空目录，
/// 避免误删用户文件。
fn prepare_out(out: &Path) -> Result<(), String> {
    if out.exists() {
        let target_root = root().join("target");
        if out == target_root {
            return Err("--out 不能是 target 目录本身".to_owned());
        }
        if out.starts_with(&target_root) {
            fs::remove_dir_all(out)
                .map_err(|error| format!("清空 {} 失败：{error}", out.display()))?;
        } else {
            let empty = fs::read_dir(out)
                .map_err(|error| format!("读取 {} 失败：{error}", out.display()))?
                .next()
                .is_none();
            if !empty {
                return Err(format!(
                    "产物目录 {} 不是空的；请换一个目录或先手动清空",
                    out.display()
                ));
            }
        }
    }
    fs::create_dir_all(out).map_err(|error| format!("创建 {} 失败：{error}", out.display()))
}

/// 打包一个目标，返回暂存后的产物路径。
fn run_target(
    target: Target,
    options: &Options,
    server_manifest: Option<&str>,
) -> Result<Vec<PathBuf>, String> {
    let release = root().join("target").join(target.triple).join("release");
    let work = release.join("dist-work");
    let bundle = release.join("bundle");
    fs::create_dir_all(&work).map_err(|error| format!("创建 {} 失败：{error}", work.display()))?;

    let update = update_config(&work)?;
    let signed = update.is_some();
    if signed && options.no_build {
        println!("    复用已有构建：请确认它已嵌入当前更新密钥对应的公钥");
    }
    let mut env = update.unwrap_or_default();
    if let Some(manifest) = server_manifest {
        env.push(("WINC_REMOTE_SERVERS".to_owned(), manifest.to_owned()));
    }

    preflight(target, options)?;

    let context = Context {
        target,
        options,
        bundle,
        work,
        env,
        signed,
    };

    match target.os {
        target::Os::Windows => windows::package(&context)?,
        target::Os::Mac => macos::package(&context)?,
        target::Os::Linux => linux::package(&context)?,
    }

    assets::stage(&context)
}

/// 生成构建配置，并返回编译时要用的更新环境变量。
///
/// 有 `WINC_UPDATE_PRIVATE_KEY` 时由 `config.mjs` 推导更新通道和公钥，产物就能读取
/// 更新源；没有密钥时只生成 MSI 等打包脚本需要的版本信息。
fn update_config(work: &Path) -> Result<Option<Vec<(String, String)>>, String> {
    let config = work.join("build-config.json");
    let env_file = work.join("build-config.env");
    let key = std::env::var("WINC_UPDATE_PRIVATE_KEY")
        .ok()
        .filter(|value| !value.trim().is_empty());
    let mut command = Command::new("node");
    command
        .arg(root().join("release/common/config.mjs"))
        .arg("--output")
        .arg(&config)
        .arg("--env-out")
        .arg(&env_file);
    if key.is_none() {
        command.arg("--optional-key");
    }
    run_command(&mut command)?;

    if key.is_none() {
        return Ok(None);
    }
    let text = fs::read_to_string(&env_file)
        .map_err(|error| format!("读取 {} 失败：{error}", env_file.display()))?;
    let mut env = Vec::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let (name, value) = line
            .split_once('=')
            .ok_or_else(|| format!("无法解析构建环境：{line}"))?;
        env.push((name.to_owned(), value.to_owned()));
    }
    Ok(Some(env))
}

/// 编译前检查本机是否具备打包所需的外部工具。
fn preflight(target: Target, options: &Options) -> Result<(), String> {
    match target.os {
        target::Os::Windows => windows::preflight(options.tools.as_deref()),
        target::Os::Mac => macos::preflight(),
        target::Os::Linux => linux::preflight(),
    }
}

/// 检查命令能否运行。
fn ensure_tool(name: &str, args: &[&str]) -> Result<(), String> {
    let output = Command::new(name)
        .args(args)
        .output()
        .map_err(|error| format!("无法运行 {name}：{error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{name} 运行失败：{}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

/// 运行命令并返回标准输出。
fn capture(command: &mut Command) -> Result<String, String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let output = command
        .output()
        .map_err(|error| format!("无法运行 {name}：{error}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    } else {
        Err(format!(
            "{name} 失败：{}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

/// 运行 `bash` 脚本。
fn bash(script: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("bash");
    command.arg(script).args(args);
    command
}

//! 发布文件名暂存、远端服务进程与校验和。
//!
//! 文件命名与 `release/common/collect-assets.mjs` 保持一致，避免本地产物与 GitHub
//! Release 的资产名不同；远端服务进程沿用 `cargo xtask server` 的输出目录。

use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

use super::{Context, capture, root};
use crate::server::PROGRAMS;

/// 远端服务进程的输出目录。
fn server_dir() -> PathBuf {
    root().join("target/remote-server")
}

/// 检查六个远端服务进程是否都已在本地构建。
fn servers_present() -> bool {
    PROGRAMS
        .iter()
        .all(|(_, name)| server_dir().join(name).is_file())
}

/// 生成编译时要嵌入的远端服务清单。
///
/// 清单记录每个进程的大小和 SHA-256；没有全部构建时返回 `None`，并提示先运行
/// `cargo xtask server`。
pub(super) fn server_manifest() -> Result<Option<String>, String> {
    if !servers_present() {
        println!("    未找到完整的 target/remote-server，跳过远端服务清单");
        return Ok(None);
    }
    let mut command = Command::new("node");
    command
        .arg(root().join("release/common/servers.mjs"))
        .arg("manifest")
        .arg("--dir")
        .arg(server_dir());
    let output = capture(&mut command)?;
    let manifest = output
        .lines()
        .find_map(|line| line.strip_prefix("WINC_REMOTE_SERVERS="))
        .ok_or_else(|| "servers.mjs 没有输出 WINC_REMOTE_SERVERS".to_owned())?;
    Ok(Some(manifest.to_owned()))
}

/// 把平台产物按发布文件名复制到产物目录。
pub(super) fn stage(context: &Context) -> Result<Vec<PathBuf>, String> {
    if !context.signed {
        // 上一次带更新密钥的打包可能留下了 appcast，不能混进未签名的产物。
        let updates = context.bundle.join("updates");
        if updates.exists() {
            fs::remove_dir_all(&updates)
                .map_err(|error| format!("删除 {} 失败：{error}", updates.display()))?;
        }
        println!("    未设置 WINC_UPDATE_PRIVATE_KEY，跳过 appcast");
    }
    let mut command = Command::new("node");
    command
        .arg(root().join("release/common/collect-assets.mjs"))
        .arg("--platform")
        .arg(context.target.platform)
        .arg("--bundle")
        .arg(&context.bundle)
        .arg("--out")
        .arg(&context.options.out);
    if !context.signed {
        command.arg("--allow-missing-feed");
    }
    let output = capture(&mut command)?;
    Ok(output
        .lines()
        .filter(|line| !line.is_empty())
        .map(PathBuf::from)
        .collect())
}

/// 把远端服务进程按发布文件名暂存；没有全部构建时跳过。
pub(super) fn stage_servers(options: &super::Options) -> Result<Vec<PathBuf>, String> {
    if !servers_present() {
        return Ok(Vec::new());
    }
    let mut command = Command::new("node");
    command
        .arg(root().join("release/common/servers.mjs"))
        .arg("stage")
        .arg("--dir")
        .arg(server_dir())
        .arg("--out")
        .arg(&options.out);
    let output = capture(&mut command)?;
    Ok(output
        .lines()
        .filter(|line| !line.is_empty())
        .map(PathBuf::from)
        .collect())
}

/// 写出 `SHA256SUMS`；格式与 `release/common/publish.mjs` 相同。
///
/// 每行 `<hash>  <name>`，按文件名排序，文件本身不列入。
pub(super) fn write_checksums(out: &Path, artifacts: &[PathBuf]) -> Result<PathBuf, String> {
    let mut entries = artifacts
        .iter()
        .filter_map(|path| {
            let name = path.file_name()?.to_str()?;
            (name != "SHA256SUMS").then(|| (name.to_owned(), path.clone()))
        })
        .collect::<Vec<_>>();
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    entries.dedup_by(|left, right| left.0 == right.0);

    let mut text = String::new();
    for (name, path) in entries {
        let hash = sha256_file(&path)?;
        text.push_str(&format!("{hash}  {name}\n"));
    }

    let sums = out.join("SHA256SUMS");
    fs::write(&sums, text).map_err(|error| format!("写入 {} 失败：{error}", sums.display()))?;
    Ok(sums)
}

/// 分块计算文件的 SHA-256。
fn sha256_file(path: &Path) -> Result<String, String> {
    let file =
        File::open(path).map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
    let mut reader = BufReader::new(file);
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let digest = hasher.finalize();
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::sha256_file;
    use std::env;
    use std::fs;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        env::temp_dir().join(format!("winc-dist-{name}-{}", std::process::id()))
    }

    #[test]
    fn sha256_matches_known_vector() {
        let dir = temp_dir("sha");
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("abc");
        fs::write(&file, b"abc").unwrap();
        assert_eq!(
            sha256_file(&file).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}

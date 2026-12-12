//! 目标解析与本机校验。
//!
//! 安装包由各平台原生工具生成，因此只接受本机可打包的目标：Windows 与 macOS 允许
//! 同一系统内的另一个架构，Linux 要求架构一致。

use std::process::Command;

use super::capture;

/// 操作系统。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Os {
    Windows,
    Mac,
    Linux,
}

impl Os {
    /// 用于错误信息和别名前缀的名称。
    fn name(self) -> &'static str {
        match self {
            Os::Windows => "windows",
            Os::Mac => "macos",
            Os::Linux => "linux",
        }
    }

    /// 人类可读的系统名。
    fn label(self) -> &'static str {
        match self {
            Os::Windows => "Windows",
            Os::Mac => "macOS",
            Os::Linux => "Linux",
        }
    }
}

/// CPU 架构。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Arch {
    X64,
    Arm64,
}

impl Arch {
    /// 发布文件名和别名里使用的架构名。
    fn name(self) -> &'static str {
        match self {
            Arch::X64 => "x64",
            Arch::Arm64 => "arm64",
        }
    }

    /// MSVC 工具链使用的架构名。
    pub(super) fn msvc(self) -> &'static str {
        match self {
            Arch::X64 => "x64",
            Arch::Arm64 => "arm64",
        }
    }
}

/// 一个可打包的目标。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Target {
    /// Rust target triple。
    pub(super) triple: &'static str,
    /// 发布文件名里的平台名，如 `windows-x64`。
    pub(super) platform: &'static str,
    pub(super) os: Os,
    pub(super) arch: Arch,
}

impl Target {
    /// `os-arch` 形式的别名，如 `windows-x86_64`。
    fn alias(self) -> String {
        let arch = match self.arch {
            Arch::X64 => "x86_64",
            Arch::Arm64 => "aarch64",
        };
        format!("{}-{arch}", self.os.name())
    }

    /// Windows 安装包随附的 WSL 文件监视器目标。
    pub(super) fn watch_triple(self) -> &'static str {
        match self.arch {
            Arch::X64 => "x86_64-unknown-linux-musl",
            Arch::Arm64 => "aarch64-unknown-linux-musl",
        }
    }
}

/// 本命令认识的全部目标。
const TARGETS: [Target; 6] = [
    Target {
        triple: "x86_64-pc-windows-msvc",
        platform: "windows-x64",
        os: Os::Windows,
        arch: Arch::X64,
    },
    Target {
        triple: "aarch64-pc-windows-msvc",
        platform: "windows-arm64",
        os: Os::Windows,
        arch: Arch::Arm64,
    },
    Target {
        triple: "aarch64-apple-darwin",
        platform: "macos-arm64",
        os: Os::Mac,
        arch: Arch::Arm64,
    },
    Target {
        triple: "x86_64-apple-darwin",
        platform: "macos-x64",
        os: Os::Mac,
        arch: Arch::X64,
    },
    Target {
        triple: "x86_64-unknown-linux-gnu",
        platform: "linux-x64",
        os: Os::Linux,
        arch: Arch::X64,
    },
    Target {
        triple: "aarch64-unknown-linux-gnu",
        platform: "linux-arm64",
        os: Os::Linux,
        arch: Arch::Arm64,
    },
];

/// 全部目标，用于错误提示。
pub(super) fn available() -> &'static [Target] {
    &TARGETS
}

/// 按完整 triple、平台名或 `os-arch` 别名查找目标。
pub(super) fn resolve(name: &str) -> Option<Target> {
    let name = name.trim();
    TARGETS
        .iter()
        .copied()
        .find(|target| target.triple == name || target.platform == name || target.alias() == name)
}

/// 读取当前 rustc 的 host triple，并映射为本机目标。
pub(super) fn host() -> Result<Target, String> {
    let mut command = Command::new("rustc");
    command.args(["-vV"]);
    let output = capture(&mut command)?;
    let triple = output
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .map(str::trim)
        .filter(|triple| !triple.is_empty())
        .ok_or_else(|| "无法从 rustc -vV 读取 host triple".to_owned())?;
    resolve(triple).ok_or_else(|| {
        format!("不支持在 {triple} 上打包；请换一个受支持的平台运行 cargo xtask dist")
    })
}

/// 校验目标能否在当前主机上原生打包。
///
/// Windows 和 macOS 可以在同一系统内交叉到另一个架构，前提是安装了对应工具链；
/// Linux 的打包工具只能处理本机架构。
pub(super) fn assert_native(host: Target, target: Target) -> Result<(), String> {
    match (host.os, target.os) {
        (Os::Windows, Os::Windows) | (Os::Mac, Os::Mac) => Ok(()),
        (Os::Linux, Os::Linux) if host.arch == target.arch => Ok(()),
        (Os::Linux, Os::Linux) => Err(format!(
            "{} 是 {} 架构，只能在 {} 主机上打包；本机是 {}",
            target.platform,
            target.arch.name(),
            target.arch.name(),
            host.arch.name()
        )),
        _ => Err(format!(
            "{} 只能在 {} 上打包，当前主机是 {}（{}）",
            target.platform,
            target.os.label(),
            host.os.label(),
            host.platform
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::{Arch, Os, Target, assert_native, resolve};

    fn target(triple: &str) -> Target {
        resolve(triple).unwrap()
    }

    #[test]
    fn resolves_triples_platform_names_and_aliases() {
        assert_eq!(target("x86_64-pc-windows-msvc").platform, "windows-x64");
        assert_eq!(target("windows-x64").triple, "x86_64-pc-windows-msvc");
        assert_eq!(target("windows-x86_64").platform, "windows-x64");
        assert_eq!(target("macos-arm64").triple, "aarch64-apple-darwin");
        assert_eq!(target("macos-aarch64").platform, "macos-arm64");
        assert_eq!(target("linux-x64").triple, "x86_64-unknown-linux-gnu");
        assert_eq!(target("linux-x86_64").platform, "linux-x64");
        assert!(resolve("freebsd-x64").is_none());
    }

    #[test]
    fn rejects_other_platforms() {
        let host = target("x86_64-pc-windows-msvc");
        let error = assert_native(host, target("linux-x64")).unwrap_err();
        assert!(
            error.contains("Linux") && error.contains("Windows"),
            "{error}"
        );
    }

    #[test]
    fn rejects_linux_architecture_mismatch() {
        let host = target("x86_64-unknown-linux-gnu");
        let error = assert_native(host, target("linux-arm64")).unwrap_err();
        assert!(error.contains("arm64") && error.contains("x64"), "{error}");
        assert!(assert_native(host, target("linux-x64")).is_ok());
    }

    #[test]
    fn allows_both_arches_on_windows_and_macos() {
        assert!(
            assert_native(
                target("x86_64-pc-windows-msvc"),
                target("aarch64-pc-windows-msvc")
            )
            .is_ok()
        );
        assert!(
            assert_native(
                target("aarch64-apple-darwin"),
                target("x86_64-apple-darwin")
            )
            .is_ok()
        );
    }

    #[test]
    fn aliases_include_os_and_architecture() {
        let mac = target("macos-arm64");
        assert_eq!(mac.os, Os::Mac);
        assert_eq!(mac.arch, Arch::Arm64);
        assert_eq!(mac.alias(), "macos-aarch64");
    }
}

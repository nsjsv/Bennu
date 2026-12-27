//! 外部工具读的是不可信的文件，坏文件能拿到工具里的执行权。所以预览、缩略图、搜索服务起的工具都经
//! `bennu-confine`：它先给自己加上限制（只读得到给它的文件和系统目录、只写得了给它的目录、断网、碰不了
//! 别的进程），再变成工具。主程序照旧用最省的 `posix_spawn` 起它——在 fork 出来的子进程里加限制要放弃
//! `posix_spawn`，几百 MB 的主程序每起一次工具都要复制页表。为什么、怎么改见
//! `.trellis/spec/guides/decoder-sandbox-guide.md`。

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Once;

/// 启动器命令行里的开关（`bennu-confine` 按同样的名字解析）。
pub mod flags {
    pub const FILE_OPERATION: &str = "file-operation";
    pub const READ: &str = "--read";
    pub const WRITE: &str = "--write";
    pub const LIST: &str = "--list";
    pub const GPU: &str = "--gpu";
    pub const UNIX_SOCKETS: &str = "--unix-sockets";
    pub const PRIVATE_DIRS: &str = "--private-dirs";
    pub const END: &str = "--";
}

/// 启动器自己退出时的退出码（工具自己的退出码原样传出来）。
pub mod exit {
    /// 要私有 /tmp 的工具（`with_private_dirs`）在不让建用户命名空间的系统上不起。退到真正的 /tmp 里起的话，
    /// LibreOffice 要删掉它自己的单实例管道才算转成，landlock 的删除权只能按目录给，等于让读了不可信文档的
    /// LibreOffice 能删、换用户自己放在 /tmp 下的文件和 socket（B-034，用户 2026-12-19 定不起）。
    pub const PRIVATE_DIRS_REFUSED: i32 = 125;
}

/// 这一次工具能碰什么（系统目录、字体总是读得到）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolAccess {
    reads: Vec<PathBuf>,
    writes: Vec<PathBuf>,
    lists: Vec<PathBuf>,
    gpu: bool,
    unix_sockets: bool,
    private_dirs: bool,
}

impl ToolAccess {
    /// 只读那一个输入。
    pub fn reading(input: impl Into<PathBuf>) -> Self {
        Self::system_only().and_reading(input)
    }

    /// 不读用户的任何文件（硬解探测这种只用系统里的东西的）。
    pub fn system_only() -> Self {
        Self::default()
    }

    pub fn and_reading(mut self, path: impl Into<PathBuf>) -> Self {
        self.reads.push(path.into());
        self
    }

    /// 能在 `path`（目录或文件）里写、建、删。
    pub fn and_writing(mut self, path: impl Into<PathBuf>) -> Self {
        self.writes.push(path.into());
        self
    }

    /// 看得到 `directory` 里有哪些名字，里面的文件还是读不到。
    pub fn and_listing(mut self, directory: impl Into<PathBuf>) -> Self {
        self.lists.push(directory.into());
        self
    }

    /// 视频硬解：显卡的设备节点。
    pub fn with_gpu(mut self) -> Self {
        self.gpu = true;
        self
    }

    /// 本机 unix socket（LibreOffice 的单实例管道）。还是连不上域外抽象 socket、内核支持时连不上路径 socket。
    pub fn with_unix_sockets(mut self) -> Self {
        self.unix_sockets = true;
        self
    }

    /// 给它自己的空 /tmp 和运行目录（真正的看不到：别的程序的临时文件，会话里 gpg-agent、ssh-agent、D-Bus 的
    /// socket）：写死往 /tmp 里建东西、又要 unix socket 的工具（LibreOffice 的单实例管道）。系统不让建用户命名空间时
    /// 不起它，退出码 `exit::PRIVATE_DIRS_REFUSED`。
    pub fn with_private_dirs(mut self) -> Self {
        self.private_dirs = true;
        self
    }

    fn launcher_arguments(&self) -> Vec<&OsStr> {
        let mut arguments = Vec::new();
        for (flag, paths) in [
            (flags::READ, &self.reads),
            (flags::WRITE, &self.writes),
            (flags::LIST, &self.lists),
        ] {
            for path in paths {
                arguments.push(OsStr::new(flag));
                arguments.push(path.as_os_str());
            }
        }
        if self.gpu {
            arguments.push(OsStr::new(flags::GPU));
        }
        if self.unix_sockets {
            arguments.push(OsStr::new(flags::UNIX_SOCKETS));
        }
        if self.private_dirs {
            arguments.push(OsStr::new(flags::PRIVATE_DIRS));
        }
        arguments.push(OsStr::new(flags::END));
        arguments
    }
}

/// 经启动器起 `program` 的命令；调用方接着加工具自己的参数、环境、管道，`spawn` 和原来一样。工具没装时
/// 用空程序名让 `spawn` 报 `NotFound`（界面据此提示安装），不能按原名再试一次：刚装上的工具会绕过启动器。
pub fn command(program: impl AsRef<OsStr>, access: &ToolAccess) -> tokio::process::Command {
    tokio::process::Command::from(std_command(program, access))
}

/// 同 [`command`]，给同步代码用。
pub fn std_command(program: impl AsRef<OsStr>, access: &ToolAccess) -> std::process::Command {
    warn_once_without_file_restriction();
    launch(program.as_ref(), &access.launcher_arguments())
}

pub fn file_operation_command(program: impl AsRef<OsStr>) -> tokio::process::Command {
    launch(program.as_ref(), &[OsStr::new(flags::FILE_OPERATION)]).into()
}

fn launch(program: &OsStr, launcher_arguments: &[&OsStr]) -> std::process::Command {
    let Some(tool) = located_tool(program) else {
        return std::process::Command::new("");
    };
    let mut command = std::process::Command::new(launcher());
    command.args(launcher_arguments).arg(tool);
    command
}

/// 含 `/` 的是调用方给的路径；否则按 PATH 找。不是可执行文件就是 `None`：起不来的命令留给 `spawn` 报
/// `NotFound`，和不经启动器时一样。
fn located_tool(program: &OsStr) -> Option<PathBuf> {
    let path = Path::new(program);
    if program.as_encoded_bytes().contains(&b'/') {
        return is_executable(path).then(|| path.to_path_buf());
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|directory| directory.join(path))
        .find(|candidate| is_executable(candidate))
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

/// 启动器装在哪。缺了（装坏了）也返回该在的位置：起工具时以 `NotFound` 失败，日志里说清楚。
fn launcher() -> PathBuf {
    companion_program("bennu-confine", "BENNU_CONFINE").unwrap_or_else(|missing| {
        static REPORTED: Once = Once::new();
        REPORTED.call_once(
            || tracing::error!(target: "tool_confinement", %missing, "external tools cannot run"),
        );
        PathBuf::from("/usr/lib/bennu/bennu-confine")
    })
}

/// 和主程序一起装的程序（`bennu-confine`、`bennu-decoder`）。先找和本程序同目录的（开发构建
/// `target/<profile>/`），再找同一安装前缀下的 `lib/bennu/<名字>`（`/usr/bin/bennu` →
/// `/usr/lib/bennu/<名字>`），再找上一级目录（`cargo test` 的测试程序在 `target/<profile>/deps/`）。debug
/// 构建先看 `debug_override` 环境变量：测试程序放在单独的 build-dir 里时，由仓库的 `.cargo/config.toml`
/// 指过去。
pub fn companion_program(name: &str, debug_override: &str) -> Result<PathBuf, String> {
    #[cfg(debug_assertions)]
    if let Some(program) = std::env::var_os(debug_override) {
        return Ok(PathBuf::from(program));
    }
    #[cfg(not(debug_assertions))]
    let _ = debug_override;
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let directory = executable
        .parent()
        .ok_or_else(|| "the program has no directory".to_owned())?;
    let mut candidates = vec![directory.join(name)];
    if let Some(prefix) = directory.parent() {
        candidates.push(prefix.join("lib/bennu").join(name));
        candidates.push(prefix.join(name));
    }
    candidates
        .iter()
        .find(|candidate| candidate.is_file())
        .cloned()
        .ok_or_else(|| {
            format!(
                "{name} is missing (looked in {})",
                candidates
                    .iter()
                    .map(|candidate| candidate.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })
}

/// 给工具的文件限制真管用：内核没有 landlock 时工具照常起，写得到哪儿没人拦。
pub fn files_are_restricted() -> bool {
    landlock_abi() >= 1
}

/// 用户选的（2026-11-29）：内核没有 landlock 时工具照常用，只断网、碰不了别的进程；记一次。
fn warn_once_without_file_restriction() {
    static CHECKED: Once = Once::new();
    CHECKED.call_once(|| {
        if !files_are_restricted() {
            tracing::warn!(
                target: "tool_confinement",
                "the kernel has no landlock: external tools run without file restrictions (still offline)"
            );
        }
    });
}

fn landlock_abi() -> i64 {
    const LANDLOCK_CREATE_RULESET_VERSION: libc::c_uint = 1;
    // SAFETY: 空属性、大小 0、只问版本号：内核不建任何东西。
    unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<libc::c_void>(),
            0usize,
            LANDLOCK_CREATE_RULESET_VERSION,
        )
    }
}

#[cfg(test)]
mod tests;

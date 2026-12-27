//! `bennu-confine [--read 路径]... [--write 路径]... [--list 目录]... [--gpu] [--unix-sockets] -- 工具 参数...`
//!
//! 转储限额和多余 fd 的关闭跨 exec 生效。预览工具另加 landlock、seccomp；`file-operation 工具 参数...`
//! （压缩、转换）读写的是用户自己选的，不进预览沙盒。为什么用单独的启动器见 `tool_confinement`。

mod files;
mod private_dirs;
mod syscalls;

use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;

use rustix::process::{setrlimit, Resource, Rlimit};
use tool_confinement::flags;

/// 命令行要的东西。
pub(crate) struct Invocation {
    pub(crate) reads: Vec<PathBuf>,
    pub(crate) writes: Vec<PathBuf>,
    pub(crate) lists: Vec<PathBuf>,
    pub(crate) gpu: bool,
    pub(crate) unix_sockets: bool,
    pub(crate) private_dirs: bool,
    pub(crate) tool: OsString,
    arguments: Vec<OsString>,
}

impl Invocation {
    fn parse(mut arguments: impl Iterator<Item = OsString>) -> Result<Self, String> {
        let mut invocation = Self {
            reads: Vec::new(),
            writes: Vec::new(),
            lists: Vec::new(),
            gpu: false,
            unix_sockets: false,
            private_dirs: false,
            tool: OsString::new(),
            arguments: Vec::new(),
        };
        while let Some(argument) = arguments.next() {
            match argument.to_str() {
                Some(flags::READ) => invocation
                    .reads
                    .push(path_after(&mut arguments, flags::READ)?),
                Some(flags::WRITE) => invocation
                    .writes
                    .push(path_after(&mut arguments, flags::WRITE)?),
                Some(flags::LIST) => invocation
                    .lists
                    .push(path_after(&mut arguments, flags::LIST)?),
                Some(flags::GPU) => invocation.gpu = true,
                Some(flags::UNIX_SOCKETS) => invocation.unix_sockets = true,
                Some(flags::PRIVATE_DIRS) => invocation.private_dirs = true,
                Some(flags::END) => {
                    invocation.tool = arguments.next().ok_or("no tool after --")?;
                    invocation.arguments = arguments.collect();
                    return Ok(invocation);
                }
                _ => return Err(format!("unknown argument {argument:?}")),
            }
        }
        Err("no -- before the tool".to_owned())
    }
}

fn path_after(
    arguments: &mut impl Iterator<Item = OsString>,
    flag: &str,
) -> Result<PathBuf, String> {
    arguments
        .next()
        .map(PathBuf::from)
        .ok_or_else(|| format!("{flag} needs a path"))
}

fn main() {
    if let Err(error) = setrlimit(
        Resource::Core,
        Rlimit {
            current: Some(0),
            maximum: Some(0),
        },
    ) {
        fail(126, &format!("could not limit resources: {error}"));
    }
    // 主程序里没设 CLOEXEC 的 fd（显卡驱动、Wayland 连接这类）不漏给工具：漏进去的 socket 能绕过断网。
    // SAFETY: 只改 fd 标志，不关任何 fd（std 的 exec 失败报告管道还要用）。
    let marked = unsafe {
        libc::syscall(
            libc::SYS_close_range,
            3u32,
            u32::MAX,
            libc::CLOSE_RANGE_CLOEXEC,
        )
    };
    if marked != 0 {
        fail(
            126,
            &format!(
                "could not mark inherited files: {}",
                std::io::Error::last_os_error()
            ),
        );
    }
    let mut arguments = std::env::args_os().skip(1).peekable();
    if arguments.next_if_eq(flags::FILE_OPERATION).is_some() {
        let tool = arguments.next().unwrap_or_else(|| fail(2, "missing tool"));
        exec_tool(tool, arguments);
    }
    let invocation = match Invocation::parse(arguments) {
        Ok(invocation) => invocation,
        Err(error) => fail(2, &format!("{error} (bennu-confine is started by Bennu)")),
    };
    // 自己的 /tmp、运行目录要在 landlock 之前进：规则按挂好以后看到的样子建。系统不让建用户命名空间时不起工具，
    // 见 `tool_confinement::exit::PRIVATE_DIRS_REFUSED`。
    let tmp = if invocation.private_dirs {
        let readable: Vec<PathBuf> = invocation
            .reads
            .iter()
            .cloned()
            .chain(std::iter::once(PathBuf::from(&invocation.tool)))
            .collect();
        match private_dirs::enter(&readable, &invocation.writes) {
            Ok(hidden) => files::TmpAccess::Private(hidden),
            Err(private_dirs::PrivateDirsError::NamespacesRefused(error)) => fail(
                tool_confinement::exit::PRIVATE_DIRS_REFUSED,
                &format!("this system refuses user namespaces, so the tool gets no private /tmp and is not started: {error}"),
            ),
            Err(private_dirs::PrivateDirsError::Setup(error)) => {
                fail(126, &format!("could not set up the private /tmp: {error}"))
            }
        }
    } else {
        files::TmpAccess::None
    };
    // 内核没有 landlock 时什么也不做（用户选的「照常用，只断网」，主程序记日志）；真出错就不起工具。
    if let Err(error) = files::restrict(&invocation, tmp) {
        fail(126, &format!("could not restrict file access: {error}"));
    }
    if let Err(error) = syscalls::restrict(&invocation) {
        fail(
            126,
            &format!("could not install the system call filter: {error}"),
        );
    }
    exec_tool(invocation.tool, invocation.arguments);
}

fn exec_tool(tool: OsString, arguments: impl IntoIterator<Item = OsString>) -> ! {
    let error = std::process::Command::new(&tool).args(arguments).exec();
    let code = if error.kind() == std::io::ErrorKind::NotFound {
        127
    } else {
        126
    };
    fail(code, &format!("could not start {tool:?}: {error}"));
}

fn fail(code: i32, message: &str) -> ! {
    eprintln!("bennu-confine: {message}");
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(arguments: &[&str]) -> Result<Invocation, String> {
        Invocation::parse(arguments.iter().map(OsString::from))
    }

    #[test]
    fn flags_come_before_the_tool_and_everything_after_goes_to_it() {
        let invocation = parse(&[
            "--read",
            "/a",
            "--write",
            "/b",
            "--gpu",
            "--",
            "/bin/tool",
            "--read",
            "x",
        ])
        .unwrap();
        assert_eq!(invocation.reads, [PathBuf::from("/a")]);
        assert_eq!(invocation.writes, [PathBuf::from("/b")]);
        assert!(invocation.gpu && !invocation.unix_sockets);
        assert_eq!(invocation.tool, "/bin/tool");
        assert_eq!(invocation.arguments, ["--read", "x"].map(OsString::from));
    }

    #[test]
    fn malformed_command_lines_are_refused() {
        assert!(parse(&["/bin/tool"]).is_err());
        assert!(parse(&["--read"]).is_err());
        assert!(parse(&["--read", "/a"]).is_err());
        assert!(parse(&["--"]).is_err());
    }
}

//! 自己的 /tmp 和运行目录：工具看到的 /tmp、`/run/user/<uid>` 是只有它自己用的空内存盘，真正的看不到也
//! 动不了。给 LibreOffice 用：它的单实例管道写死建在 /tmp（不认 TMPDIR，没有开关），它又是唯一能建 unix socket
//! 的工具——内核的 landlock 管不了「按路径连 socket」，真正的这两处放着会话里的各种 socket（gpg-agent、
//! ssh-agent、D-Bus、Wayland），藏起来它就连不上。做法和 bubblewrap 一样：新的用户命名空间（只映射自己）加挂载
//! 命名空间，挂上 tmpfs，再把交给它的、本来就在这两处下面的路径（工作区、要读的文档）按原路径绑回去。在
//! landlock 之前做：规则按挂好以后看到的样子建。

use std::ffi::CString;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

pub(crate) enum PrivateDirsError {
    /// 系统不让建用户命名空间（在试探的子进程里失败）：启动器自己什么都没动，调用方退一步。
    NamespacesRefused(io::Error),
    /// 启动器自己进命名空间以后出的错：身份、/tmp、运行目录可能已经换了一半，在这样的视图里不能起工具。
    Setup(io::Error),
}

/// 进到自己的 /tmp、运行目录里，返回换掉了的目录（landlock 给它们读写：那只是它自己的内存盘）。
/// `readable`、`writable` 是工具要用的路径：在换掉的目录下面的绑回原处，只读的绑成只读（整个可写，不绑成
/// 只读就能借它改到要读的文档）。
pub(crate) fn enter(
    readable: &[PathBuf],
    writable: &[PathBuf],
) -> Result<Vec<PathBuf>, PrivateDirsError> {
    // SAFETY: 只读本进程的用户、组号。
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    let mut hidden = vec![PathBuf::from("/tmp")];
    hidden.extend(
        [
            Some(PathBuf::from(format!("/run/user/{uid}"))),
            std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from),
        ]
        .into_iter()
        .flatten()
        .filter_map(|directory| fs::canonicalize(directory).ok())
        .filter(|directory| directory.is_dir()),
    );
    hidden.dedup();
    let kept: Vec<(PathBuf, Binding)> = readable
        .iter()
        .map(|path| (path, Binding::ReadOnly))
        .chain(writable.iter().map(|path| (path, Binding::Writable)))
        .filter_map(|(path, binding)| Some((fs::canonicalize(path).ok()?, binding)))
        .filter(|(path, _)| hidden.iter().any(|directory| path.starts_with(directory)))
        .collect();
    namespaces_allowed(uid, gid).map_err(PrivateDirsError::NamespacesRefused)?;
    enter_namespaces(uid, gid).map_err(PrivateDirsError::Setup)?;
    replace_directories(&hidden, kept).map_err(PrivateDirsError::Setup)?;
    Ok(hidden)
}

/// 先在一个马上退出的子进程里走一遍 `enter_namespaces`。有的系统 `unshare` 直接失败；有的让建，进去以后却什么
/// 权限都不给（写映射时失败），这时进程已经在一个没映射的用户命名空间里、退不回来，在里面起的工具连自己的用户号
/// 都认不出。在子进程里试，失败时启动器自己还是原样。只有 LibreOffice 走这里，多一次小进程 fork 不显眼。
fn namespaces_allowed(uid: libc::uid_t, gid: libc::gid_t) -> io::Result<()> {
    // SAFETY: 启动器是单线程的；子进程只走 `enter_namespaces` 就 `_exit`，不回到调用方。
    match unsafe { libc::fork() } {
        -1 => Err(io::Error::last_os_error()),
        0 => {
            let code = match enter_namespaces(uid, gid) {
                Ok(()) => 0,
                Err(error) => error.raw_os_error().unwrap_or(libc::EINVAL),
            };
            // SAFETY: 不跑析构、不刷标准输出的缓冲：那是父进程的，不能写两遍。
            unsafe { libc::_exit(code) }
        }
        child => {
            let mut status = 0;
            // SAFETY: `child` 是刚 fork 出来、还没被等过的子进程。
            if unsafe { libc::waitpid(child, &mut status, 0) } != child {
                return Err(io::Error::last_os_error());
            }
            match (libc::WIFEXITED(status), libc::WEXITSTATUS(status)) {
                (true, 0) => Ok(()),
                (true, code) => Err(io::Error::from_raw_os_error(code)),
                (false, _) => Err(io::Error::other("the namespace probe was killed")),
            }
        }
    }
}

fn enter_namespaces(uid: libc::uid_t, gid: libc::gid_t) -> io::Result<()> {
    // SAFETY: 单线程的启动器里调；只影响这个进程（和之后 exec 成的工具）。
    if unsafe { libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNS) } != 0 {
        return Err(io::Error::last_os_error());
    }
    fs::write("/proc/self/setgroups", "deny")?;
    fs::write("/proc/self/uid_map", format!("{uid} {uid} 1"))?;
    fs::write("/proc/self/gid_map", format!("{gid} {gid} 1"))?;
    // 不让挂载传回外面的命名空间。
    mount(
        None,
        Path::new("/"),
        None,
        libc::MS_REC | libc::MS_PRIVATE,
        None,
    )
}

fn replace_directories(hidden: &[PathBuf], kept: Vec<(PathBuf, Binding)>) -> io::Result<()> {
    // 挂上 tmpfs 以后按路径就找不到原来的了：先拿住。得在新的命名空间里打开：绑定挂载不收别的命名空间里的源。
    let kept: Vec<(PathBuf, File, Binding)> = kept
        .into_iter()
        .map(|(path, binding)| {
            let handle = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_PATH)
                .open(&path)?;
            Ok((path, handle, binding))
        })
        .collect::<io::Result<_>>()?;
    for directory in hidden {
        mount(
            Some(Path::new("tmpfs")),
            directory,
            Some("tmpfs"),
            libc::MS_NOSUID | libc::MS_NODEV,
            Some("mode=1777,size=64m"),
        )?;
    }
    for (path, handle, binding) in kept {
        if handle.metadata()?.is_dir() {
            fs::create_dir_all(&path)?;
        } else {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            File::create(&path)?;
        }
        let source = PathBuf::from(format!("/proc/self/fd/{}", handle.as_raw_fd()));
        mount(Some(&source), &path, None, libc::MS_BIND | libc::MS_REC, None)?;
        if binding == Binding::ReadOnly {
            mount(
                None,
                &path,
                None,
                libc::MS_REMOUNT | libc::MS_BIND | libc::MS_RDONLY | locked_flags(&path)?,
                None,
            )?;
        }
    }
    Ok(())
}

/// 绑定带过来的 nosuid、nodev、noexec 在这个用户命名空间里被内核锁住：重挂不带上就是要去掉，内核回 EPERM。
/// 系统的 /tmp、运行目录一般都是 nosuid、nodev。atime 类的不用管：重挂时不给就保留原样。
fn locked_flags(path: &Path) -> io::Result<libc::c_ulong> {
    let path = c_path(path)?;
    let mut status = MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: 路径活到调用结束；返回 0 时内核填满了 `status`。
    let mounted = unsafe {
        if libc::statvfs(path.as_ptr(), status.as_mut_ptr()) != 0 {
            return Err(io::Error::last_os_error());
        }
        status.assume_init().f_flag
    };
    Ok([
        (libc::ST_NOSUID, libc::MS_NOSUID),
        (libc::ST_NODEV, libc::MS_NODEV),
        (libc::ST_NOEXEC, libc::MS_NOEXEC),
    ]
    .into_iter()
    .filter(|(mounted_flag, _)| mounted & mounted_flag != 0)
    .fold(0, |flags, (_, mount_flag)| flags | mount_flag))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Binding {
    ReadOnly,
    Writable,
}

fn mount(
    source: Option<&Path>,
    target: &Path,
    kind: Option<&str>,
    flags: libc::c_ulong,
    data: Option<&str>,
) -> io::Result<()> {
    let c_text = |text: &str| CString::new(text).map_err(io::Error::other);
    let source = source.map(c_path).transpose()?;
    let target = c_path(target)?;
    let kind = kind.map(c_text).transpose()?;
    let data = data.map(c_text).transpose()?;
    let pointer =
        |text: &Option<CString>| text.as_ref().map_or(std::ptr::null(), |text| text.as_ptr());
    // SAFETY: 字符串都活到这次调用结束；`data` 是 tmpfs 认的文本选项。
    let result = unsafe {
        libc::mount(
            pointer(&source),
            target.as_ptr(),
            pointer(&kind),
            flags,
            pointer(&data).cast(),
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn c_path(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other)
}

//! 进程启动后、碰任何文件内容之前把自己锁死。锁死以后能做的只有：读写主程序交来的 fd、在自己的内存里
//! 算、建封死的 memfd 交回去、开线程。打不开文件、建不了 socket、起不了程序、发不了信号、映射不了可执行
//! 内存。为什么是这几样、为什么这样排序，见 `.trellis/spec/guides/decoder-sandbox-guide.md`。

use std::collections::BTreeMap;

use rustix::process::{Resource, Rlimit};
use seccompiler::{
    BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
    SeccompRule, TargetArch,
};

/// 一张图按 `image::Limits` 默认最多 512 MiB，再留出解码器自己的表和输出那份。只算私有可写映射，
/// 源文件的只读映射不算。
const DATA_LIMIT_BYTES: u64 = 1 << 30;
/// 同时开着的 fd：socket、stderr、源文件、切块文件、字体、几个还没交出去的 memfd。
const OPEN_FILES_LIMIT: u64 = 32;
/// 只有切块文件会被写；1.08 亿像素两级切块约 540 MB。
const WRITTEN_FILE_LIMIT_BYTES: u64 = 1 << 30;

/// glibc 的 `pthread_create` 调 `clone` 时的那组标志（`clone3` 被拒后它退回 `clone`）。只放这一组：
/// 能开线程，开不了新进程、新命名空间。
const THREAD_CLONE_FLAGS: u64 = (libc::CLONE_VM
    | libc::CLONE_FS
    | libc::CLONE_FILES
    | libc::CLONE_SIGHAND
    | libc::CLONE_THREAD
    | libc::CLONE_SYSVSEM
    | libc::CLONE_SETTLS
    | libc::CLONE_PARENT_SETTID
    | libc::CLONE_CHILD_CLEARTID) as u64;

#[derive(Debug, thiserror::Error)]
pub enum LockdownError {
    #[error("could not close inherited files: {0}")]
    CloseFiles(std::io::Error),
    #[error("could not limit resources: {0}")]
    Limits(rustix::io::Errno),
    #[error("could not set up the file system restriction: {0}")]
    Landlock(#[from] landlock::RulesetError),
    #[error("could not build the system call filter: {0}")]
    BuildFilter(#[from] seccompiler::BackendError),
    #[error("could not install the system call filter: {0}")]
    InstallFilter(#[from] seccompiler::Error),
}

/// 文件系统限制有没有生效（老内核没有 landlock）。系统调用过滤一定生效，否则 `lock_down` 返回错误。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileSystemRestriction {
    Enforced,
    Partial,
    Unavailable,
}

/// 只留下 0、1、2 和 `keep_through` 及以下的 fd，其余关掉；然后依次限资源、landlock、seccomp。
/// 任何一步失败都不能带着权限继续跑：调用方收到错误就退出。
pub fn lock_down(keep_through: u32) -> Result<FileSystemRestriction, LockdownError> {
    close_inherited_files(keep_through)?;
    limit_resources()?;
    let file_system = restrict_file_system()?;
    install_syscall_filter()?;
    Ok(file_system)
}

fn close_inherited_files(keep_through: u32) -> Result<(), LockdownError> {
    // SAFETY: 关的是本进程自己还没用过的 fd（启动后第一件事）；之后没有任何代码持有它们。
    let result = unsafe { libc::syscall(libc::SYS_close_range, keep_through + 1, u32::MAX, 0) };
    if result == 0 {
        Ok(())
    } else {
        Err(LockdownError::CloseFiles(std::io::Error::last_os_error()))
    }
}

fn limit_resources() -> Result<(), LockdownError> {
    for (resource, limit) in [
        (Resource::Core, 0),
        (Resource::Data, DATA_LIMIT_BYTES),
        (Resource::Nofile, OPEN_FILES_LIMIT),
        (Resource::Fsize, WRITTEN_FILE_LIMIT_BYTES),
    ] {
        rustix::process::setrlimit(
            resource,
            Rlimit {
                current: Some(limit),
                maximum: Some(limit),
            },
        )
        .map_err(LockdownError::Limits)?;
    }
    Ok(())
}

/// 管住所有文件系统操作、TCP、抽象 unix socket 和信号，又一条放行规则都不加：任何路径都打不开。
/// seccomp 已经挡住了打开文件，这一层防的是它漏掉的路径操作（比如带路径的 stat 之外的新系统调用）。
fn restrict_file_system() -> Result<FileSystemRestriction, LockdownError> {
    use landlock::{Access, AccessFs, AccessNet, Ruleset, RulesetAttr, RulesetStatus, Scope, ABI};

    let status = Ruleset::default()
        .handle_access(AccessFs::from_all(ABI::V6))?
        .handle_access(AccessNet::from_all(ABI::V6))?
        .scope(Scope::from_all(ABI::V6))?
        .create()?
        .restrict_self()?;
    Ok(match status.ruleset {
        RulesetStatus::FullyEnforced => FileSystemRestriction::Enforced,
        RulesetStatus::PartiallyEnforced => FileSystemRestriction::Partial,
        RulesetStatus::NotEnforced => FileSystemRestriction::Unavailable,
    })
}

fn install_syscall_filter() -> Result<(), LockdownError> {
    let arch: TargetArch = std::env::consts::ARCH.try_into()?;
    // 三个过滤器叠在一起，内核取最严的结果：要优雅失败的几个先返回错误码，其余按允许表，不在表里的杀掉。
    let refused: BpfProgram = SeccompFilter::new(
        refused_syscalls(),
        SeccompAction::Allow,
        SeccompAction::Errno(libc::EACCES as u32),
        arch,
    )?
    .try_into()?;
    let not_implemented: BpfProgram = SeccompFilter::new(
        BTreeMap::from([(libc::SYS_clone3, Vec::new())]),
        SeccompAction::Allow,
        SeccompAction::Errno(libc::ENOSYS as u32),
        arch,
    )?
    .try_into()?;
    let allowed: BpfProgram = SeccompFilter::new(
        allowed_syscalls()?,
        mismatch_action(),
        SeccompAction::Allow,
        arch,
    )?
    .try_into()?;
    // 允许表最后装：装过滤器本身要 `prctl` 和 `seccomp`，允许表装上以后这两个就再也调不了。
    seccompiler::apply_filter(&refused)?;
    seccompiler::apply_filter(&not_implemented)?;
    seccompiler::apply_filter(&allowed)?;
    Ok(())
}

#[cfg(not(feature = "lockdown-trace"))]
fn mismatch_action() -> SeccompAction {
    SeccompAction::KillProcess
}

/// 开发时找允许表漏了什么：不杀，发 SIGSYS，由 `trace` 打出系统调用号再退出。
#[cfg(feature = "lockdown-trace")]
fn mismatch_action() -> SeccompAction {
    trace::install_sigsys_reporter();
    SeccompAction::Trap
}

/// 这些会被正常代码调到（SVG 里的外部图片、SQLite 找 `-journal`、标准库查 cgroup 的 CPU 配额），
/// 返回 `EACCES` 让它们走失败分支；放行是因为下一层允许表也放行了它们，最终结果是这个错误码。
fn refused_syscalls() -> BTreeMap<i64, Vec<SeccompRule>> {
    let mut rules = BTreeMap::new();
    for syscall in [
        libc::SYS_openat,
        libc::SYS_openat2,
        libc::SYS_socket,
        libc::SYS_socketpair,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_open,
    ] {
        rules.insert(syscall, Vec::new());
    }
    rules
}

fn allowed_syscalls() -> Result<BTreeMap<i64, Vec<SeccompRule>>, seccompiler::BackendError> {
    let mut rules: BTreeMap<i64, Vec<SeccompRule>> = BTreeMap::new();
    let mut allow = |syscall: i64| {
        rules.insert(syscall, Vec::new());
    };
    for syscall in [
        // 只对已有的 fd：源文件是只读打开的，写不进去。
        libc::SYS_read,
        libc::SYS_readv,
        libc::SYS_pread64,
        libc::SYS_write,
        libc::SYS_writev,
        libc::SYS_pwrite64,
        libc::SYS_lseek,
        libc::SYS_close,
        libc::SYS_recvmsg,
        libc::SYS_sendmsg,
        libc::SYS_fstat,
        libc::SYS_munmap,
        libc::SYS_mremap,
        libc::SYS_madvise,
        libc::SYS_brk,
        libc::SYS_futex,
        libc::SYS_sched_yield,
        libc::SYS_sched_getaffinity,
        libc::SYS_getrandom,
        libc::SYS_clock_gettime,
        libc::SYS_clock_nanosleep,
        libc::SYS_nanosleep,
        libc::SYS_gettid,
        libc::SYS_getpid,
        libc::SYS_set_robust_list,
        libc::SYS_rseq,
        libc::SYS_rt_sigaction,
        libc::SYS_rt_sigprocmask,
        libc::SYS_rt_sigreturn,
        libc::SYS_sigaltstack,
        libc::SYS_restart_syscall,
        libc::SYS_exit,
        libc::SYS_exit_group,
        // 下一层过滤器把它们变成 EACCES / ENOSYS。
        libc::SYS_openat,
        libc::SYS_openat2,
        libc::SYS_socket,
        libc::SYS_socketpair,
        libc::SYS_clone3,
        #[cfg(target_arch = "x86_64")]
        libc::SYS_open,
    ] {
        allow(syscall);
    }

    let arg = |index: u8, operator: SeccompCmpOp, value: u64| {
        SeccompCondition::new(index, SeccompCmpArgLen::Qword, operator, value)
    };
    let dword = |index: u8, operator: SeccompCmpOp, value: u64| {
        SeccompCondition::new(index, SeccompCmpArgLen::Dword, operator, value)
    };
    let not_executable = |index: u8| -> Result<Vec<SeccompRule>, seccompiler::BackendError> {
        Ok(vec![SeccompRule::new(vec![dword(
            index,
            SeccompCmpOp::MaskedEq(libc::PROT_EXEC as u64),
            0,
        )?])?])
    };
    rules.insert(libc::SYS_mmap, not_executable(2)?);
    rules.insert(libc::SYS_mprotect, not_executable(2)?);
    rules.insert(
        libc::SYS_clone,
        vec![SeccompRule::new(vec![arg(
            0,
            SeccompCmpOp::Eq,
            THREAD_CLONE_FLAGS,
        )?])?],
    );
    // 标准库和 glibc 的 fstat 都是带 AT_EMPTY_PATH 的 newfstatat / statx。带路径的 stat 比不了字符串，
    // 只能放过元数据（见规范「剩余风险」）；内容照样读不到。
    let empty_path = libc::AT_EMPTY_PATH as u64;
    rules.insert(
        libc::SYS_newfstatat,
        vec![SeccompRule::new(vec![dword(
            3,
            SeccompCmpOp::MaskedEq(empty_path),
            empty_path,
        )?])?],
    );
    rules.insert(
        libc::SYS_statx,
        vec![SeccompRule::new(vec![dword(
            2,
            SeccompCmpOp::MaskedEq(empty_path),
            empty_path,
        )?])?],
    );
    rules.insert(
        libc::SYS_memfd_create,
        vec![SeccompRule::new(vec![dword(
            1,
            SeccompCmpOp::Eq,
            u64::from(libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING),
        )?])?],
    );
    rules.insert(
        libc::SYS_fcntl,
        [
            libc::F_GETFD,
            libc::F_SETFD,
            libc::F_GETFL,
            libc::F_DUPFD_CLOEXEC,
            libc::F_ADD_SEALS,
            libc::F_GET_SEALS,
        ]
        .into_iter()
        .map(|command| SeccompRule::new(vec![dword(1, SeccompCmpOp::Eq, command as u64)?]))
        .collect::<Result<_, _>>()?,
    );
    rules.insert(
        libc::SYS_prctl,
        vec![SeccompRule::new(vec![dword(
            0,
            SeccompCmpOp::Eq,
            libc::PR_SET_NAME as u64,
        )?])?],
    );
    Ok(rules)
}

#[cfg(feature = "lockdown-trace")]
mod trace {
    /// SIGSYS 处理函数：只用异步信号安全的 `write` / `_exit`，把被拦的系统调用号和第一个参数打到 stderr
    /// （`prctl`、`fcntl` 这类同一个调用号按参数放行的，要看参数才知道漏了哪个）。
    pub(super) fn install_sigsys_reporter() {
        extern "C" fn report(
            _: libc::c_int,
            info: *mut libc::siginfo_t,
            context: *mut libc::c_void,
        ) {
            // SAFETY: 内核给的 siginfo；SIGSYS 的 `_sigsys._syscall` 在联合体开头偏移 8 字节处
            // （`_call_addr` 之后），glibc 没有给它访问函数。
            let syscall = unsafe {
                let base = info.cast::<u8>().add(16);
                std::ptr::read_unaligned(base.add(8).cast::<libc::c_int>())
            };
            // SAFETY: SA_SIGINFO 处理函数的第三个参数是被打断时的 ucontext。
            let first_argument = unsafe {
                (*context.cast::<libc::ucontext_t>()).uc_mcontext.gregs[libc::REG_RDI as usize]
            };
            let mut text = [b' '; 64];
            let mut length = 0;
            for part in [&b"blocked syscall "[..]] {
                text[..part.len()].copy_from_slice(part);
                length = part.len();
            }
            length = write_decimal(&mut text, length, syscall.unsigned_abs().into());
            text[length..length + 6].copy_from_slice(b" arg0 ");
            length = write_decimal(&mut text, length + 6, first_argument as u64);
            text[length] = b'\n';
            // SAFETY: 写的是本函数栈上的缓冲区。
            unsafe {
                libc::write(2, text.as_ptr().cast(), length + 1);
                libc::_exit(101);
            }
        }
        // SAFETY: 处理函数只调异步信号安全的函数。
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = report as usize;
            action.sa_flags = libc::SA_SIGINFO;
            libc::sigaction(libc::SIGSYS, &action, std::ptr::null_mut());
        }
    }

    /// 把 `value` 的十进制写到 `text[at..]`，返回写完的位置。
    fn write_decimal(text: &mut [u8; 64], at: usize, value: u64) -> usize {
        let mut digits = [0u8; 20];
        let mut count = 0;
        let mut rest = value;
        loop {
            digits[count] = b'0' + (rest % 10) as u8;
            count += 1;
            rest /= 10;
            if rest == 0 {
                break;
            }
        }
        for index in 0..count {
            text[at + index] = digits[count - 1 - index];
        }
        at + count
    }
}

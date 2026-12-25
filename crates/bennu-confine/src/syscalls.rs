//! seccomp：工具的系统调用五花八门，这里不用允许表，只把越界要用的那些变成 `ENOSYS`（不杀：工具碰到
//! 失败分支照常报错退出；`clone3` 必须是 `ENOSYS`，glibc 才退回能看到标志的 `clone`，其余统一用它）。
//! 拒的是：建 socket（只给要的工具留本机 unix socket，见 `LocalSockets`）、调试和读写别的进程的内存、io_uring（能不经
//! `socket` 建连接）、命名空间（扩大内核攻击面）、密钥环、bpf、性能计数器、userfaultfd、挂载、往终端塞字符。
//!
//! 手写一个过滤器而不用 seccompiler：拒绝表要连「不是 x86_64 的调用入口（`int 0x80`）」和 x32 调用号一起拒，
//! 不然绕得过去，seccompiler 表达不了；它也只能一个过滤器一种错误码，两个过滤器内核各编译一遍（实测每个
//! 60 多微秒，每起一次工具都要付）。

use crate::Invocation;

/// 这些一律拒。
const REFUSED: [i64; 31] = [
    libc::SYS_clone3,
    libc::SYS_ptrace,
    libc::SYS_process_vm_readv,
    libc::SYS_process_vm_writev,
    libc::SYS_io_uring_setup,
    libc::SYS_io_uring_enter,
    libc::SYS_io_uring_register,
    libc::SYS_unshare,
    libc::SYS_setns,
    libc::SYS_keyctl,
    libc::SYS_add_key,
    libc::SYS_request_key,
    libc::SYS_bpf,
    libc::SYS_perf_event_open,
    libc::SYS_userfaultfd,
    libc::SYS_mount,
    libc::SYS_umount2,
    libc::SYS_pivot_root,
    libc::SYS_chroot,
    libc::SYS_move_mount,
    libc::SYS_open_tree,
    libc::SYS_fsopen,
    libc::SYS_fsmount,
    libc::SYS_fspick,
    libc::SYS_mount_setattr,
    libc::SYS_kexec_load,
    libc::SYS_kexec_file_load,
    libc::SYS_init_module,
    libc::SYS_finit_module,
    libc::SYS_delete_module,
    libc::SYS_open_by_handle_at,
];

/// 建新命名空间的 `clone` 标志（都在低 32 位）。
const NAMESPACE_FLAGS: u32 = (libc::CLONE_NEWNS
    | libc::CLONE_NEWUTS
    | libc::CLONE_NEWIPC
    | libc::CLONE_NEWUSER
    | libc::CLONE_NEWPID
    | libc::CLONE_NEWNET
    | libc::CLONE_NEWCGROUP) as u32;
/// 往终端输入队列里塞字符（`TIOCSTI`）、读终端屏幕（`TIOCLINUX`）。
const TERMINAL_INJECTION: [u32; 2] = [0x5412, 0x541C];

const AUDIT_ARCH_X86_64: u32 = 0xC000_003E;
/// x32 调用号带这一位；`-1`（调试器跳过调用）也落在这一段。
const X32_SYSCALL_BIT: u32 = 0x4000_0000;
/// `struct seccomp_data` 里的位置：调用号、架构、参数（低 32 位在前）。
const NR: u32 = 0;
const ARCH: u32 = 4;
const fn argument(index: u32) -> u32 {
    16 + 8 * index
}
const REFUSE: u32 = libc::SECCOMP_RET_ERRNO | libc::ENOSYS as u32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Next,
    Refuse,
    Allow,
    Sockets,
    Clone,
    Ioctl,
}

enum Instruction {
    Load(u32),
    Return(u32),
    Jump {
        operation: u32,
        value: u32,
        yes: Target,
        no: Target,
    },
    Label(Target),
}

/// 工具能拿本机 unix socket 做什么。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LocalSockets {
    Refused,
    /// 能建、能等人来连，不能去连别人，也不能往别人那里发数据报（会话里的 D-Bus、ssh-agent 都在运行目录里）：
    /// CUDA 初始化时要开一个监听的，不让建它就整个起不来，N 卡解码、编码都悄悄退回 CPU。
    Listening,
    Connecting,
}

impl LocalSockets {
    fn needed_by(invocation: &Invocation) -> Self {
        if invocation.unix_sockets {
            Self::Connecting
        } else if invocation.gpu {
            Self::Listening
        } else {
            Self::Refused
        }
    }
}

pub(crate) fn restrict(invocation: &Invocation) -> std::io::Result<()> {
    let mut program = program(LocalSockets::needed_by(invocation));
    let filter = libc::sock_fprog {
        len: program.len() as u16,
        filter: program.as_mut_ptr(),
    };
    // SAFETY: 设 no_new_privs 是装过滤器的前提（landlock 已经设过，再设一次无害）；`filter` 指向上面活着的
    // 程序，内核装的时候复制一份。
    unsafe {
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
            || libc::syscall(libc::SYS_seccomp, libc::SECCOMP_SET_MODE_FILTER, 0, &filter) != 0
        {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

fn program(local_sockets: LocalSockets) -> Vec<libc::sock_filter> {
    use Instruction::*;
    use Target::*;
    let equal = |value: u32, yes: Target, no: Target| Jump {
        operation: libc::BPF_JEQ,
        value,
        yes,
        no,
    };
    let mut code = vec![
        Load(ARCH),
        equal(AUDIT_ARCH_X86_64, Next, Refuse),
        Load(NR),
        Jump {
            operation: libc::BPF_JGE,
            value: X32_SYSCALL_BIT,
            yes: Refuse,
            no: Next,
        },
    ];
    code.extend(REFUSED.map(|syscall| equal(syscall as u32, Refuse, Next)));
    if local_sockets == LocalSockets::Listening {
        code.push(equal(libc::SYS_connect as u32, Refuse, Next));
    }
    code.extend([
        equal(libc::SYS_socket as u32, Sockets, Next),
        equal(libc::SYS_clone as u32, Clone, Next),
        equal(libc::SYS_ioctl as u32, Ioctl, Next),
        Return(libc::SECCOMP_RET_ALLOW),
        Label(Sockets),
    ]);
    match local_sockets {
        LocalSockets::Refused => code.push(Return(REFUSE)),
        LocalSockets::Listening => code.extend([
            Load(argument(0)),
            equal(libc::AF_UNIX as u32, Next, Refuse),
            // 数据报和原始的（2、3）都带这一位，流式的（1、5）不带。
            Load(argument(1)),
            Jump {
                operation: libc::BPF_JSET,
                value: libc::SOCK_DGRAM as u32,
                yes: Refuse,
                no: Allow,
            },
        ]),
        LocalSockets::Connecting => code.extend([
            Load(argument(0)),
            equal(libc::AF_UNIX as u32, Allow, Refuse),
        ]),
    }
    code.extend([
        Label(Clone),
        Load(argument(0)),
        Jump {
            operation: libc::BPF_JSET,
            value: NAMESPACE_FLAGS,
            yes: Refuse,
            no: Allow,
        },
        Label(Ioctl),
        Load(argument(1)),
        equal(TERMINAL_INJECTION[0], Refuse, Next),
        equal(TERMINAL_INJECTION[1], Refuse, Allow),
        Label(Refuse),
        Return(REFUSE),
        Label(Allow),
        Return(libc::SECCOMP_RET_ALLOW),
    ]);
    assemble(&code)
}

/// 标签换成相对跳转距离（经典 BPF 只能往前跳，最远 255 条）。
fn assemble(code: &[Instruction]) -> Vec<libc::sock_filter> {
    let mut positions = Vec::new();
    let mut position = 0usize;
    for instruction in code {
        match instruction {
            Instruction::Label(target) => positions.push((*target, position)),
            _ => position += 1,
        }
    }
    let offset = |from: usize, target: Target| -> u8 {
        if target == Target::Next {
            return 0;
        }
        let (_, to) = positions
            .iter()
            .find(|(label, _)| *label == target)
            .expect("every jump target has a label");
        u8::try_from(to - from - 1).expect("jumps stay within 255 instructions")
    };
    let statement = |code: u32, k: u32| libc::sock_filter {
        code: code as u16,
        jt: 0,
        jf: 0,
        k,
    };
    let mut program = Vec::new();
    for instruction in code {
        let at = program.len();
        program.push(match *instruction {
            Instruction::Load(offset) => {
                statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, offset)
            }
            Instruction::Return(action) => statement(libc::BPF_RET | libc::BPF_K, action),
            Instruction::Jump {
                operation,
                value,
                yes,
                no,
            } => libc::sock_filter {
                code: (libc::BPF_JMP | operation | libc::BPF_K) as u16,
                jt: offset(at, yes),
                jf: offset(at, no),
                k: value,
            },
            Instruction::Label(_) => continue,
        });
    }
    program
}

#[cfg(test)]
#[path = "syscalls_tests.rs"]
mod tests;

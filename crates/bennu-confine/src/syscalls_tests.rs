use super::*;

/// 只认这个过滤器用到的几条指令的解释器：在用户态把程序跑一遍，看每种调用的结果。
fn run(program: &[libc::sock_filter], arch: u32, nr: u32, arguments: [u64; 6]) -> u32 {
    let mut data = [0u8; 64];
    data[0..4].copy_from_slice(&nr.to_ne_bytes());
    data[4..8].copy_from_slice(&arch.to_ne_bytes());
    for (index, value) in arguments.iter().enumerate() {
        data[16 + 8 * index..24 + 8 * index].copy_from_slice(&value.to_ne_bytes());
    }
    let mut accumulator = 0u32;
    let mut pc = 0usize;
    loop {
        let instruction = program[pc];
        pc += 1;
        let code = u32::from(instruction.code);
        if code == libc::BPF_LD | libc::BPF_W | libc::BPF_ABS {
            let at = instruction.k as usize;
            accumulator = u32::from_ne_bytes(data[at..at + 4].try_into().unwrap());
        } else if code == libc::BPF_RET | libc::BPF_K {
            return instruction.k;
        } else {
            let taken = match code & !(libc::BPF_JMP | libc::BPF_K) {
                operation if operation == libc::BPF_JEQ => accumulator == instruction.k,
                operation if operation == libc::BPF_JGE => accumulator >= instruction.k,
                operation if operation == libc::BPF_JSET => accumulator & instruction.k != 0,
                other => panic!("unexpected instruction {other:#x}"),
            };
            pc += usize::from(if taken {
                instruction.jt
            } else {
                instruction.jf
            });
        }
    }
}

fn decide(local_sockets: LocalSockets, nr: i64, arguments: [u64; 6]) -> u32 {
    run(
        &program(local_sockets),
        AUDIT_ARCH_X86_64,
        nr as u32,
        arguments,
    )
}

const ALLOW: u32 = libc::SECCOMP_RET_ALLOW;

#[test]
fn ordinary_calls_pass_and_listed_ones_are_refused() {
    for syscall in [
        libc::SYS_read,
        libc::SYS_openat,
        libc::SYS_execve,
        libc::SYS_mmap,
        libc::SYS_kill,
    ] {
        assert_eq!(
            decide(LocalSockets::Refused, syscall, [0; 6]),
            ALLOW,
            "{syscall}"
        );
    }
    for syscall in REFUSED {
        assert_eq!(
            decide(LocalSockets::Refused, syscall, [0; 6]),
            REFUSE,
            "{syscall}"
        );
    }
}

#[test]
fn sockets_are_refused_except_local_ones_when_asked_for() {
    let socket = |local_sockets, family: i32| {
        let stream = (libc::SOCK_STREAM | libc::SOCK_CLOEXEC) as u64;
        let arguments = [family as u64, stream, 0, 0, 0, 0];
        decide(local_sockets, libc::SYS_socket, arguments)
    };
    assert_eq!(socket(LocalSockets::Refused, libc::AF_UNIX), REFUSE);
    assert_eq!(socket(LocalSockets::Listening, libc::AF_UNIX), ALLOW);
    assert_eq!(socket(LocalSockets::Connecting, libc::AF_UNIX), ALLOW);
    for local_sockets in [
        LocalSockets::Refused,
        LocalSockets::Listening,
        LocalSockets::Connecting,
    ] {
        for family in [
            libc::AF_INET,
            libc::AF_INET6,
            libc::AF_NETLINK,
            libc::AF_PACKET,
        ] {
            assert_eq!(socket(local_sockets, family), REFUSE, "{family}");
        }
    }
}

/// 只给监听的：连不出去，也建不了不用连就能发给别人的数据报 socket。
#[test]
fn a_listening_socket_reaches_nobody() {
    let connect = |local_sockets| decide(local_sockets, libc::SYS_connect, [3, 0, 0, 0, 0, 0]);
    assert_eq!(connect(LocalSockets::Listening), REFUSE);
    assert_eq!(connect(LocalSockets::Connecting), ALLOW);
    for kind in [libc::SOCK_DGRAM, libc::SOCK_RAW] {
        let kind = (kind | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC) as u64;
        let arguments = [libc::AF_UNIX as u64, kind, 0, 0, 0, 0];
        assert_eq!(
            decide(LocalSockets::Listening, libc::SYS_socket, arguments),
            REFUSE
        );
    }
}

#[test]
fn threads_start_but_namespaces_do_not() {
    let threads = (libc::CLONE_VM
        | libc::CLONE_FS
        | libc::CLONE_FILES
        | libc::CLONE_SIGHAND
        | libc::CLONE_THREAD) as u64;
    assert_eq!(
        decide(
            LocalSockets::Refused,
            libc::SYS_clone,
            [threads, 0, 0, 0, 0, 0]
        ),
        ALLOW
    );
    assert_eq!(
        decide(
            LocalSockets::Refused,
            libc::SYS_clone,
            [libc::SIGCHLD as u64, 0, 0, 0, 0, 0]
        ),
        ALLOW
    );
    for flag in [libc::CLONE_NEWUSER, libc::CLONE_NEWNET, libc::CLONE_NEWNS] {
        assert_eq!(
            decide(
                LocalSockets::Refused,
                libc::SYS_clone,
                [flag as u64 | libc::SIGCHLD as u64, 0, 0, 0, 0, 0]
            ),
            REFUSE
        );
    }
}

#[test]
fn terminal_injection_is_refused_and_other_ioctls_pass() {
    assert_eq!(
        decide(
            LocalSockets::Refused,
            libc::SYS_ioctl,
            [1, 0x5412, 0, 0, 0, 0]
        ),
        REFUSE
    );
    assert_eq!(
        decide(
            LocalSockets::Refused,
            libc::SYS_ioctl,
            [1, 0x541C, 0, 0, 0, 0]
        ),
        REFUSE
    );
    assert_eq!(
        decide(
            LocalSockets::Refused,
            libc::SYS_ioctl,
            [1, libc::FIONREAD, 0, 0, 0, 0]
        ),
        ALLOW
    );
}

/// 绕过拒绝表的老办法：32 位调用入口（`int 0x80`）和 x32 调用号。
#[test]
fn other_entry_points_are_refused() {
    const AUDIT_ARCH_I386: u32 = 0x4000_0003;
    assert_eq!(
        run(
            &program(LocalSockets::Refused),
            AUDIT_ARCH_I386,
            102, /* socketcall */
            [0; 6]
        ),
        REFUSE
    );
    let x32_socket = X32_SYSCALL_BIT | libc::SYS_socket as u32;
    assert_eq!(
        run(
            &program(LocalSockets::Refused),
            AUDIT_ARCH_X86_64,
            x32_socket,
            [libc::AF_INET as u64, 0, 0, 0, 0, 0]
        ),
        REFUSE
    );
}

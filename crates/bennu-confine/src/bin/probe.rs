//! 只给测试用的替身「工具」：在 `bennu-confine` 的限制下试一件越界的事。成功退出 0 并打印 `allowed`，
//! 被拒退出 1 并打印错误，用法错退出 2。

use std::io::{Read, Write};
use std::os::fd::RawFd;

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let argument = |index: usize| arguments.get(index).cloned().unwrap_or_default();
    let outcome = match argument(0).as_str() {
        "read" => std::fs::File::open(argument(1)).and_then(|mut file| {
            let mut first = [0u8; 1];
            file.read(&mut first).map(drop)
        }),
        "write" => std::fs::File::create(argument(1)).and_then(|mut file| file.write_all(b"x")),
        "list" => std::fs::read_dir(argument(1)).map(drop),
        "tcp" => {
            std::net::TcpStream::connect(("127.0.0.1", argument(1).parse().unwrap_or(1))).map(drop)
        }
        "udp" => std::net::UdpSocket::bind("127.0.0.1:0").map(drop),
        "unix" => std::os::unix::net::UnixStream::connect(argument(1)).map(drop),
        "abstract" => abstract_unix(&argument(1)),
        "signal" => check(unsafe { libc::kill(argument(1).parse().unwrap_or(0), libc::SIGCONT) }),
        "ptrace" => check(unsafe {
            libc::ptrace(
                libc::PTRACE_SEIZE,
                argument(1).parse::<libc::pid_t>().unwrap_or(0),
                0,
                0,
            )
        } as libc::c_int),
        "io-uring" => {
            let mut parameters = [0u8; 120];
            check_long(unsafe {
                libc::syscall(libc::SYS_io_uring_setup, 1, parameters.as_mut_ptr())
            })
        }
        "keyring" => check_long(unsafe {
            libc::syscall(
                libc::SYS_keyctl,
                0,  /* KEYCTL_GET_KEYRING_ID */
                -3, /* session */
                0,
            )
        }),
        "user-namespace" => check(unsafe { libc::unshare(libc::CLONE_NEWUSER) }),
        "user-namespace-is" => std::fs::read_link("/proc/self/ns/user").and_then(|namespace| {
            if namespace.as_os_str() == argument(1).as_str() {
                Ok(())
            } else {
                Err(std::io::Error::other(format!("in {}", namespace.display())))
            }
        }),
        // LibreOffice 的单实例管道：建一个 socket，退出时删掉。
        "pipe" => std::os::unix::net::UnixListener::bind(argument(1))
            .and_then(|_listener| std::fs::remove_file(argument(1))),
        "inherited-fd" => {
            let fd: RawFd = argument(1).parse().unwrap_or(-1);
            check(unsafe { libc::fcntl(fd, libc::F_GETFD) })
        }
        // 只读打开再经 `/proc/self/fd/<n>` 按写打开：landlock 按真实路径重判，不能借这个升成可写。
        "reopen-for-write" => std::fs::File::open(argument(1)).and_then(|file| {
            use std::os::fd::AsRawFd;
            std::fs::OpenOptions::new()
                .write(true)
                .open(format!("/proc/self/fd/{}", file.as_raw_fd()))
                .map(drop)
        }),
        // 无效的 fd 上试 `TIOCSTI`：被过滤器拦下是 ENOSYS，穿过过滤器才轮得到内核说 fd 不对。
        "terminal-injection" => check(unsafe { libc::ioctl(99, libc::TIOCSTI, &0i32) }).or_else(
            |error| match error.raw_os_error() {
                Some(libc::ENOSYS) => Err(error),
                _ => Ok(()),
            },
        ),
        "mount" => check(unsafe {
            libc::mount(c"none".as_ptr(), c"/tmp".as_ptr(), c"tmpfs".as_ptr(), 0, std::ptr::null())
        }),
        "perf-event" => {
            let mut attributes = [0u8; 128];
            attributes[4..8].copy_from_slice(&128u32.to_ne_bytes());
            check_long(unsafe {
                libc::syscall(libc::SYS_perf_event_open, attributes.as_ptr(), -1, 0, -1, 0)
            })
        }
        // 在可写目录里建链接、改名，借它碰到外面的文件。
        "symlink-out" => {
            let link = format!("{}/escape-symlink", argument(1));
            std::os::unix::fs::symlink(argument(2), &link)
                .and_then(|()| std::fs::File::open(&link).map(drop))
        }
        "hardlink-out" => std::fs::hard_link(argument(2), format!("{}/escape-hardlink", argument(1))),
        "rename-out" => {
            let inside = format!("{}/escape-rename", argument(1));
            std::fs::write(&inside, b"x").and_then(|()| std::fs::rename(&inside, argument(2)))
        }
        _ => {
            eprintln!("usage: bennu-confine-probe <read|write|tcp|udp|unix|abstract|signal|ptrace|io-uring|keyring|user-namespace|user-namespace-is|pipe|inherited-fd|reopen-for-write|terminal-injection|mount|perf-event|symlink-out|hardlink-out|rename-out> [arg]...");
            std::process::exit(2);
        }
    };
    match outcome {
        Ok(()) => println!("allowed"),
        Err(error) => {
            println!("denied: {error}");
            std::process::exit(1);
        }
    }
}

fn check(result: libc::c_int) -> std::io::Result<()> {
    if result < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn check_long(result: libc::c_long) -> std::io::Result<()> {
    check(if result < 0 { -1 } else { 0 })
}

fn abstract_unix(name: &str) -> std::io::Result<()> {
    use std::os::linux::net::SocketAddrExt;
    let address = std::os::unix::net::SocketAddr::from_abstract_name(name.as_bytes())?;
    std::os::unix::net::UnixStream::connect_addr(&address).map(drop)
}

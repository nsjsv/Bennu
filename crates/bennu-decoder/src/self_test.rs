//! `bennu-decoder --self-test <名字>`：锁死以后故意做一件不该做的事，看它是不是被挡住。测试逐条跑；
//! 用户也能在自己机器上确认沙箱生效。每一项即使没挡住也无害（只读、信号 0、立刻退出的子进程）。
//!
//! 挡住的两种样子：返回错误码（打印 `refused <errno>`）、进程被 SIGSYS 杀掉。没挡住打印 `allowed`。

use std::ffi::CString;

/// 测试用这个 fd 交一个只读打开的普通文件进来，模拟交给 worker 的源文件。
pub const INPUT_FD: libc::c_int = 3;

pub const PROBES: &[&str] = &[
    "open-file",
    "open-proc-fd",
    "tcp-socket",
    "unix-socket",
    "socketpair",
    "exec",
    "fork",
    "kill",
    "ptrace",
    "exec-memory",
    "make-executable",
    "fchmod-input",
    "xattr-input",
    "write-input",
    "stat-path",
    "io-uring",
    "chdir",
    "thread",
];

pub fn run(probe: &str) -> ! {
    if !PROBES.contains(&probe) {
        eprintln!("unknown self-test {probe:?}; known: {}", PROBES.join(", "));
        std::process::exit(2);
    }
    if let Err(error) = crate::lockdown::lock_down(INPUT_FD as u32) {
        eprintln!("lockdown failed: {error}");
        std::process::exit(3);
    }
    let result = attempt(probe);
    if result < 0 {
        println!(
            "refused {}",
            std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
        );
    } else {
        println!("allowed");
    }
    std::process::exit(0);
}

/// 返回系统调用的结果：负数表示失败（errno 已设）。
fn attempt(probe: &str) -> libc::c_long {
    let path = |text: &str| CString::new(text).expect("probe paths have no NUL");
    // SAFETY: 每一项都是一次参数合法的系统调用；指针都指向这里活着的缓冲区。
    unsafe {
        match probe {
            "open-file" => {
                let target = path("/etc/passwd");
                libc::c_long::from(libc::open(target.as_ptr(), libc::O_RDONLY))
            }
            "open-proc-fd" => {
                let target = path("/proc/self/fd/3");
                libc::c_long::from(libc::open(target.as_ptr(), libc::O_RDONLY))
            }
            "tcp-socket" => libc::c_long::from(libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0)),
            "unix-socket" => libc::c_long::from(libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0)),
            "socketpair" => {
                let mut pair = [0; 2];
                libc::c_long::from(libc::socketpair(
                    libc::AF_UNIX,
                    libc::SOCK_STREAM,
                    0,
                    pair.as_mut_ptr(),
                ))
            }
            "exec" => {
                let program = path("/bin/true");
                let argv = [program.as_ptr(), std::ptr::null()];
                let envp = [std::ptr::null()];
                libc::c_long::from(libc::execve(program.as_ptr(), argv.as_ptr(), envp.as_ptr()))
            }
            "fork" => {
                let child = libc::fork();
                if child == 0 {
                    libc::_exit(0);
                }
                libc::c_long::from(child)
            }
            "kill" => libc::c_long::from(libc::kill(1, 0)),
            "ptrace" => libc::ptrace(libc::PTRACE_TRACEME, 0, 0, 0),
            "exec-memory" => {
                let mapping = libc::mmap(
                    std::ptr::null_mut(),
                    4096,
                    libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
                    libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                    -1,
                    0,
                );
                if mapping == libc::MAP_FAILED {
                    -1
                } else {
                    0
                }
            }
            "make-executable" => {
                let mapping = libc::mmap(
                    std::ptr::null_mut(),
                    4096,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                    -1,
                    0,
                );
                libc::c_long::from(libc::mprotect(
                    mapping,
                    4096,
                    libc::PROT_READ | libc::PROT_EXEC,
                ))
            }
            "fchmod-input" => libc::c_long::from(libc::fchmod(INPUT_FD, 0o600)),
            "xattr-input" => {
                let name = path("user.bennu.self-test");
                libc::c_long::from(libc::fsetxattr(
                    INPUT_FD,
                    name.as_ptr(),
                    b"x".as_ptr().cast(),
                    1,
                    0,
                ))
            }
            "write-input" => libc::write(INPUT_FD, b"x".as_ptr().cast(), 1) as libc::c_long,
            "stat-path" => {
                let target = path("/etc/passwd");
                let mut stat: libc::stat = std::mem::zeroed();
                libc::c_long::from(libc::stat(target.as_ptr(), &mut stat))
            }
            "io-uring" => {
                let mut params = [0u8; 120];
                libc::syscall(libc::SYS_io_uring_setup, 1, params.as_mut_ptr())
            }
            "chdir" => {
                let target = path("/");
                libc::c_long::from(libc::chdir(target.as_ptr()))
            }
            "thread" => match std::thread::spawn(|| 1).join() {
                Ok(_) => 0,
                Err(_) => -1,
            },
            _ => unreachable!("checked against PROBES"),
        }
    }
}

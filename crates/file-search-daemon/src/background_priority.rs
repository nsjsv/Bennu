//! 建索引的线程只用别人不用的 CPU 和磁盘。查询和维护在同一个进程里，所以按线程降，不给整个服务设。

use std::io;

// `<linux/ioprio.h>` 的常量，libc 没有导出。
const IOPRIO_WHO_PROCESS: libc::c_int = 1;
const IOPRIO_CLASS_IDLE: libc::c_int = 3;
const IOPRIO_CLASS_SHIFT: libc::c_int = 13;

/// 把调用线程切到 `SCHED_IDLE` 和 idle I/O 类：前台线程一醒就抢占它，磁盘也先给别人用。
/// 之后从这个线程起的线程（阻塞线程池）和子进程（pdftotext）由内核继承这两项。
pub(crate) fn enter_background_priority() {
    let idle = libc::sched_param { sched_priority: 0 };
    // Linux 上 pid 0 只改调用线程。
    if unsafe { libc::sched_setscheduler(0, libc::SCHED_IDLE, &idle) } != 0 {
        log_priority_failure("cpu", io::Error::last_os_error());
    }
    let idle_io = IOPRIO_CLASS_IDLE << IOPRIO_CLASS_SHIFT;
    if unsafe { libc::syscall(libc::SYS_ioprio_set, IOPRIO_WHO_PROCESS, 0, idle_io) } != 0 {
        log_priority_failure("io", io::Error::last_os_error());
    }
}

fn log_priority_failure(resource: &'static str, error: io::Error) {
    tracing::warn!(
        target: "file_search::daemon",
        event = "background_priority_failed",
        resource,
        error = %error,
        "could not lower index thread priority; it keeps normal priority"
    );
}

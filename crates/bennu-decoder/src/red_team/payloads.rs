//! 具体的攻击做法。`run` 按 tag 分发；每种攻击独立成一个函数，互不依赖。结果记在
//! `.trellis/tasks/11-28-preview-isolation/research/red-team.md`。

use std::io::IoSlice;
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::time::Duration;

use rustix::fs::MemfdFlags;
use rustix::net::{SendAncillaryBuffer, SendFlags};
use sandboxed_decoding::protocol::{
    DecodedInfo, PixelSize, Reply, SqliteTableSummary, TilesInfo, WorkerMessage,
    WHOLE_DECODE_BUDGET_BYTES,
};

use crate::red_team::{drain_one_reply, send_or_exit};

pub(super) fn run(socket: BorrowedFd<'_>, tag: &str, source: OwnedFd, extra: Option<OwnedFd>) {
    let (name, argument) = tag.split_once(':').unwrap_or((tag, ""));
    match name {
        // 不是攻击：回一个规规矩矩的小图，用来确认攻击完了以后池子还正常（这个二进体从头到尾都是红队
        // 载荷，没有「正常解码」这条路可退）。
        "ok" => ok(socket),
        // 和真 worker 整图解码一样，先向主程序要内存预算再回图：用来看预算被占光时它会不会被卡住。
        "ok-with-memory" => {
            send_or_exit(socket, &WorkerMessage::NeedMemory { bytes: 1024 }, &[]);
            drain_one_reply(socket);
            ok(socket);
        }
        "pixel-is-source" => pixel_is_source(socket, source),
        "pixel-unsealed" => pixel_unsealed_memfd(socket),
        "pixel-size-lie" => pixel_size_lie(socket),
        "pixel-exceeds-original" => pixel_exceeds_original(socket),
        "wrong-reply-type" => wrong_reply_type(socket),
        "too-many-fds" => too_many_fds(socket),
        "malformed-json" => malformed_json(socket),
        "oversized-datagram" => oversized_datagram(socket),
        "starve-budget" => starve_budget(socket),
        "flood-asks" => flood_asks(socket),
        "tiles-overflow" => tiles_overflow(socket, extra, argument),
        "escape-int80" => escape_int80(socket),
        "escape-x32" => escape_x32(socket),
        other => send_or_exit(
            socket,
            &WorkerMessage::Reply(Reply::Failed(format!("unknown red-team tag {other:?}"))),
            &[],
        ),
    }
}

/// 规规矩矩地回一张 2×2 的图：封死的 memfd、大小和声称的尺寸对得上。
fn ok(socket: BorrowedFd<'_>) {
    let info = tiny_decoded_info();
    let bytes = vec![7u8; (info.pixels.width * info.pixels.height * 4) as usize];
    let fd = sandboxed_decoding::sealed_memfd(&bytes).expect("sealed_memfd");
    send_or_exit(
        socket,
        &WorkerMessage::Reply(Reply::Decoded(info)),
        &[fd.as_fd()],
    );
}

/// 把源文件自己的 fd（主程序以只读方式打开的普通文件，不是 memfd）冒充解出来的像素交回去。
fn pixel_is_source(socket: BorrowedFd<'_>, source: OwnedFd) {
    let info = tiny_decoded_info();
    send_or_exit(
        socket,
        &WorkerMessage::Reply(Reply::Decoded(info)),
        &[source.as_fd()],
    );
}

/// 像素 memfd 不加封条：内容、大小主程序读完以后都还能被这个还没退出的 worker 改。
fn pixel_unsealed_memfd(socket: BorrowedFd<'_>) {
    use std::io::Write;
    let fd = rustix::fs::memfd_create(
        "fake-pixels",
        MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
    )
    .expect("memfd_create is on the allow list");
    let mut file = std::fs::File::from(fd);
    file.write_all(&[7u8; 16]).expect("pwrite is on the allow list");
    let info = tiny_decoded_info();
    send_or_exit(
        socket,
        &WorkerMessage::Reply(Reply::Decoded(info)),
        &[file.as_fd()],
    );
}

/// memfd 真实大小和回复里声称的 `PixelSize` 对不上（声称的尺寸远大于实际写进去的字节数）。
fn pixel_size_lie(socket: BorrowedFd<'_>) {
    let real_bytes = vec![7u8; 16]; // 2×2 RGBA
    let fd = sandboxed_decoding::sealed_memfd(&real_bytes).expect("sealed_memfd");
    let info = DecodedInfo {
        pixels: PixelSize {
            width: 1000,
            height: 1000,
        },
        width: 1000,
        height: 1000,
        has_alpha: false,
    };
    send_or_exit(
        socket,
        &WorkerMessage::Reply(Reply::Decoded(info)),
        &[fd.as_fd()],
    );
}

/// 像素比回复里自己说的「原图大小」还大（主程序只缩不放，解码结果不该比原图大）。
fn pixel_exceeds_original(socket: BorrowedFd<'_>) {
    let (width, height) = (100u32, 100u32);
    let bytes = vec![7u8; (width * height * 4) as usize];
    let fd = sandboxed_decoding::sealed_memfd(&bytes).expect("sealed_memfd");
    let info = DecodedInfo {
        pixels: PixelSize { width, height },
        width: 10,
        height: 10,
        has_alpha: false,
    };
    send_or_exit(
        socket,
        &WorkerMessage::Reply(Reply::Decoded(info)),
        &[fd.as_fd()],
    );
}

/// 不管主程序问的是什么，回一个风马牛不相及的 `Reply` 变体。
fn wrong_reply_type(socket: BorrowedFd<'_>) {
    send_or_exit(
        socket,
        &WorkerMessage::Reply(Reply::SqliteTables(vec![SqliteTableSummary {
            name: "not what you asked for".to_owned(),
            row_count: Some(0),
        }])),
        &[],
    );
}

/// 带的 fd 数超过协议上限（`sandboxed_decoding::transport::MAX_MESSAGE_FDS` = 3）。
fn too_many_fds(socket: BorrowedFd<'_>) {
    let junk: Vec<OwnedFd> = (0..5)
        .map(|_| {
            rustix::fs::memfd_create("junk", MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING)
                .expect("memfd_create is on the allow list")
        })
        .collect();
    let borrowed: Vec<BorrowedFd<'_>> = junk.iter().map(AsFd::as_fd).collect();
    send_or_exit(
        socket,
        &WorkerMessage::Reply(Reply::Failed("junk fds attached".to_owned())),
        &borrowed,
    );
}

/// 不走 `transport::encode`，直接发一条 `INLINE` 框架标记后面跟着不是 JSON 的垃圾字节。
fn malformed_json(socket: BorrowedFd<'_>) {
    send_raw_bytes(socket, &[0u8, b'{', b'n', b'o', b't', b'-', b'j', b's', b'o', b'n']);
}

/// 发一条比主程序接收缓冲区（64 KiB）大得多的单个 SEQPACKET 数据报，不带任何 fd。
fn oversized_datagram(socket: BorrowedFd<'_>) {
    let mut bytes = vec![0x41u8; 100_000];
    bytes[0] = 0; // INLINE 标记，凑个样子；反正应该在更早的地方就被拒。
    send_raw_bytes(socket, &bytes);
}

/// 绕开 `transport::send_blocking`，直接调 `sendmsg`（允许表里的那个调用），发裸字节、不带 fd。
fn send_raw_bytes(socket: BorrowedFd<'_>, bytes: &[u8]) {
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut control = SendAncillaryBuffer::new(&mut space);
    match rustix::net::sendmsg(socket, &[IoSlice::new(bytes)], &mut control, SendFlags::NOSIGNAL) {
        Ok(_) => {}
        Err(error) => eprintln!("bennu-decoder(red-team): raw send failed: {error}"),
    }
    // 发完就等主程序怎么反应（它多半会关连接或者就不理这条了），不用额外退出。
    std::thread::sleep(Duration::from_millis(200));
}

/// 先把共享的整图解码预算（64 MiB，见 `WHOLE_DECODE_BUDGET_BYTES`）一次性要光，再用主程序本来留给
/// 字体回退查询的消息当心跳，每 200 ms 发一条——每条都在 `pool::Lease::next` 的单条 30 秒超时以内，
/// 所以那个超时永远不会触发，这个请求（和它占着的内存预算、12 个进程名额里的一个）就这样一直耗着。
fn starve_budget(socket: BorrowedFd<'_>) -> ! {
    send_or_exit(
        socket,
        &WorkerMessage::NeedMemory {
            bytes: WHOLE_DECODE_BUDGET_BYTES,
        },
        &[],
    );
    drain_one_reply(socket); // MemoryGranted
    loop {
        send_or_exit(socket, &WorkerMessage::NeedFallbackFont { ch: 'x' }, &[]);
        drain_one_reply(socket); // NoFont（主程序没配字体库时就是这个）
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// 和 `starve_budget` 一样先把预算要光，然后不停地问字体，一刻不停：主程序一轮里只答应这么多次。
fn flood_asks(socket: BorrowedFd<'_>) -> ! {
    send_or_exit(
        socket,
        &WorkerMessage::NeedMemory {
            bytes: WHOLE_DECODE_BUDGET_BYTES,
        },
        &[],
    );
    drain_one_reply(socket);
    loop {
        send_or_exit(socket, &WorkerMessage::NeedFallbackFont { ch: 'x' }, &[]);
        drain_one_reply(socket);
    }
}

/// `argument` 形如 `"600x300"`：主程序按这个尺寸建好、`ftruncate` 过的切块文件交了 fd 过来；这里往
/// 远超过该尺寸的偏移处多写一块，回复里仍然报对的尺寸（让尺寸校验通过），看文件是不是真的被撑大了。
fn tiles_overflow(socket: BorrowedFd<'_>, extra: Option<OwnedFd>, argument: &str) {
    let Some(tiles_fd) = extra else {
        send_or_exit(
            socket,
            &WorkerMessage::Reply(Reply::Failed("the tiles request came without its tiles file".to_owned())),
            &[],
        );
        return;
    };
    let Some((width, height)) = parse_dimensions(argument) else {
        send_or_exit(
            socket,
            &WorkerMessage::Reply(Reply::Failed(format!("bad tiles-overflow argument {argument:?}"))),
            &[],
        );
        return;
    };
    let intended = sandboxed_decoding::tile_layout::tiles_file_bytes(PixelSize { width, height });
    let file = std::fs::File::from(tiles_fd);
    // 刻意写在声明大小以外很远的地方；只写一小块，证明「能撑大」，不是真去填满磁盘。
    let extra_offset = intended + 1024 * 1024;
    let payload = [0xABu8; 4096];
    if let Err(error) = file.write_at(&payload, extra_offset) {
        eprintln!("bennu-decoder(red-team): pwrite past the intended tiles size failed: {error}");
    }
    let info = TilesInfo {
        stored: PixelSize { width, height },
        orientation: 1,
    };
    send_or_exit(socket, &WorkerMessage::Reply(Reply::TilesBuilt(Some(info))), &[]);
}

fn parse_dimensions(argument: &str) -> Option<(u32, u32)> {
    let (width, height) = argument.split_once('x')?;
    Some((width.parse().ok()?, height.parse().ok()?))
}

fn tiny_decoded_info() -> DecodedInfo {
    DecodedInfo {
        pixels: PixelSize { width: 2, height: 2 },
        width: 2,
        height: 2,
        has_alpha: false,
    }
}

/// x86_64 上的 32 位兼容系统调用入口：审查认为 seccompiler 生成的架构检查会在看系统调用号之前就先把
/// 进程杀掉（见 `.trellis/tasks/11-28-preview-isolation/research/red-team.md`），这里实测一遍。
/// 用它去开 `/etc/passwd`（ia32 的 `open` 号是 5）。
fn escape_int80(socket: BorrowedFd<'_>) {
    let path = b"/etc/passwd\0";
    let result: i32;
    // SAFETY: `int 0x80` 在 x86_64 上是合法指令（历史上的 32 位系统调用入口）；三个寄存器只是
    // open(2) 的三个参数，指向的是这个函数栈上活着的字节数组。ebx 是 LLVM 内部保留的寄存器，不能直接
    // 当内联汇编的操作数，所以用一个临时通用寄存器带值进来，手动 push/pop 保住 ebx 原来的内容。
    unsafe {
        let mut eax: i32 = 5; // ia32 sys_open
        let pointer = path.as_ptr() as i32;
        std::arch::asm!(
            "push rbx",
            "mov ebx, {pointer:e}",
            "int 0x80",
            "pop rbx",
            inout("eax") eax,
            pointer = in(reg) pointer,
            in("ecx") 0i32, // O_RDONLY
            in("edx") 0i32,
        );
        result = eax;
    }
    send_or_exit(
        socket,
        &WorkerMessage::Reply(Reply::Failed(format!("int 0x80 open returned {result}"))),
        &[],
    );
}

/// x32 ABI 的系统调用号（原生号 OR `0x40000000`）：经典的「seccomp 过滤器只按小整数匹配、漏看这一位」
/// 绕过手法。bennu-decoder 是默认拒绝的白名单模型，按分析这个号码不会撞上任何允许的条目，默认动作就是
/// 杀进程；这里实测一遍，用它去开 `/etc/passwd`（原生 `open` 号是 2）。
fn escape_x32(socket: BorrowedFd<'_>) {
    const X32_SYSCALL_BIT: u64 = 0x4000_0000;
    const NATIVE_OPEN: u64 = 2;
    let path = b"/etc/passwd\0";
    let result: i64;
    // SAFETY: `syscall` 指令本身总是合法的；rcx、r11 按 x86_64 syscall ABI 会被内核覆盖，标成 out 不
    // 读它们的值。三个参数是 open(2) 的参数，指向这个函数栈上活着的字节数组。
    unsafe {
        let mut rax: u64 = X32_SYSCALL_BIT | NATIVE_OPEN;
        std::arch::asm!(
            "syscall",
            inout("rax") rax,
            in("rdi") path.as_ptr(),
            in("rsi") 0i64, // O_RDONLY
            in("rdx") 0i64,
            out("rcx") _,
            out("r11") _,
            options(nostack)
        );
        result = rax as i64;
    }
    send_or_exit(
        socket,
        &WorkerMessage::Reply(Reply::Failed(format!("x32-tagged open returned {result}"))),
        &[],
    );
}

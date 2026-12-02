//! 请求循环：先锁死，再打招呼，然后一次处理一个请求，直到主程序关掉 socket。

use std::fs::File;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

use sandboxed_decoding::protocol::{
    DecodedInfo, ImageProbe, ParentMessage, PixelSize, Reply, Request, WorkerMessage,
    PROTOCOL_VERSION,
};
use sandboxed_decoding::sealed_memfd;
use sandboxed_decoding::transport::{recv_blocking, send_blocking, Received};

use crate::animation::container::is_animated_image;
use crate::animation::{self, AnimationError};
use crate::conversion;
use crate::font_specimen::{self, FontError};
use crate::image_decode::{self, tiles, Builtin, ImageDecodeError};
use crate::lockdown::{self, FileSystemRestriction};
use crate::source::Source;
use crate::sqlite::{Database, SqliteError};
use crate::svg::{SvgDocument, SvgError};
use crate::{parent, LAST_KEPT_FD, SOCKET_FD};

pub fn run() -> ! {
    keep_the_heap_small();
    match lockdown::lock_down(LAST_KEPT_FD) {
        Ok(FileSystemRestriction::Enforced) => {}
        // 系统调用过滤照样生效，打不开文件；只少了一层。主程序把 stderr 记进日志。
        Ok(restriction) => eprintln!("bennu-decoder: landlock {restriction:?}"),
        Err(error) => {
            eprintln!("bennu-decoder: {error}");
            std::process::exit(3);
        }
    }
    // SAFETY: 主程序起这个进程时把 socket 放在 fd 0，锁死时留下了它；进程活多久它就开多久。
    let socket = unsafe { BorrowedFd::borrow_raw(SOCKET_FD) };
    parent::connect(socket);
    let hello = WorkerMessage::Hello {
        protocol: PROTOCOL_VERSION,
    };
    send_or_exit(socket, &hello, &[]);
    loop {
        match recv_blocking::<ParentMessage>(socket) {
            Ok(None) => std::process::exit(0),
            Ok(Some(received)) => {
                handle(socket, received);
                // 这次的缓冲都放掉了：空闲的堆还给系统，等下一个文件时不攥着上一张图的内存。
                // SAFETY: 只整理本进程的堆，没有别的线程在分配（一次只做一个请求）。
                unsafe { libc::malloc_trim(0) };
            }
            Err(error) => {
                eprintln!("bennu-decoder: {error}");
                std::process::exit(4);
            }
        }
    }
}

/// 回复和跟着它的 fd（像素 memfd 等）。
struct Answer {
    reply: Reply,
    fds: Vec<OwnedFd>,
}

impl Answer {
    fn plain(reply: Reply) -> Self {
        Self {
            reply,
            fds: Vec::new(),
        }
    }
}

/// 每个解码进程都有自己的堆，几个同时出缩略图时加起来就是几十 MB（实测 4 个 54 MB，原来同一进程里解时
/// 共用一个堆）。大块（像素缓冲）一律按 mmap 分配、放掉就还：glibc 默认放掉一大块后会把这个门槛调高，之后
/// 的大块从堆里分，放掉也不还。一个进程只做一件事，两个分配区就够。
fn keep_the_heap_small() {
    // SAFETY: 进程刚起、还没有别的线程时调；只改 glibc 分配器的参数。
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 128 << 10);
        libc::mallopt(libc::M_ARENA_MAX, 2);
    }
}

fn handle(socket: BorrowedFd<'_>, received: Received<ParentMessage>) {
    let ParentMessage::Request(request) = received.message else {
        eprintln!("bennu-decoder: a reply arrived outside a request");
        std::process::exit(4);
    };
    let mut fds = received.fds.into_iter();
    let Some(source) = fds.next().map(Source::new) else {
        let failed = Reply::Failed("the request came without its file".to_owned());
        return reply(socket, Answer::plain(failed));
    };
    match request {
        Request::SvgOpen => svg_session(socket, &source),
        Request::AnimationFrames { start_us } => return stream_frames(socket, &source, start_us),
        _ => {}
    }
    let answer = answer(&source, request, fds.next())
        .unwrap_or_else(|error| Answer::plain(Reply::Failed(error.to_string())));
    reply(socket, answer);
}

fn reply(socket: BorrowedFd<'_>, answer: Answer) {
    let fds: Vec<BorrowedFd<'_>> = answer.fds.iter().map(AsFd::as_fd).collect();
    send_or_exit(socket, &WorkerMessage::Reply(answer.reply), &fds);
}

/// 解析一次留着，之后按主程序要的区域一次次渲染，直到主程序丢掉这个 worker。
fn svg_session(socket: BorrowedFd<'_>, source: &Source) -> ! {
    let document = match SvgDocument::open(source) {
        Ok(document) => document,
        Err(error) => {
            reply(socket, Answer::plain(Reply::Failed(error.to_string())));
            // 会话没开起来：主程序收到失败就丢掉这个 worker，这里等它关 socket。
            wait_for_close(socket)
        }
    };
    reply(socket, Answer::plain(Reply::SvgInfo(document.info())));
    loop {
        match recv_blocking::<ParentMessage>(socket) {
            Ok(None) => std::process::exit(0),
            Ok(Some(Received {
                message: ParentMessage::Request(Request::SvgRender(render)),
                ..
            })) => {
                let answer = document
                    .render(render.view, render.pixels)
                    .and_then(|pixels| rendered(render.pixels, &pixels))
                    .unwrap_or_else(|error| Answer::plain(Reply::Failed(error.to_string())));
                reply(socket, answer);
            }
            _ => {
                eprintln!("bennu-decoder: only SVG renders are accepted in an SVG session");
                std::process::exit(4);
            }
        }
    }
}

/// 一帧一帧发，每发一帧等主程序回 `FrameTaken`：主程序那边最多攒着一帧，worker 最多领先一帧。
fn stream_frames(socket: BorrowedFd<'_>, source: &Source, start_us: u64) {
    let start = std::time::Duration::from_micros(start_us);
    let outcome = animation::frames(source, start, |info, pixels| {
        let memfd = match sealed_memfd(pixels) {
            Ok(memfd) => memfd,
            Err(error) => {
                eprintln!("bennu-decoder: {error}");
                std::process::exit(4);
            }
        };
        send_or_exit(socket, &WorkerMessage::Frame(info), &[memfd.as_fd()]);
        match recv_blocking::<ParentMessage>(socket) {
            Ok(Some(Received {
                message: ParentMessage::FrameTaken,
                ..
            })) => true,
            Ok(None) => std::process::exit(0),
            _ => std::process::exit(4),
        }
    });
    let reply = match outcome {
        Ok(()) => Reply::FramesEnd,
        Err(error) => Reply::Failed(error.to_string()),
    };
    reply_plain(socket, reply);
}

fn reply_plain(socket: BorrowedFd<'_>, reply: Reply) {
    send_or_exit(socket, &WorkerMessage::Reply(reply), &[]);
}

fn wait_for_close(socket: BorrowedFd<'_>) -> ! {
    loop {
        if let Ok(None) | Err(_) = recv_blocking::<ParentMessage>(socket) {
            std::process::exit(0);
        }
    }
}

fn rendered(size: PixelSize, pixels: &[u8]) -> Result<Answer, SvgError> {
    Ok(Answer {
        reply: Reply::SvgRendered(size),
        fds: vec![sealed_memfd(pixels)?],
    })
}

#[derive(Debug, thiserror::Error)]
enum RequestError {
    #[error(transparent)]
    Image(#[from] ImageDecodeError),
    #[error(transparent)]
    Animation(#[from] AnimationError),
    #[error(transparent)]
    Svg(#[from] SvgError),
    #[error(transparent)]
    Font(#[from] FontError),
    #[error(transparent)]
    Sqlite(#[from] SqliteError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Location(#[from] conversion::LocationNotRemoved),
}

fn answer(
    source: &Source,
    request: Request,
    extra: Option<OwnedFd>,
) -> Result<Answer, RequestError> {
    Ok(match request {
        Request::ImageProbe { kind } => match image_decode::image_dimensions(source, kind)? {
            Builtin::Done((width, height)) => Answer::plain(Reply::ImageProbe(ImageProbe {
                width,
                height,
                animated: is_animated_image(source),
            })),
            Builtin::NeedsFfmpeg { unsupported } => {
                Answer::plain(Reply::NotBuiltin { unsupported })
            }
        },
        Request::DecodeImage { kind, bound } => {
            match image_decode::decode_image(source, kind, bound)? {
                Builtin::Done(decoded) => {
                    let pixels = PixelSize {
                        width: decoded.pixels.width(),
                        height: decoded.pixels.height(),
                    };
                    Answer {
                        reply: Reply::Decoded(DecodedInfo {
                            pixels,
                            width: decoded.width,
                            height: decoded.height,
                            has_alpha: decoded.has_alpha,
                        }),
                        fds: vec![sealed_memfd(decoded.pixels.as_raw())?],
                    }
                }
                Builtin::NeedsFfmpeg { unsupported } => {
                    Answer::plain(Reply::NotBuiltin { unsupported })
                }
            }
        }
        Request::ImageFacts { kind, extension } => Answer::plain(Reply::ImageFacts(
            image_decode::image_facts(source, kind, extension.as_deref()),
        )),
        Request::BuildTiles => match extra {
            Some(tiles_file) => Answer::plain(Reply::TilesBuilt(tiles::build_tiles(
                source,
                &File::from(tiles_file),
            )?)),
            None => Answer::plain(Reply::Failed(
                "the tiles request came without its tiles file".to_owned(),
            )),
        },
        Request::AnimationTiming => {
            Answer::plain(Reply::AnimationTiming(animation::timing(source)?))
        }
        Request::SvgProbe => Answer::plain(Reply::SvgInfo(SvgDocument::open(source)?.info())),
        Request::SvgThumbnail { max_edge } => {
            let (size, pixels) = SvgDocument::open(source)?.thumbnail(max_edge)?;
            rendered(size, &pixels)?
        }
        Request::FontSpecimen { width } => {
            let specimen = font_specimen::specimen(source, width)?;
            Answer {
                reply: Reply::FontSpecimen {
                    facts: specimen.facts,
                    pixels: specimen.pixels,
                },
                fds: vec![sealed_memfd(&specimen.rgba)?],
            }
        }
        Request::SqliteTables => {
            Answer::plain(Reply::SqliteTables(Database::open(source)?.tables()?))
        }
        Request::SqliteTable { name } => {
            Answer::plain(Reply::SqliteRows(Database::open(source)?.table(&name)?))
        }
        Request::SqliteSql { sql } => {
            Answer::plain(Reply::SqliteRows(Database::open(source)?.rows(&sql)?))
        }
        Request::ConversionSource => match conversion::picture(source)? {
            Builtin::Done((info, picture)) => Answer {
                reply: Reply::ConversionSource(info),
                fds: vec![sealed_memfd(picture.as_bytes())?],
            },
            Builtin::NeedsFfmpeg { unsupported } => {
                Answer::plain(Reply::NotBuiltin { unsupported })
            }
        },
        Request::PhotoMetadata => {
            Answer::plain(Reply::PhotoMetadata(conversion::photo_metadata(source)))
        }
        Request::ExifWithoutLocation => Answer::plain(Reply::ExifWithoutLocation(
            conversion::exif_without_location(source)?,
        )),
        other => Answer::plain(Reply::Failed(format!("unsupported request {other:?}"))),
    })
}

fn send_or_exit(socket: BorrowedFd<'_>, message: &WorkerMessage, fds: &[BorrowedFd<'_>]) {
    if let Err(error) = send_blocking(socket, message, fds) {
        eprintln!("bennu-decoder: {error}");
        std::process::exit(4);
    }
}

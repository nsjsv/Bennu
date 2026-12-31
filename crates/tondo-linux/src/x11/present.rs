//! CPU 画的窗口（弹出面）直接画在交给 X 服务器的那块内存上，变了的区域交过去。有 MIT-SHM 时是和服务器共享的一块内存（memfd），只发「从这块
//! 内存的哪里拷到窗口的哪里」，像素不走连接；最后一块要服务器拷完回个信（[`Image::present`] 返回真），
//! 回信以前不再往这块内存里写。没有 MIT-SHM（远程的 X）时像素随请求发过去。

use std::ptr::NonNull;

use rustix::fs::{ftruncate, memfd_create, MemfdFlags};
use rustix::mm::{mmap, munmap, MapFlags, ProtFlags};
use tondo::{Canvas, Damage, Decorated, PaintTarget, Rect, WindowPixels};
use x11rb::connection::{Connection, RequestConnection};
use x11rb::errors::ReplyOrIdError;
use x11rb::protocol::shm::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{ConnectionExt as _, Drawable, Gcontext, ImageFormat};
use x11rb::xcb_ffi::XCBConnection;

/// 一个窗口（或弹出面）的画面，按 X 的字节顺序（BGRA）。
pub(crate) struct Image {
    window: WindowPixels,
    /// 内容多大。
    size: (u32, u32),
    pixels: Pixels,
    /// `pixels` 是多大的面。
    width: u32,
    height: u32,
    depth: u8,
    /// 画好了还没交的。
    unsent: Damage,
}

enum Pixels {
    Shared {
        segment: shm::Seg,
        map: NonNull<u8>,
        len: usize,
    },
    Own(Vec<u8>),
}

impl Pixels {
    fn bytes(&mut self) -> &mut [u8] {
        match self {
            // 映射着 `len` 字节，只有这里写；服务器只在拷的那一会儿读（见模块说明）。
            Self::Shared { map, len, .. } => unsafe {
                std::slice::from_raw_parts_mut(map.as_ptr(), *len)
            },
            Self::Own(bytes) => bytes,
        }
    }
}

impl Image {
    pub(crate) fn new(depth: u8) -> Self {
        Self {
            window: WindowPixels::default(),
            size: (0, 0),
            pixels: Pixels::Own(Vec::new()),
            width: 0,
            height: 0,
            depth,
            unsent: Damage::default(),
        }
    }

    /// 内容多大。
    pub(crate) fn bounds(&self) -> Rect {
        let (width, height) = self.size;
        Rect::new(0, 0, width as i32, height as i32)
    }

    /// 内容换了大小，下一次 [`Self::begin`] 起按新的画。
    pub(crate) fn resize(&mut self, width: u32, height: u32) {
        self.size = (width, height);
    }

    /// 外框换了（建了新的、颜色变了）：下一帧重新盖、整面交。
    pub(crate) fn change_frame(&mut self) {
        self.window.change_frame();
    }

    /// 服务器丢了窗口上的画面：整面重交。
    pub(crate) fn expose(&mut self) {
        let (width, height) = self.window.surface_size();
        let everything = Rect::new(0, 0, width as i32, height as i32);
        self.unsent.add(everything);
    }

    /// 要画一帧了，内容放在 `decorated` 里。
    pub(crate) fn begin(
        &mut self,
        conn: &XCBConnection,
        shared: bool,
        decorated: Option<&Decorated>,
    ) -> Result<(), ReplyOrIdError> {
        self.window.place(self.size, decorated);
        let (width, height) = self.window.surface_size();
        self.fit(conn, shared, width, height)
    }

    /// 在交出去的那块内存上画。返回内容变了哪几块。
    pub(crate) fn paint(
        &mut self,
        decorated: Option<&Decorated>,
        paint: impl FnOnce(&mut dyn PaintTarget) -> Damage,
    ) -> Damage {
        let mut damage = Damage::default();
        let bytes = self.pixels.bytes();
        let changed = self.window.paint(bytes, decorated, |target| {
            damage = paint(target);
            damage.clone()
        });
        self.unsent.extend(&changed);
        damage
    }

    /// 面变了大小就换一块（服务器按请求的先后处理，换之前交的照样拷完）。
    fn fit(
        &mut self,
        conn: &XCBConnection,
        shared: bool,
        width: u32,
        height: u32,
    ) -> Result<(), ReplyOrIdError> {
        if (width, height) == (self.width, self.height) {
            return Ok(());
        }
        self.release(conn);
        let len = width as usize * height as usize * 4;
        self.pixels = match shared.then(|| share(conn, len)).transpose()? {
            Some(Some((segment, map))) => Pixels::Shared { segment, map, len },
            _ => Pixels::Own(vec![0; len]),
        };
        self.width = width;
        self.height = height;
        Ok(())
    }

    /// 画好的交到窗口 `target` 上。`origin` 是这一块上哪一点对着窗口左上角（弹出面没有混合器时只建菜单本身那一块，
    /// 阴影那圈不交）。返回要不要等服务器回信。
    pub(crate) fn present(
        &mut self,
        conn: &XCBConnection,
        target: (Drawable, Gcontext),
        origin: (i32, i32),
    ) -> Result<bool, ReplyOrIdError> {
        let unsent = std::mem::take(&mut self.unsent);
        if unsent.is_empty() {
            return Ok(false);
        }
        self.send(conn, target, unsent.rects(), origin)
    }

    /// 一张画好的图（拖着走的那张）整个交到窗口 `target` 上。
    pub(crate) fn show(
        &mut self,
        conn: &XCBConnection,
        shared: bool,
        target: (Drawable, Gcontext),
        canvas: &Canvas,
    ) -> Result<bool, ReplyOrIdError> {
        self.fit(conn, shared, canvas.width(), canvas.height())?;
        self.pixels.bytes().copy_from_slice(canvas.pixels());
        self.send(conn, target, &[canvas.bounds()], (0, 0))
    }

    /// 这一块上 `rects` 那几块（这一块的坐标）交到 `target` 上，`origin` 是这一块上哪一点对着窗口左上角。
    fn send(
        &self,
        conn: &XCBConnection,
        (drawable, gc): (Drawable, Gcontext),
        rects: &[Rect],
        origin: (i32, i32),
    ) -> Result<bool, ReplyOrIdError> {
        let (width, height, depth) = (self.width, self.height, self.depth);
        match &self.pixels {
            Pixels::Shared { segment, .. } => {
                for (index, rect) in rects.iter().enumerate() {
                    conn.shm_put_image(
                        drawable,
                        gc,
                        width as u16,
                        height as u16,
                        rect.x as u16,
                        rect.y as u16,
                        rect.width as u16,
                        rect.height as u16,
                        (rect.x - origin.0) as i16,
                        (rect.y - origin.1) as i16,
                        depth,
                        ImageFormat::Z_PIXMAP.into(),
                        index + 1 == rects.len(),
                        *segment,
                        0,
                    )?;
                }
                Ok(true)
            }
            Pixels::Own(bytes) => {
                put_rows(conn, drawable, gc, bytes, width, depth, rects, origin)?;
                Ok(false)
            }
        }
    }

    fn release(&mut self, conn: &XCBConnection) {
        if let Pixels::Shared { segment, map, len } = self.pixels {
            let _ = conn.shm_detach(segment);
            // 映射是 `share` 建的这么长的一块，之后不再用。
            unsafe {
                let _ = munmap(map.as_ptr().cast(), len);
            }
        }
        self.pixels = Pixels::Own(Vec::new());
    }

    /// 窗口收掉时：共享的那块还给服务器。
    pub(crate) fn destroy(mut self, conn: &XCBConnection) {
        self.release(conn);
    }
}

/// 建一块 `len` 字节的共享内存交给服务器。建不出来（系统不让）返回 `None`，退回自己留一份。
fn share(
    conn: &XCBConnection,
    len: usize,
) -> Result<Option<(shm::Seg, NonNull<u8>)>, ReplyOrIdError> {
    let Ok(fd) = memfd_create("tondo-image", MemfdFlags::CLOEXEC) else {
        return Ok(None);
    };
    if ftruncate(&fd, len as u64).is_err() {
        return Ok(None);
    }
    // 新建的 memfd，长度刚设好；映射一直留到 `release`。
    let map = unsafe {
        mmap(
            std::ptr::null_mut(),
            len,
            ProtFlags::READ | ProtFlags::WRITE,
            MapFlags::SHARED,
            &fd,
            0,
        )
    };
    let Ok(map) = map else {
        return Ok(None);
    };
    let segment = conn.generate_id()?;
    conn.shm_attach_fd(segment, fd, false)?;
    Ok(NonNull::new(map.cast()).map(|map| (segment, map)))
}

/// 没有共享内存：一块块随请求发，一个请求放不下的按行切开。
#[allow(clippy::too_many_arguments)]
fn put_rows(
    conn: &XCBConnection,
    drawable: Drawable,
    gc: Gcontext,
    bytes: &[u8],
    width: u32,
    depth: u8,
    rects: &[Rect],
    origin: (i32, i32),
) -> Result<(), ReplyOrIdError> {
    let room = conn.maximum_request_bytes().saturating_sub(64).max(4);
    let stride = width as usize * 4;
    for rect in rects {
        let row_bytes = rect.width as usize * 4;
        let rows_per_request = (room / row_bytes.max(1)).max(1);
        let mut y = rect.y;
        while y < rect.bottom() {
            let rows = (rect.bottom() - y).min(rows_per_request as i32);
            let mut data = Vec::with_capacity(row_bytes * rows as usize);
            for row in y..y + rows {
                let start = row as usize * stride + rect.x as usize * 4;
                data.extend_from_slice(&bytes[start..start + row_bytes]);
            }
            conn.put_image(
                ImageFormat::Z_PIXMAP,
                drawable,
                gc,
                rect.width as u16,
                rows as u16,
                (rect.x - origin.0) as i16,
                (y - origin.1) as i16,
                0,
                depth,
                &data,
            )?;
            y += rows;
        }
    }
    Ok(())
}

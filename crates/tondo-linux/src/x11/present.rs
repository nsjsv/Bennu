//! 把画布变了的区域交给 X 服务器。有 MIT-SHM 时画面放在和服务器共享的一块内存里（memfd），只发「从这块
//! 内存的哪里拷到窗口的哪里」，像素不走连接；最后一块要服务器拷完回个信（[`Image::present`] 返回真），
//! 回信以前不再往这块内存里写。没有 MIT-SHM（远程的 X）时像素随请求发过去。

use std::ptr::NonNull;

use rustix::fs::{ftruncate, memfd_create, MemfdFlags};
use rustix::mm::{mmap, munmap, MapFlags, ProtFlags};
use tondo::{Canvas, Damage, Rect};
use x11rb::connection::{Connection, RequestConnection};
use x11rb::errors::ReplyOrIdError;
use x11rb::protocol::shm::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{ConnectionExt as _, Drawable, Gcontext, ImageFormat};
use x11rb::xcb_ffi::XCBConnection;

use super::output::Framed;
use crate::pixels::copy_region;

/// 一个窗口（或弹出面）的画面：服务器那边的一块共享内存，或者自己留的一份。都和画布一样大、按 X
/// 的字节顺序（BGRA）。
pub(crate) struct Image {
    pixels: Pixels,
    width: u32,
    height: u32,
    depth: u8,
}

enum Pixels {
    Shared {
        segment: shm::Seg,
        map: NonNull<u8>,
        len: usize,
    },
    Own(Vec<u8>),
}

impl Image {
    pub(crate) fn new(depth: u8) -> Self {
        Self {
            pixels: Pixels::Own(Vec::new()),
            width: 0,
            height: 0,
            depth,
        }
    }

    /// 和画布一样大；变了大小就换一块（服务器按请求的先后处理，换之前交的照样拷完）。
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

    fn bytes(&mut self) -> &mut [u8] {
        match &mut self.pixels {
            // 映射着 `len` 字节，只有这里写；服务器只在拷的那一会儿读（见模块说明）。
            Pixels::Shared { map, len, .. } => unsafe {
                std::slice::from_raw_parts_mut(map.as_ptr(), *len)
            },
            Pixels::Own(bytes) => bytes,
        }
    }

    /// 画布上 `damage` 那几块拷到窗口 `target` 上的同一位置。`origin` 是画布上哪一点对着窗口左上角
    /// （弹出面没有混合器时只建菜单本身那一块，阴影那圈不交）。返回要不要等服务器回信。
    pub(crate) fn present(
        &mut self,
        conn: &XCBConnection,
        shared: bool,
        target: (Drawable, Gcontext),
        canvas: &Canvas,
        damage: &Damage,
        origin: (i32, i32),
    ) -> Result<bool, ReplyOrIdError> {
        let (width, height) = (canvas.width(), canvas.height());
        self.fit(conn, shared, width, height)?;
        let rects: Vec<Rect> = damage
            .rects()
            .iter()
            .map(|rect| rect.intersect(canvas.bounds()))
            .filter(|rect| !rect.is_empty())
            .collect();
        if rects.is_empty() {
            return Ok(false);
        }
        let bytes = self.bytes();
        for rect in &rects {
            copy_region(canvas, *rect, bytes);
        }
        self.send(conn, target, &rects, origin)
    }

    /// 带外框交：这一块和窗口一样大，`framed` 里要重交的区域（窗口坐标）把内容放进外框里合成好再交。
    pub(crate) fn present_framed(
        &mut self,
        conn: &XCBConnection,
        shared: bool,
        target: (Drawable, Gcontext),
        canvas: &Canvas,
        framed: &Framed,
    ) -> Result<bool, ReplyOrIdError> {
        let size = framed.decorated.frame.surface_size();
        self.fit(conn, shared, size.width, size.height)?;
        let bounds = Rect::new(0, 0, size.width as i32, size.height as i32);
        let rects: Vec<Rect> = framed
            .regions
            .iter()
            .map(|rect| rect.intersect(bounds))
            .filter(|rect| !rect.is_empty())
            .collect();
        if rects.is_empty() {
            return Ok(false);
        }
        let bytes = self.bytes();
        for rect in &rects {
            framed.decorated.compose(canvas, *rect, bytes);
        }
        self.send(conn, target, &rects, (0, 0))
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

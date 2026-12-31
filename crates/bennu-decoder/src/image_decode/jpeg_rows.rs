//! 系统 libjpeg-turbo 解 JPEG 的 Rust 一侧：读文件头、解码时缩小、逐行出（C 包装在 `jpeg_rows.c`，
//! 为什么用它也写在那里）。

use std::ffi::{c_char, c_int, c_uint, c_ulonglong, CStr};
use std::os::fd::IntoRawFd;
use std::ptr::NonNull;

use image::metadata::Orientation;

use super::row_reader::RowReader;
use super::{decoding_error, ImageDecodeError};
use crate::source::Source;

#[repr(C)]
struct RawJpeg {
    _private: [u8; 0],
}

const OK: c_int = 0;
const UNSUPPORTED: c_int = 2;
const MESSAGE_LEN: usize = 256;

extern "C" {
    fn bennu_jpeg_open(
        fd: c_int,
        out: *mut *mut RawJpeg,
        width: *mut c_uint,
        height: *mut c_uint,
        exif: *mut *const u8,
        exif_len: *mut usize,
        message: *mut c_char,
        message_len: usize,
    ) -> c_int;
    fn bennu_jpeg_choose_scale(
        jpeg: *mut RawJpeg,
        min_width: c_uint,
        min_height: c_uint,
        width: *mut c_uint,
        height: *mut c_uint,
        held_bytes: *mut c_ulonglong,
        message: *mut c_char,
        message_len: usize,
    ) -> c_int;
    fn bennu_jpeg_read_rows(
        jpeg: *mut RawJpeg,
        rgba: *mut u8,
        max_rows: c_uint,
        rows_read: *mut c_uint,
        message: *mut c_char,
        message_len: usize,
    ) -> c_int;
    fn bennu_jpeg_close(jpeg: *mut RawJpeg);
}

/// 读过文件头的 JPEG：尺寸、方向知道了，还没开始解。
pub(super) struct JpegFile {
    jpeg: NonNull<RawJpeg>,
    dimensions: (u32, u32),
    orientation: Orientation,
}

/// 定好按多大解的 JPEG，一段段出行。
pub(super) struct JpegRows {
    jpeg: NonNull<RawJpeg>,
    width: u32,
    height: u32,
    held_bytes: u64,
}

// 解码状态只归这一个对象，跟着它在线程间移动，不共享。
unsafe impl Send for JpegFile {}
unsafe impl Send for JpegRows {}

impl JpegFile {
    /// `start` 是 JPEG 在文件里从哪开始（相机 RAW 里的预览图不在开头）。CMYK/YCCK 的 JPEG 返回 `None`，
    /// 交给整张解码（libjpeg 不转 RGB）。
    pub(super) fn open(source: &Source, start: u64) -> Result<Option<Self>, ImageDecodeError> {
        // C 侧接管这个 fd（成功、失败都由它关）。
        let fd = source.stream_fd(start)?.into_raw_fd();
        let mut jpeg = std::ptr::null_mut();
        let (mut width, mut height) = (0, 0);
        let (mut exif, mut exif_len) = (std::ptr::null(), 0);
        let mut message = [0 as c_char; MESSAGE_LEN];
        // SAFETY: 参数都指向本函数里活着的值；成功时 `jpeg` 是 C 侧分配、由 `Drop` 释放的对象，
        // `exif` 指向它保存的段，在它关掉之前有效。
        let status = unsafe {
            bennu_jpeg_open(
                fd,
                &mut jpeg,
                &mut width,
                &mut height,
                &mut exif,
                &mut exif_len,
                message.as_mut_ptr(),
                MESSAGE_LEN,
            )
        };
        match status {
            OK => {
                let orientation = if exif.is_null() {
                    Orientation::NoTransforms
                } else {
                    // SAFETY: 见上；用完才可能关掉。
                    let exif = unsafe { std::slice::from_raw_parts(exif, exif_len) };
                    Orientation::from_exif_chunk(exif).unwrap_or(Orientation::NoTransforms)
                };
                Ok(Some(Self {
                    jpeg: NonNull::new(jpeg).expect("libjpeg wrapper returned no decoder"),
                    dimensions: (width, height),
                    orientation,
                }))
            }
            UNSUPPORTED => Ok(None),
            _ => Err(failed(&message_text(&message))),
        }
    }

    /// 文件里存的方向上的大小。
    pub(super) fn dimensions(&self) -> (u32, u32) {
        self.dimensions
    }

    pub(super) fn orientation(&self) -> Orientation {
        self.orientation
    }

    /// 按每边都不小于 `min`（文件里存的方向）的最小一档解；要原尺寸时给原图大小。
    pub(super) fn rows_at_least(
        self,
        (min_width, min_height): (u32, u32),
    ) -> Result<JpegRows, ImageDecodeError> {
        let jpeg = self.jpeg;
        // 解码对象交给 `JpegRows`（或出错时在这里关掉），不再由 `self` 释放。
        std::mem::forget(self);
        let (mut width, mut height, mut held_bytes) = (0, 0, 0);
        let mut message = [0 as c_char; MESSAGE_LEN];
        // SAFETY: `jpeg` 来自 `bennu_jpeg_open`、还没开始解；参数都指向本函数里活着的值。
        let status = unsafe {
            bennu_jpeg_choose_scale(
                jpeg.as_ptr(),
                min_width,
                min_height,
                &mut width,
                &mut height,
                &mut held_bytes,
                message.as_mut_ptr(),
                MESSAGE_LEN,
            )
        };
        let rows = JpegRows {
            jpeg,
            width,
            height,
            held_bytes,
        };
        if status == OK {
            Ok(rows)
        } else {
            Err(failed(&message_text(&message)))
        }
    }
}

impl Drop for JpegFile {
    fn drop(&mut self) {
        // SAFETY: `jpeg` 来自 `bennu_jpeg_open`，没交给 `JpegRows` 的只在这里释放一次。
        unsafe { bennu_jpeg_close(self.jpeg.as_ptr()) }
    }
}

impl RowReader for JpegRows {
    fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn held_bytes(&self) -> u64 {
        self.held_bytes
    }

    fn read_rows(&mut self, rgba: &mut [u8]) -> Result<usize, ImageDecodeError> {
        let max_rows = rgba.len() / (self.width as usize * 4);
        let mut rows_read = 0;
        let mut message = [0 as c_char; MESSAGE_LEN];
        // SAFETY: `rgba` 至少有 `max_rows` 整行；解码对象由 `self` 独占。
        let status = unsafe {
            bennu_jpeg_read_rows(
                self.jpeg.as_ptr(),
                rgba.as_mut_ptr(),
                c_uint::try_from(max_rows).unwrap_or(c_uint::MAX),
                &mut rows_read,
                message.as_mut_ptr(),
                MESSAGE_LEN,
            )
        };
        if status == OK {
            Ok(rows_read as usize)
        } else {
            Err(failed(&message_text(&message)))
        }
    }
}

impl Drop for JpegRows {
    fn drop(&mut self) {
        // SAFETY: `jpeg` 来自 `bennu_jpeg_open`，`rows_at_least` 交过来以后只在这里释放一次。
        unsafe { bennu_jpeg_close(self.jpeg.as_ptr()) }
    }
}

fn message_text(message: &[c_char]) -> String {
    // SAFETY: C 侧总是写入以 NUL 结尾的文字（copy_message 截断后补 NUL）。
    unsafe { CStr::from_ptr(message.as_ptr()) }
        .to_string_lossy()
        .into_owned()
}

fn failed(message: &str) -> ImageDecodeError {
    decoding_error(image::ImageFormat::Jpeg, message.to_owned())
}

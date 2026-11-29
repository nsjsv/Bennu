//! pdftoppm 写到标准输出的一页（PPM P6）。pdftoppm 读的是不可信的 PDF，它的输出也当不可信：主程序
//! 只认这种最简单的格式（文件头三个数、后面全是 RGB），不交给任何图片解码器。

use crate::document_preview::{
    DocumentPageRenderPlan, MAX_DOCUMENT_PAGE_EDGE, MAX_DOCUMENT_PAGE_PIXELS,
};

/// 文件头最长这么多：`P6`、两个四位数的宽高、`255`、分隔的空白，留足余量。
const MAX_HEADER_BYTES: usize = 64;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum PagePpmError {
    /// 不是 pdftoppm 该写出的样子；带一句给日志、给用户看的原因。
    Malformed(&'static str),
    /// 比这页计划的大（计划按预览区域和内存预算定）。
    OverBudget,
}

#[derive(Debug)]
pub(super) struct PagePixels {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) rgba: Vec<u8>,
}

/// pdftoppm 的输出最多收这么多：计划的大小正好装下，多一个字节都不对。
pub(super) fn page_ppm_limit(plan: &DocumentPageRenderPlan) -> usize {
    let rgb = u64::from(plan.width) * u64::from(plan.height) * 3;
    usize::try_from(rgb)
        .unwrap_or(usize::MAX)
        .saturating_add(MAX_HEADER_BYTES)
}

pub(super) fn parse_page_ppm(
    bytes: &[u8],
    plan: &DocumentPageRenderPlan,
) -> Result<PagePixels, PagePpmError> {
    let mut header = Header { bytes, at: 0 };
    if header.bytes.get(..2) != Some(b"P6") {
        return Err(PagePpmError::Malformed("not a binary PPM"));
    }
    header.at = 2;
    let width = header.number()?;
    let height = header.number()?;
    let maximum = header.number()?;
    // 最大值后面正好一个空白，接着就是像素（像素可能以空白字节开头，不能再跳）。
    if !header
        .bytes
        .get(header.at)
        .is_some_and(u8::is_ascii_whitespace)
    {
        return Err(PagePpmError::Malformed("no separator before the pixels"));
    }
    let pixels_start = header.at + 1;
    if maximum != 255 {
        return Err(PagePpmError::Malformed("not 8 bits per channel"));
    }
    if width == 0 || height == 0 {
        return Err(PagePpmError::Malformed("empty page"));
    }
    let pixel_count = u64::from(width) * u64::from(height);
    if width > MAX_DOCUMENT_PAGE_EDGE
        || height > MAX_DOCUMENT_PAGE_EDGE
        || pixel_count > MAX_DOCUMENT_PAGE_PIXELS
        || width > plan.width
        || height > plan.height
        || pixel_count * 4 > plan.estimated_rgba_bytes
    {
        return Err(PagePpmError::OverBudget);
    }
    let rgb = &bytes[pixels_start..];
    if rgb.len() as u64 != pixel_count * 3 {
        return Err(PagePpmError::Malformed(
            "pixel data does not match the size",
        ));
    }
    let mut rgba = Vec::with_capacity(rgb.len() / 3 * 4);
    for pixel in rgb.as_chunks::<3>().0 {
        rgba.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
    }
    Ok(PagePixels {
        width,
        height,
        rgba,
    })
}

struct Header<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Header<'_> {
    /// 跳过空白和注释读一个十进制数。读到的数停在紧跟它的那个字节上。
    fn number(&mut self) -> Result<u32, PagePpmError> {
        loop {
            match self.byte()? {
                byte if byte.is_ascii_whitespace() => self.at += 1,
                b'#' => {
                    while self.byte()? != b'\n' {
                        self.at += 1;
                    }
                }
                _ => break,
            }
        }
        let start = self.at;
        while self.byte()?.is_ascii_digit() {
            self.at += 1;
        }
        std::str::from_utf8(&self.bytes[start..self.at])
            .ok()
            .and_then(|digits| digits.parse().ok())
            .ok_or(PagePpmError::Malformed("bad number in the header"))
    }

    fn byte(&self) -> Result<u8, PagePpmError> {
        if self.at >= MAX_HEADER_BYTES {
            return Err(PagePpmError::Malformed("header too long"));
        }
        self.bytes
            .get(self.at)
            .copied()
            .ok_or(PagePpmError::Malformed("truncated header"))
    }
}

#[cfg(test)]
#[path = "page_ppm_tests.rs"]
mod tests;

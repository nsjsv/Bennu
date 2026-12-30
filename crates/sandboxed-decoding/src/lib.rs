//! 主程序一侧解不可信文件内容的唯一入口。文件由主程序打开后交给受限的 `bennu-decoder` 进程，结果经
//! 封死的 memfd 交回；这里没有任何解码器。为什么这样做、什么算可信，见
//! `.trellis/spec/guides/decoder-sandbox-guide.md`。

mod budget;
mod conversion;
mod decode;
mod ffmpeg_still;
mod font_specimen;
mod fonts;
mod memfd;
mod pixels;
mod pool;
pub mod protocol;
mod source;
mod sqlite;
pub mod tile_layout;
mod tiles;
pub mod transport;

pub use budget::{MemoryBudget, MemoryReservation, DECODER_PROCESS_BYTES};
pub use decode::{
    AnimationFrame, AnimationFrames, BuiltinOutcome, DecodedImage, RgbaPixels, SvgSession,
};
pub use font_specimen::FontSpecimen;
pub use fonts::FontFiles;
pub use memfd::sealed_memfd;
pub use pool::{decoder_program, DecoderPool};
pub use source::SourceFile;
pub use tiles::TiledImage;

/// 一次解码为什么没成。界面把它当「无法预览」处理；`Crashed`、`TimedOut` 由调用方记日志并带上路径。
#[derive(Debug, Clone, thiserror::Error)]
pub enum DecodeError {
    /// 解码器读了文件，说解不了（坏文件、不支持的写法……）。
    #[error("{0}")]
    Failed(String),
    /// 解码进程死了：崩溃、被沙箱杀掉、超内存。
    #[error("the decoder stopped while working on this file ({0})")]
    Crashed(String),
    #[error("this picture is too large to show")]
    TooLarge,
    #[error("decoding took too long")]
    TimedOut,
    #[error("the decoder is unavailable: {0}")]
    Unavailable(String),
    /// 升级后没重启：装上的 `bennu-decoder` 和正在跑的 Bennu 不是一个版本。
    #[error("Bennu was updated; restart it to show previews")]
    VersionMismatch,
    #[error("the decoder sent an invalid reply: {0}")]
    Protocol(String),
    #[error("could not open the file: {0}")]
    Open(String),
    /// 内置解码器不认得、要交给 ffmpeg，但没装 ffmpeg：界面显示安装命令。
    #[error("ffmpeg is needed to show this image but is not installed")]
    FfmpegMissing,
}

/// 对方发来的消息形状不对、fd 不合规矩。worker 一侧收到它就退出；主程序一侧把它当这次解码失败。
#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct ProtocolError(String);

impl ProtocolError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

//! 预览命令层的宿主适配：命令本体已下沉 bennu-preview（返回
//! `Task<PreviewMessage>`），这里统一 `.map(Message::Preview)` 包装成
//! 宿主消息，维持既有函数名与签名、调用点零改动（状态机组迁移后由
//! PreviewEngine 直接消费 crate 命令，本层随之收拢）。

use crate::task::{Task, UiTask};
use std::path::PathBuf;
use tokio_util::sync::CancellationToken;

use crate::model::Message;

pub(crate) fn image_preview_dimensions_command(path: PathBuf, generation: u64) -> Task<Message> {
    crate::task::Task::preview(
        bennu_preview::commands::preview::image_preview_dimensions_command(path, generation)
            .map(Message::Preview),
    )
}

pub(crate) fn original_image_preview_command(
    path: PathBuf,
    generation: u64,
    bound: sandboxed_decoding::protocol::DecodeBound,
    placeholder_handle: Option<bennu_preview::picture::Picture>,
    cancellation: CancellationToken,
    thumbnail: Option<bennu_preview::original_image_preview::PreviewThumbnailStore>,
) -> Task<Message> {
    crate::task::Task::preview(
        bennu_preview::commands::preview::original_image_preview_command(
            path,
            generation,
            bound,
            placeholder_handle,
            cancellation,
            thumbnail,
        )
        .map(Message::Preview),
    )
}

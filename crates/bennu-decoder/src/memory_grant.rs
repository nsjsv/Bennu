//! 整图解码前向主程序要内存预算：主程序那边几路缩略图、预览并行，共用一份（见
//! `WHOLE_DECODE_BUDGET_BYTES`）。要到之前阻塞；要到的一直算到这次请求回复为止，由主程序收回。
//! worker 谎报也只能用到自己的 `RLIMIT_DATA`。

use sandboxed_decoding::protocol::{ParentMessage, WorkerMessage};

use crate::parent;

pub(crate) fn reserve(bytes: u64) {
    if let Some(answer) = parent::ask(&WorkerMessage::NeedMemory { bytes }) {
        if !matches!(answer.message, ParentMessage::MemoryGranted) {
            std::process::exit(4);
        }
    }
}

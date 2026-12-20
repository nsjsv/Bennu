
use super::{PendingOperation};

/// Bennu 自己放到剪贴板上的那一批（复制或剪切）：粘贴时拿它当操作，界面按它给行挂「已复制」角标、
/// 把「已剪切」的变淡。
///
/// 路径按路径排好：界面每次重建都对每个可见行问一遍「是不是这一批里的」，按选中的顺序线性找是
/// O(可见行 × 批里的数量)。复制 1 万个文件以后滚动、粘贴，主线程四成时间耗在比较路径上（2026-12-09）。
#[derive(Debug, Clone)]
pub(crate) struct ClipboardBatch {
    operation: PendingOperation,
}

impl ClipboardBatch {
    pub(crate) fn new(mut operation: PendingOperation) -> Self {
        let (PendingOperation::Copy(sources) | PendingOperation::Move(sources)) = &mut operation;
        sources.paths.sort();
        Self { operation }
    }

    pub(crate) fn operation(&self) -> &PendingOperation {
        &self.operation
    }

}

#[cfg(test)]
mod tests {
    

    

    
    

}

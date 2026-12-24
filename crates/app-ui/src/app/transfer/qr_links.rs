//! 二维码链接：本机每个局域网地址一条；先列地址，点一个才出码，能换（扫码下载与链接
//! 接收共用）。码由画界面的那边按选中的链接画。

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QrLinks {
    pub(crate) urls: Vec<String>,
    /// 选中的是第几个地址；None 时列出地址。
    pub(crate) chosen: Option<usize>,
}

impl QrLinks {
    pub(super) fn new(urls: Vec<String>) -> Self {
        Self { urls, chosen: None }
    }

    pub(super) fn choose(&mut self, index: usize) {
        if index < self.urls.len() {
            self.chosen = Some(index);
        }
    }

    pub(super) fn show_addresses(&mut self) {
        self.chosen = None;
    }
}

//! 用户给文件夹、启动器、工具栏按钮选的图标。

use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ChosenIcon {
    /// 图标主题、装了的程序带的，只记名字：换了主题跟着变，换台电脑也认。
    Themed(Arc<str>),
    /// 图片文件的绝对路径。
    Picture(PathBuf),
}

impl ChosenIcon {
    /// 文件里读来的图标名。空的、带 `/` 的不是名字：压缩包、U 盘、别人的启动器带来的，不能让它指到主题外面去。
    pub fn themed(name: &str) -> Option<Self> {
        (!name.is_empty() && !name.contains('/')).then(|| Self::Themed(name.into()))
    }
}

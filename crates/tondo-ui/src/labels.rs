//! 框架自己画的字（输入框、能选的字的右键菜单）：框架不带翻译，应用按界面语言给（[`crate::App::labels`]）。

/// 默认英文。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Labels {
    pub cut: String,
    pub copy: String,
    pub paste: String,
    pub select_all: String,
}

impl Default for Labels {
    fn default() -> Self {
        Self {
            cut: "Cut".into(),
            copy: "Copy".into(),
            paste: "Paste".into(),
            select_all: "Select All".into(),
        }
    }
}

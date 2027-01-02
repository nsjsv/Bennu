//! 设置里能搜到、能直接跳过去的每一处：在哪一类、那一行（那一组）叫什么、还认得的别的叫法。设置窗口的搜索框和
//! 超级输入框用的是同一份。时有时无的行（自定义启动目录、PIN）不列，列打开它们的那一行。

use file_core::type_ahead::name_matches;

use super::preview::{kind_title, limit_title};
use crate::app::toolbar_palette::entry_matches;
use crate::config::{PreviewFileSizeKind, PreviewSizeLimitKind};
use crate::model::{SettingsCategory, WindowControlKind};
use crate::shortcuts::ShortcutAction;

/// 一页里的一处：一行，还是一整组。组和里面的一行会叫同一个名字（「终端」）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SettingPlace {
    Row(String),
    Group(String),
}

impl SettingPlace {
    pub(crate) fn name(&self) -> &str {
        match self {
            Self::Row(name) | Self::Group(name) => name,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SettingName {
    pub(crate) category: SettingsCategory,
    pub(crate) place: SettingPlace,
    /// 别的叫法，空格隔开：中文的、英文的都认，不管界面是哪种语言。
    pub(crate) also: String,
}

/// 要去设置的哪里：一类，或者里面的一处。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SettingsDestination {
    pub(crate) category: SettingsCategory,
    pub(crate) place: Option<SettingPlace>,
}

impl From<SettingsCategory> for SettingsDestination {
    fn from(category: SettingsCategory) -> Self {
        Self {
            category,
            place: None,
        }
    }
}

/// 设置里正找着的那一处。又找一次（同一页里的另一行、同一行再来一遍）`turn` 就换一个，那一页重新来过。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SoughtSetting {
    pub(crate) place: SettingPlace,
    pub(crate) turn: u32,
}

impl SettingName {
    fn row(category: SettingsCategory, name: String, also: &str) -> Self {
        Self {
            category,
            place: SettingPlace::Row(name),
            also: also.to_owned(),
        }
    }

    fn group(category: SettingsCategory, name: String, also: &str) -> Self {
        Self {
            category,
            place: SettingPlace::Group(name),
            also: also.to_owned(),
        }
    }

    /// 对得上时是怎么对上的。`needle` 是去掉头尾空白、变成小写的。别的叫法、名字中间的拼音从词头认，中间的要两个字母起：一两个
    /// 字母不该把半页都列出来。
    fn nearness(&self, needle: &str) -> Option<Nearness> {
        let name = self.place.name();
        let mut others = self.also.split(' ');
        if entry_matches(name, needle) {
            Some(Nearness::Named)
        } else if others.any(|other| name_matches(other, needle)) {
            Some(Nearness::AlsoCalled)
        } else {
            let mut tails = name.char_indices().skip(1).map(|(at, _)| &name[at..]);
            (needle.len() > 1 && tails.any(|tail| name_matches(tail, needle)))
                .then_some(Nearness::Inside)
        }
    }
}

/// 打的字和一项设置多近，近的在前。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Nearness {
    /// 就是它的名字。
    Named,
    /// 是它别的叫法。
    AlsoCalled,
    /// 是名字中间几个字的拼音。
    Inside,
}

/// 各页里的设置，照分类栏和页里的先后。
pub(crate) fn setting_names() -> Vec<SettingName> {
    use SettingsCategory::*;
    let row = SettingName::row;
    let group = SettingName::group;
    let mut names = vec![
        row(General, tr!("Language"), "语言 中文 英文 language"),
        row(
            General,
            tr!("Startup location"),
            "启动 打开时 首页 主目录 恢复 home startup",
        ),
        row(
            General,
            tr!("Launch behavior"),
            "新窗口 新标签 单实例 new window tab",
        ),
        row(General, tr!("Terminal"), "终端 命令行 terminal console"),
        row(General, tr!("Shell"), "命令行 终端 bash zsh fish shell"),
        row(
            General,
            tr!("Discrete GPU"),
            "独显 显卡 省电 耗电 nvidia gpu",
        ),
        row(
            General,
            tr!("GPU acceleration"),
            "显卡 硬件加速 渲染 流畅 gpu hardware",
        ),
        row(
            Appearance,
            tr!("Mode"),
            "深色 浅色 夜间 黑暗 暗色 dark light night",
        ),
        row(Appearance, tr!("Color scheme"), "主题 颜色 皮肤 theme"),
        row(
            Appearance,
            tr!("Accent color"),
            "强调色 主色 颜色 accent highlight",
        ),
        row(
            Appearance,
            tr!("Window transparency"),
            "透明 毛玻璃 模糊 blur glass transparent",
        ),
        row(
            Appearance,
            tr!("Rounded corners"),
            "圆角 直角 rounded corner radius",
        ),
        row(Appearance, tr!("File icons"), "图标 图标主题 icon theme"),
        row(Appearance, tr!("Interface font"), "字体 font"),
        row(
            Appearance,
            tr!("Monospace font"),
            "字体 等宽 代码 font mono code",
        ),
        row(
            Appearance,
            tr!("Text size"),
            "字号 大小 缩放 放大 zoom scale font",
        ),
    ];
    names.extend(
        [
            WindowControlKind::Minimize,
            WindowControlKind::MaximizeRestore,
        ]
        .map(|kind| row(Appearance, kind.label(), "标题栏 窗口按钮 titlebar button")),
    );
    names.extend([
        row(Appearance, tr!("Toolbars"), "工具栏 悬浮 floating toolbar"),
        row(Appearance, tr!("Sidebar"), "侧栏 悬浮 floating sidebar"),
        row(
            Appearance,
            tr!("Hand Pointer Over Clickable Items"),
            "鼠标 手形 小手 光标 cursor mouse hand",
        ),
        row(
            Appearance,
            tr!("Animations"),
            "动画 动效 流畅 减少 motion animation",
        ),
        row(
            View,
            tr!("Default view"),
            "视图 网格 列表 分栏 view list grid",
        ),
        row(View, tr!("Default sort"), "排序 名字 时间 sort order"),
        row(
            View,
            tr!("Default sort direction"),
            "排序 升序 降序 倒序 sort ascending descending",
        ),
        row(View, tr!("Default grouping"), "分组 group"),
        row(
            View,
            tr!("Show Hidden Files"),
            "隐藏 点文件 hidden dotfiles",
        ),
        row(
            View,
            tr!("Show Recursive Folder Size In List View"),
            "文件夹大小 占用 folder size",
        ),
        row(View, tr!("Column width"), "分栏 列宽 column"),
        row(View, tr!("Visible columns"), "分栏 几列 column"),
        row(
            View,
            tr!("Double-click on blank area"),
            "双击 空白 鼠标 返回 double click mouse",
        ),
        row(
            Preview,
            tr!("Close when it loses focus"),
            "空格 预览 焦点 关闭 quick look preview",
        ),
        row(
            Preview,
            tr!("Close when another file is selected"),
            "空格 预览 换文件 关闭 quick look preview",
        ),
    ]);
    names.extend(PreviewFileSizeKind::ALL.iter().map(|kind| {
        row(
            Preview,
            kind_title(*kind),
            "后缀 扩展名 类型 extension suffix",
        )
    }));
    names.extend(
        PreviewSizeLimitKind::ALL
            .iter()
            .map(|kind| row(Preview, limit_title(*kind), "大小 上限 限制 size limit")),
    );
    names.extend([
        row(
            Preview,
            tr!("Preview Expand Levels"),
            "展开 层数 文件夹 depth level",
        ),
        row(
            Preview,
            tr!("Remote List Thumbnails"),
            "缩略图 网络 流量 thumbnail network",
        ),
        group(
            Tags,
            tr!("Frequently used"),
            "标签 颜色 常用 星 tag favorite",
        ),
        group(Tags, tr!("All tags"), "标签 改名 颜色 删除 tag rename"),
        row(Tags, tr!("New Tag"), "标签 新建 添加 tag add"),
        row(
            ContextMenu,
            tr!("Menu"),
            "右键 菜单 顺序 right click context menu",
        ),
        row(
            ContextMenu,
            tr!("Show names under the buttons"),
            "右键 菜单 按钮 名字 right click context menu",
        ),
        row(
            Shortcuts,
            tr!("Letter Keys"),
            "字母 单键 跳转 vim hjkl type",
        ),
        group(
            Actions,
            tr!("New Action"),
            "动作 脚本 命令 自定义 script command custom",
        ),
        row(
            Actions,
            tr!("Open the Actions Folder"),
            "动作 脚本 文件夹 script",
        ),
        row(
            Search,
            tr!("Super Box Opens In"),
            "超级输入框 命令 文件 super box command",
        ),
        row(
            Search,
            tr!("Opening a Found File in Columns View"),
            "分栏 搜索 打开 column search",
        ),
        row(
            Index,
            tr!("Enable Indexing"),
            "索引 搜索 后台 index search daemon",
        ),
        group(
            Index,
            tr!("Indexed locations"),
            "索引 路径 位置 添加 index path folder",
        ),
        group(
            Index,
            tr!("Excluded locations"),
            "排除 忽略 索引 路径 ignore exclude path",
        ),
        group(Index, tr!("Busiest folders"), "变化 繁忙 占用 busy"),
        row(
            Index,
            tr!("Index File Contents"),
            "全文 内容 搜索 content full text",
        ),
        row(
            Transfer,
            tr!("Receive files"),
            "接收 手机 互传 localsend receive phone",
        ),
        row(
            Transfer,
            tr!("Confirm incoming files"),
            "接收 确认 自动 询问 accept ask",
        ),
        row(
            Transfer,
            tr!("Require PIN to receive"),
            "密码 安全 pin password",
        ),
        row(Transfer, tr!("Port"), "端口 网络 防火墙 port firewall"),
        row(
            Transfer,
            tr!("Receive directory"),
            "下载 保存 位置 文件夹 download folder save",
        ),
        row(
            Transfer,
            tr!("Device name"),
            "设备 名字 电脑名 alias hostname",
        ),
        group(
            Transfer,
            tr!("Favorite devices"),
            "收藏 设备 手机 device phone",
        ),
        group(
            Transfer,
            tr!("Verified devices"),
            "信任 验证 设备 trust device",
        ),
        row(
            About,
            tr!("Check for Updates"),
            "更新 新版本 升级 update upgrade version",
        ),
        row(
            About,
            tr!("Check for updates automatically"),
            "更新 自动 新版本 update version",
        ),
        row(
            About,
            tr!("GitHub repository"),
            "源码 开源 反馈 source issue feedback",
        ),
        row(About, tr!("Logs"), "日志 报错 log error"),
        row(
            About,
            tr!("Copy Troubleshooting Info"),
            "排查 报告 反馈 系统信息 bug report debug",
        ),
    ]);
    names
}

/// 名字、别的叫法里有 `words` 的，对得近的在前，一样近的照设置里的先后。快捷键那一页的每个命令也算：搜「复制」能找到改它的键的那一行。
pub(crate) fn matching_settings(words: &str) -> Vec<(Nearness, SettingName)> {
    let needle = words.trim().to_lowercase();
    let commands = ShortcutAction::all().iter().map(|action| {
        let key = action.config_key().replace('_', " ");
        SettingName::row(SettingsCategory::Shortcuts, action.label(), &key)
    });
    let mut names = setting_names();
    // 排在快捷键那一类自己的那一项后面。
    let after = names
        .iter()
        .rposition(|name| name.category == SettingsCategory::Shortcuts)
        .expect("快捷键那一类有自己的一项");
    names.splice(after + 1..after + 1, commands);
    let near = names
        .into_iter()
        .filter_map(|name| Some((name.nearness(&needle)?, name)));
    let mut near: Vec<_> = near.collect();
    near.sort_by_key(|(nearness, _)| *nearness);
    near
}

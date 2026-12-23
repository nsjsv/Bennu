//! 编辑工具栏时面板里列的项：分组、名字、图标，按名字筛。

use bennu_theme::icons::IconSymbol;

use crate::app::toolbar_icons::ToolbarGlyph;
use crate::app::FileBrowser;
use crate::shortcuts::{ShortcutAction, ShortcutGroup, ShortcutTarget};
use crate::toolbar::ToolbarItem;

/// 面板里的一格：哪一项、什么图标（动作、设备换过的画换上的）、叫什么。
pub(crate) struct PaletteEntry {
    pub(crate) item: ToolbarItem,
    pub(crate) icon: ToolbarGlyph,
    pub(crate) label: String,
}

/// 面板里的一组：「栏里的元素」、LocalSend、各快捷键分组、「动作」。
pub(crate) struct PaletteSection {
    pub(crate) title: String,
    pub(crate) entries: Vec<PaletteEntry>,
}

pub(crate) fn element_entry(item: ToolbarItem) -> PaletteEntry {
    let (icon, label) = match &item {
        ToolbarItem::AddressBar => (IconSymbol::TextCursorInput, tr!("Address Bar")),
        ToolbarItem::SearchBox => (IconSymbol::Search, tr!("Search Box")),
        ToolbarItem::SelectionSummary => (IconSymbol::Sigma, tr!("Selection Summary")),
        ToolbarItem::KeyboardStatus => (IconSymbol::Keyboard, tr!("Keyboard Status")),
        ToolbarItem::TerminalDrawer => (IconSymbol::Terminal, tr!("Show or Hide Terminal")),
        ToolbarItem::LocalSend => (IconSymbol::Send, tr!("LocalSend")),
        ToolbarItem::Separator => (IconSymbol::SeparatorVertical, tr!("Separator")),
        ToolbarItem::FlexibleSpace => (IconSymbol::MoveHorizontal, tr!("Flexible Space")),
        ToolbarItem::Button(_) | ToolbarItem::LocalSendDevice(_) => {
            unreachable!("按钮、收藏设备各有自己的样子，不走这里")
        }
    };
    PaletteEntry {
        item,
        icon: ToolbarGlyph::Symbol(icon),
        label,
    }
}

pub(crate) fn palette_sections(browser: &FileBrowser) -> Vec<PaletteSection> {
    let mut sections = vec![PaletteSection {
        title: tr!("Bar Elements"),
        entries: [
            ToolbarItem::AddressBar,
            ToolbarItem::SearchBox,
            ToolbarItem::SelectionSummary,
            ToolbarItem::KeyboardStatus,
            ToolbarItem::TerminalDrawer,
            ToolbarItem::Separator,
            ToolbarItem::FlexibleSpace,
        ]
        .into_iter()
        .map(element_entry)
        .collect(),
    }];
    // LocalSend 紧跟在后面，不用往下翻：入口和每台收藏的设备。
    let mut local_send = vec![element_entry(ToolbarItem::LocalSend)];
    local_send.extend(
        browser
            .user_config()
            .transfer_favorite_devices
            .iter()
            .map(|favorite| {
                let item = ToolbarItem::LocalSendDevice(favorite.fingerprint.clone());
                PaletteEntry {
                    icon: browser.toolbar_glyph(
                        &item,
                        crate::app::transfer::device_icon(favorite.device_type.as_deref()),
                    ),
                    item,
                    label: favorite.alias.clone(),
                }
            }),
    );
    sections.push(PaletteSection {
        title: tr!("LocalSend"),
        entries: local_send,
    });
    let mut group: Option<ShortcutGroup> = None;
    for &action in ShortcutAction::all() {
        if group != Some(action.group()) {
            group = Some(action.group());
            sections.push(PaletteSection {
                title: action.group().label(),
                entries: Vec::new(),
            });
        }
        if let Some(section) = sections.last_mut() {
            section.entries.push(PaletteEntry {
                item: ToolbarItem::Button(ShortcutTarget::Builtin(action)),
                icon: ToolbarGlyph::Symbol(action.icon()),
                label: action.label(),
            });
        }
    }
    let actions: Vec<PaletteEntry> = browser
        .action_library
        .shortcut_targets()
        .map(|(id, name)| {
            let item = ToolbarItem::Button(ShortcutTarget::Action(id));
            PaletteEntry {
                icon: browser.toolbar_glyph(&item, crate::app::toolbar::ACTION_ICON),
                item,
                label: name.to_owned(),
            }
        })
        .collect();
    if !actions.is_empty() {
        sections.push(PaletteSection {
            title: tr!("Actions"),
            entries: actions,
        });
    }
    sections
}

/// 按名字筛：小写包含，或者拼音首字母打头（和打字跳转同一套）。
pub(crate) fn entry_matches(label: &str, needle: &str) -> bool {
    needle.is_empty()
        || label.to_lowercase().contains(needle)
        || file_core::type_ahead::name_matches(label, needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// LocalSend 一组紧跟「栏里的元素」：入口，再是每台收藏的设备。
    #[test]
    fn the_palette_offers_local_send_and_each_favorite_device_up_front() {
        let mut user_config = crate::config::default_user_config();
        user_config
            .transfer_favorite_devices
            .push(crate::config::FavoriteTransferDevice {
                fingerprint: "PHONE".to_owned(),
                alias: "Pixel".to_owned(),
                custom_alias: false,
                address: None,
                device_type: Some("mobile".to_owned()),
                added_at: String::new(),
                hidden_in_sidebar: false,
            });
        let (browser, _) = FileBrowser::new(user_config);

        let sections = palette_sections(&browser);
        let local_send = &sections[1];
        assert_eq!(local_send.title, tr!("LocalSend"));
        let items: Vec<&ToolbarItem> = local_send.entries.iter().map(|entry| &entry.item).collect();
        assert_eq!(
            items,
            [
                &ToolbarItem::LocalSend,
                &ToolbarItem::LocalSendDevice("PHONE".to_owned())
            ]
        );
        assert_eq!(local_send.entries[1].label, "Pixel");
    }
}

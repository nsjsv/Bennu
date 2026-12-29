//! 属性窗口按行画：和设置一样一组组往下排，顶上浮着标题、刷新、关闭那一条。

use bennu_preview::folder_looks::emblem_label;
use bennu_theme::icons::IconSymbol;
use file_core::{FolderEmblem, FolderStyleEdit, TagColor};
use tondo_ui::{
    button, chip, column, icon_button, mixed_chip, progress, progress_ring, reveal, row, select,
    text, tooltip, wrap, Align, Element, TextSize, Tone,
};

use super::{Group, Heading, PropertiesSnapshot, Row};
use crate::app::tags::TagMessage;
use crate::model::{
    FilePropertiesMessage, FilePropertiesPermissionAccess, FilePropertiesPermissionClass, Message,
    PermissionHolders, PermissionSpread, WindowControlSide,
};
use crate::tondo_theme::tag_dot;
use crate::tondo_windows::app::{close_button, header_row, WindowsApp, CLOSE_INSET};
use crate::tondo_windows::page::{
    group, label_row, notice, setting, sheet, trailing_setting, wide_setting, Item, Note,
    SHEET_INSET,
};
use bennu_preview::tag_looks::TagColorLook;

/// 顶上大图标多大。
const HEADING_ICON: f32 = 44.0;
/// 只有名字和值的一行上下留多少。
const VALUE_ROW_PADDING: f32 = 9.0;

impl PropertiesSnapshot {
    /// 要用的线条图标。
    pub(in crate::tondo_windows) fn symbols(&self) -> impl Iterator<Item = IconSymbol> + '_ {
        let heading = self
            .heading
            .iter()
            .filter_map(|heading| match heading.icon {
                bennu_preview::entry_icons::EntryIcon::Monochrome(symbol) => Some(symbol),
                bennu_preview::entry_icons::EntryIcon::Colored(_) => None,
            });
        heading.chain([IconSymbol::Refresh])
    }

    /// 要用的彩色文件图标。
    pub(in crate::tondo_windows) fn file_icons(
        &self,
    ) -> impl Iterator<Item = bennu_theme::file_icons::FileIcon> + '_ {
        self.heading
            .iter()
            .filter_map(|heading| match heading.icon {
                bennu_preview::entry_icons::EntryIcon::Colored(icon) => Some(icon),
                bennu_preview::entry_icons::EntryIcon::Monochrome(_) => None,
            })
    }

    pub(in crate::tondo_windows) fn view(&self, app: &WindowsApp) -> Element<WindowsApp> {
        let mut groups: Vec<Item> = Vec::new();
        groups.extend(
            self.heading
                .as_ref()
                .map(|heading| heading_view(app, heading)),
        );
        groups.extend(self.groups.iter().map(group_view));
        sheet(self.header(app), groups)
    }

    /// 顶上一条：「属性」，右边刷新（平时跟着磁盘上的变化自己更新；按一下全部重读）和关闭。
    fn header(&self, app: &WindowsApp) -> Element<WindowsApp> {
        let title: Element<WindowsApp> = text(tr!("Properties")).size(TextSize::Headline).into();
        let mut refresh = icon_button(app.symbol(IconSymbol::Refresh));
        if self.refreshable {
            refresh = refresh.on_press(|app: &mut WindowsApp| {
                app.send(Message::FileProperties(
                    FilePropertiesMessage::RefreshRequested,
                ));
            });
        }
        let refresh = tooltip(refresh, tr!("Refresh")).into();
        match app.snapshot.close_side {
            WindowControlSide::Right => header_row(
                title,
                vec![refresh, close_button()],
                SHEET_INSET,
                CLOSE_INSET,
            ),
            WindowControlSide::Left => header_row(
                row![close_button(), title]
                    .gap(4.0)
                    .align(Align::Center)
                    .into(),
                vec![refresh],
                CLOSE_INSET,
                CLOSE_INSET,
            ),
        }
    }
}

/// 大图标、名字（长了折行，能选）、一行灰字。
fn heading_view(app: &WindowsApp, heading: &Heading) -> Item {
    row![
        app.entry_icon(heading.icon, HEADING_ICON),
        column![
            tondo_ui::paragraph(heading.title.clone()).size(TextSize::Title),
            text(heading.subtitle.clone())
                .size(TextSize::Caption)
                .tone(Tone::Muted),
        ]
        .gap(4.0)
        .width(tondo_ui::fill()),
    ]
    .gap(14.0)
    .align(Align::Center)
    .padding(tondo_ui::Edges::symmetric(
        8.0,
        crate::tondo_windows::page::ROW_INSET,
    ))
    .width(tondo_ui::fill())
    .into()
}

fn group_view(each: &Group) -> Item {
    group(each.title.clone(), each.rows.iter().map(row_view).collect())
}

fn row_view(each: &Row) -> Item {
    match each {
        Row::Value {
            label,
            value,
            counting,
        } => value_row(label, value, *counting),
        Row::Meter { label, value, used } => Item::from(column![
            value_row(label, value, false),
            tondo_ui::container(progress(f64::from(*used)).width(tondo_ui::fill())).padding(
                tondo_ui::Edges {
                    left: crate::tondo_windows::page::ROW_INSET,
                    right: crate::tondo_windows::page::ROW_INSET,
                    bottom: 10.0,
                    ..tondo_ui::Edges::ZERO
                }
            ),
        ])
        .key(label),
        Row::Notice(note) => notice(note.clone()),
        Row::Label { title, note } => label_row(title.clone(), note.clone()),
        Row::Tags { note, editor } => {
            let mut edit = button(tr!("Edit..."));
            if let Some(paths) = editor.clone() {
                edit = edit.on_press(move |app: &mut WindowsApp| {
                    app.send(Message::Tags(TagMessage::EditorRequested(
                        paths.clone().into(),
                    )));
                });
            }
            setting(tr!("Tags"), Some(Note::Hint(note.clone())), edit)
        }
        Row::Permission {
            class,
            note,
            permissions,
            editable,
        } => trailing_setting(
            super::permission_subject_label(*class),
            Some(Note::Hint(note.clone())),
            access_chips(*class, *permissions, *editable),
        ),
        Row::ApplyToEnclosed { enabled } => {
            let mut apply = button(tr!("Apply"));
            if *enabled {
                apply = apply.on_press(|app: &mut WindowsApp| {
                    app.send(Message::FileProperties(
                        FilePropertiesMessage::ApplyPermissionsToEnclosedItems,
                    ));
                });
            }
            setting(tr!("Apply to Enclosed Items"), None, apply)
        }
        Row::FolderColor { current, editable } => {
            wide_setting(tr!("Color"), None, color_chips(*current, *editable))
        }
        Row::FolderEmblem { current, editable } => {
            setting(tr!("Emblem"), None, emblem_select(*current, *editable))
        }
        Row::FolderCover {
            note,
            editable,
            removable,
        } => {
            let mut choose = button(tr!("Choose..."));
            if *editable {
                choose = choose.on_press(|app: &mut WindowsApp| {
                    app.send(Message::FileProperties(
                        FilePropertiesMessage::FolderCoverRequested,
                    ));
                });
            }
            let remove = style_button(tr!("Remove"), *removable, FolderStyleEdit::Cover(None));
            trailing_setting(
                tr!("Cover"),
                note.clone().map(Note::Hint),
                row![choose, remove].gap(6.0),
            )
        }
        Row::FolderReset { enabled } => setting(
            tr!("Reset style"),
            None,
            style_button(tr!("Reset"), *enabled, FolderStyleEdit::Clear),
        ),
    }
}

/// 左边名字，右边灰字的值：贴着右边，长了在剩下的宽度里折行；能选、能复制。比有控件的行矮：一串值读起来
/// 不散。
fn value_row(label: &str, value: &str, counting: bool) -> Item {
    let counting = counting.then(|| progress_ring(None).size(14.0).into());
    let words = row![
        text(label.to_owned()),
        tondo_ui::space(tondo_ui::fill(), 0),
        tondo_ui::paragraph(value.to_owned())
            .size(TextSize::Caption)
            .tone(Tone::Muted)
            .width(tondo_ui::Length::Hug),
    ];
    let words = words.gap(6.0).align(Align::Center).width(tondo_ui::fill());
    let line = row![words, reveal(counting).gap(6.0)]
        .align(Align::Center)
        .padding(tondo_ui::Edges::symmetric(
            VALUE_ROW_PADDING,
            crate::tondo_windows::page::ROW_INSET,
        ))
        .width(tondo_ui::fill());
    Item::from(line).key(label)
}

/// 读、写、执行：开着的是选中的样子；正在保存时都点不了，免得两次 chmod 交错。
fn access_chips(
    class: FilePropertiesPermissionClass,
    permissions: PermissionSpread,
    editable: bool,
) -> Item {
    let chips = FilePropertiesPermissionAccess::ALL
        .into_iter()
        .map(|access| {
            let mut each = match permissions.holders(class, access) {
                PermissionHolders::All => chip(access.label(), true),
                PermissionHolders::Some => mixed_chip(access.label()),
                PermissionHolders::None => chip(access.label(), false),
            };
            if editable {
                each = each.on_toggle(move |app: &mut WindowsApp, _| {
                    app.send(Message::FileProperties(
                        FilePropertiesMessage::PermissionToggled(class, access),
                    ));
                });
            }
            each.into()
        });
    row(chips.collect()).gap(4.0).into()
}

/// 第一个是默认颜色（跟着主题），其余每种标签色一个，前面一个这种颜色的点。
fn color_chips(current: Option<Option<TagColor>>, editable: bool) -> Item {
    let mut chips = vec![color_chip(
        tr!("Default"),
        None,
        current == Some(None),
        editable,
    )];
    chips.extend(TagColor::ALL.into_iter().map(|color| {
        color_chip(
            color.label(),
            Some(color),
            current == Some(Some(color)),
            editable,
        )
    }));
    wrap(chips).gap(6.0).into()
}

fn color_chip(label: String, color: Option<TagColor>, chosen: bool, editable: bool) -> Item {
    let mut each = chip(label, chosen);
    if let Some(color) = color {
        each = each.dot(tag_dot(color));
    }
    if editable {
        each = each.on_toggle(move |app: &mut WindowsApp, _| {
            app.send(style_message(FolderStyleEdit::Color(color)));
        });
    }
    each.into()
}

/// 小图标：一个下拉框，第一项是不要。几个文件夹一起改时没有「当前」，显示第一项。
fn emblem_select(current: Option<Option<FolderEmblem>>, editable: bool) -> Item {
    let names =
        std::iter::once(tr!("No emblem")).chain(FolderEmblem::ALL.into_iter().map(emblem_label));
    let selected = match current {
        Some(Some(emblem)) => FolderEmblem::ALL
            .iter()
            .position(|each| *each == emblem)
            .map_or(0, |index| index + 1),
        _ => 0,
    };
    let mut choose = select(names, selected).width(tondo_ui::fill());
    if editable {
        choose = choose.on_select(|app: &mut WindowsApp, index| {
            let emblem = index
                .checked_sub(1)
                .and_then(|index| FolderEmblem::ALL.get(index).copied());
            app.send(style_message(FolderStyleEdit::Emblem(emblem)));
        });
    }
    choose.into()
}

fn style_button(
    label: String,
    enabled: bool,
    edit: FolderStyleEdit,
) -> tondo_ui::Button<WindowsApp> {
    let each = button(label);
    if !enabled {
        return each;
    }
    each.on_press(move |app: &mut WindowsApp| app.send(style_message(edit.clone())))
}

fn style_message(edit: FolderStyleEdit) -> Message {
    Message::FileProperties(FilePropertiesMessage::FolderStyleEdited(edit))
}

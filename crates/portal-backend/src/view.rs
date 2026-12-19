//! 选择窗口视图：导航栏（上级 + 面包屑 + 过滤器）、SaveFile 文件名输入
//! 与确认栏、目录列表。纯展示，交互全部转成 `SessionMessage`。
//!
//! 视觉词汇（颜色角色、图标、按钮/行/滚动条/输入框样式）全部来自共享
//! crate `bennu-theme`，与主程序消费同一份活动主题，保证两个进程的
//! FileChooser 窗口看起来是同一个应用。

use bennu_localization::tr;
use bennu_theme::smooth_scroll::{smooth_scroll, SmoothScroll};
use bennu_theme::styles::muted_text_color;
use iced::widget::Space;
use iced::widget::{column, container, row, text};
use iced::{alignment, Element, Length, Size, Theme};

use crate::picker_request::PickerKind;
use crate::picker_session::conversion::{ImageSize, PhotoLocation, SHRUNK_LONG_EDGE};
use crate::picker_session::marquee::AreaPoint;
use crate::picker_session::scrollbar::scroll_axis;
use crate::picker_session::{
    DirectoryListing, PickerSession, PickerViewMode, SelectionGesture, SessionMessage,
    SessionScrollRegion,
};
use crate::{Message, PickerDaemon};
use bennu_preview::window_shell::{split_window, HeaderBar, SplitPane};
use bennu_theme::controls::check_box;
use bennu_theme::controls::dropdown;
use bennu_theme::controls::{normal_button, suggested_button};
use bennu_theme::controls::{text_field, TextField};
use bennu_theme::file_icons::FileIconStyle;
use bennu_theme::typography::CAPTION_SIZE;
use iced::window;

mod address_bar;
mod columns;
mod context_menu;
mod entry_icon;
mod icon_grid;
mod list;
mod phone_receive;
mod preview_window;
mod sidebar;
mod window_frame;

pub(crate) use address_bar::{address_input_id, new_folder_input_id, search_input_id};
pub(crate) use preview_window::preview_window_view;

/// 每请求窗口的初始尺寸。
pub(crate) fn window_size() -> Size {
    // 列表四列按主程序默认列宽放得下（侧栏 180 + 名称 320 + 修改时间 168 + 大小、类型各 96）。
    Size::new(960.0, 640.0)
}

pub(crate) fn window_min_size() -> Size {
    Size::new(640.0, 420.0)
}

/// 滚动区套上框选：空白处按下拖动画框（框到的选中由会话按几何算）。
fn with_marquee(
    session: &PickerSession,
    region: SessionScrollRegion,
    content: Element<'static, SessionMessage>,
) -> Element<'static, SessionMessage> {
    let rectangle = session
        .marquee_rectangle(region)
        .map(|[x, y, width, height]| {
            iced::Rectangle::new(iced::Point::new(x, y), Size::new(width, height))
        });
    let area_point = |point: iced::Point| AreaPoint {
        x: point.x,
        y: point.y,
    };
    let area = bennu_theme::marquee_area::marquee_area(
        content,
        rectangle,
        move |at| SessionMessage::MarqueePressed {
            region,
            at: area_point(at),
            // 手势由 main 按修饰键合成（Ctrl = 加在原来的选中上）。
            gesture: SelectionGesture::Replace,
        },
        move |at| SessionMessage::MarqueeDragged {
            region,
            at: area_point(at),
        },
        SessionMessage::MarqueeReleased,
    );
    // 空白处右键：条目上的右键被条目自己接走了，到这里的都是空白。位置由 main 按指针填。
    iced::widget::mouse_area(area)
        .on_right_press(SessionMessage::BlankRightClicked {
            at: AreaPoint { x: 0.0, y: 0.0 },
        })
        .into()
}

/// 区域的惯性滚动：滚轮在控件里按帧推进，不经过会话；先 `capture` 内容、放进
/// `scrollable`，再 `drive` 这个滚动区。
fn smooth_scroll_for(region: SessionScrollRegion) -> SmoothScroll<'static, SessionMessage> {
    smooth_scroll(scroll_axis(region))
}

/// 选择窗：侧栏（顶栏写对话框标题）+ 内容（顶栏是导航与地址栏，下面是列表和
/// 确认栏），与主程序同一套嵌入式外壳。
pub(crate) fn picker_window_view<'a>(
    daemon: &'a PickerDaemon,
    session: &PickerSession,
    window: window::Id,
) -> Element<'a, Message> {
    let to_window = move |message| Message::Session(window, message);
    let emit = |message| message;
    let icons = daemon.look.file_icon_style;
    let body = column![
        listing_body(session, icons, emit),
        confirm_footer(session, emit)
    ];
    let window_content = split_window(
        SplitPane {
            header: HeaderBar::new().title(session_window_title(session)),
            body: sidebar::sidebar_panel(session, icons).map(to_window),
        },
        SplitPane {
            header: HeaderBar::new()
                .center(address_bar::navigation_bar(session, emit).map(to_window)),
            body: Element::from(body).map(to_window),
        },
        session.sidebar_width(),
        &window_frame::window_shell(daemon, window),
    );
    // 右键菜单、改名小框盖在整个窗口上面。
    match context_menu::context_layer(session) {
        Some(layer) => iced::widget::stack![window_content, layer.map(to_window)].into(),
        None => window_content,
    }
}

/// 窗口标题：调用方显式传入 title 则跟随，空缺时回落模式默认标题。
/// 协议规定 title 仅作显示，不参与任何选择语义。
pub(crate) fn session_window_title(session: &PickerSession) -> String {
    session
        .title()
        .map(str::to_string)
        .unwrap_or_else(|| session.kind().default_title())
}

/// 中文等非 ASCII 文案需要 Advanced shaping（与主程序 typography 同规则）。
fn readable_label(label: String) -> iced::widget::Text<'static, Theme> {
    let needs_advanced_shaping = !label.is_ascii();
    let label = text(label);
    if needs_advanced_shaping {
        label.shaping(iced::widget::text::Shaping::Advanced)
    } else {
        label
    }
}

/// 内容区：读取中（稍等才出现的等待提示，瞬间读完就不闪）、读取失败（居中两行灰字），读到了按视图画；
/// 空文件夹的提示由各视图自己放（列表在表头下面）。与主程序同。
fn listing_body(
    session: &PickerSession,
    icons: FileIconStyle,
    emit: impl Fn(SessionMessage) -> SessionMessage + Clone + 'static,
) -> Element<'static, SessionMessage> {
    // 「从手机接收」开着时占住文件区。
    let body = phone_receive::phone_receive_panel(session, emit.clone())
        .unwrap_or_else(|| listing_content(session, icons, emit));
    container(body)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(|theme: &Theme| {
            let colors = bennu_theme::ui_colors(theme);
            container::Style {
                // 条纹偶数行画的就是 background：面板底色必须同为
                // background，偶数行才能像主应用一样隐形（凹槽色会让
                // 每一行都变成可见的盒子）。
                background: Some(colors.background.into()),
                ..container::Style::default()
            }
        })
        .into()
}

fn listing_content(
    session: &PickerSession,
    icons: FileIconStyle,
    emit: impl Fn(SessionMessage) -> SessionMessage + Clone + 'static,
) -> Element<'static, SessionMessage> {
    match session.listing() {
        DirectoryListing::Pending => {
            bennu_preview::delayed_waiting_hint(match session.location() {
                crate::picker_session::PickerLocation::Search(_) => tr!("Searching..."),
                _ => tr!("Reading the folder..."),
            })
        }
        DirectoryListing::Failed(details) => container(
            column![
                centered_muted_text(match session.location() {
                    crate::picker_session::PickerLocation::Search(_) => tr!("Search failed"),
                    _ => tr!("Could not open this folder"),
                }),
                centered_muted_text(details.clone()),
            ]
            .spacing(12)
            .align_x(alignment::Horizontal::Center)
            .max_width(420),
        )
        .center(Length::Fill)
        .into(),
        DirectoryListing::Ready(_) => match session.view_mode() {
            PickerViewMode::Icons => icon_grid::icon_grid_body(session, icons, emit),
            PickerViewMode::Columns => columns::columns_body(session, icons, emit),
            PickerViewMode::List => list::list_body(session, icons, emit),
        },
    }
}

/// 一项都没有时的说明（主程序同一句）。
pub(crate) fn empty_message(session: &PickerSession) -> String {
    match session.location() {
        crate::picker_session::PickerLocation::Trash => tr!("Trash is empty"),
        crate::picker_session::PickerLocation::Directory(_) => tr!("No items"),
        crate::picker_session::PickerLocation::Search(_) => tr!("No search results"),
    }
}

fn centered_muted_text(label: String) -> Element<'static, SessionMessage> {
    readable_label(label)
        .size(CAPTION_SIZE)
        .width(Length::Fill)
        .align_x(alignment::Horizontal::Center)
        .style(|theme: &Theme| iced::widget::text::Style {
            color: Some(muted_text_color(theme)),
        })
        .into()
}

/// 改名小框的 widget Id：按请求路径分开。
pub(crate) fn rename_input_id(request_path: &str) -> iced::widget::Id {
    iced::widget::Id::from(format!("portal-rename#{request_path}"))
}

/// 保存名输入框的 widget Id：按请求路径分开，聚焦、选中操作不会落到别的选择窗。
pub(crate) fn save_name_input_id(request_path: &str) -> iced::widget::Id {
    iced::widget::Id::from(format!("portal-save-name#{request_path}"))
}

/// SaveFile 的文件名输入框 / SaveFiles 的只读文件名列表：放在确认栏
/// （与取消/保存同一行），占满按钮左侧空间。
fn save_name_input(
    session: &PickerSession,
    emit: impl Fn(SessionMessage) -> SessionMessage + Clone + 'static,
) -> Option<TextField<'static, SessionMessage>> {
    match session.kind() {
        PickerKind::SaveFile { .. } => Some(
            text_field(&tr!("File name"), session.name_input())
                .id(save_name_input_id(session.request_path()))
                .on_input({
                    let emit = emit.clone();
                    move |value| emit(SessionMessage::NameInputChanged(value))
                })
                .on_submit(emit(SessionMessage::ConfirmPressed))
                .width(Length::Fill),
        ),
        PickerKind::SaveFiles { default_names } => {
            // 只读展示调用方文件名列表：无 on_input 即无回写路径（iced
            // 无 handler 即只读）；名字列表是调用方资产，用户不可改。
            // 宽 Fill 水平滚动应对长列表。
            let names = default_names
                .iter()
                .map(|name| name.to_string_lossy())
                .collect::<Vec<_>>()
                .join(", ");
            Some(text_field("", &names).width(Length::Fill))
        }
        PickerKind::OpenFile { .. } => None,
    }
}

/// pick_list 选项：显示 label、按 value 判等（不按索引，避免标签重复
/// 歧义；设计 C2）。
#[derive(Clone)]
struct ChoiceOption {
    value: String,
    label: String,
}

impl PartialEq for ChoiceOption {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

impl std::fmt::Display for ChoiceOption {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

/// choices 行（确认栏上方，每 choice 独占一行竖排）：非空选项 → 下拉，
/// 空选项（协议 boolean 形态）→ 复选框。
fn choice_rows(
    session: &PickerSession,
    emit: impl Fn(SessionMessage) -> SessionMessage + Clone + 'static,
) -> Option<Element<'static, SessionMessage>> {
    let choices = session.choices();
    if choices.is_empty() {
        return None;
    }
    let mut layout = column![].spacing(6);
    for choice in choices {
        let label = readable_label(choice.label.clone());
        let control: Element<'static, SessionMessage> = if choice.options.is_empty() {
            check_box(choice.selected == "true")
                .on_toggle({
                    let emit = emit.clone();
                    let id = choice.id.clone();
                    move |on| {
                        emit(SessionMessage::ChoiceSelected {
                            id: id.clone(),
                            value: if on { "true" } else { "false" }.to_string(),
                        })
                    }
                })
                .into()
        } else {
            let options: Vec<ChoiceOption> = choice
                .options
                .iter()
                .map(|(value, label)| ChoiceOption {
                    value: value.clone(),
                    label: label.clone(),
                })
                .collect();
            let selected = options
                .iter()
                .find(|option| option.value == choice.selected)
                .cloned();
            let id = choice.id.clone();
            let pick_emit = emit.clone();
            // 与地址栏过滤器下拉同一套默认样式与 13px 字号。
            dropdown(options, selected, move |picked: ChoiceOption| {
                pick_emit(SessionMessage::ChoiceSelected {
                    id: id.clone(),
                    value: picked.value,
                })
            })
            .into()
        };
        layout = layout.push(
            row![label, Space::new().width(Length::Fill), control]
                .spacing(10)
                .align_y(alignment::Vertical::Center),
        );
    }
    Some(layout.into())
}

/// 交出去之前处理文件的状态行（确认栏上方）：处理中（转换格式、去掉拍摄地点）写到第几个并转圈；上次失败
/// 写原因；选中的里面有要先转换的写一句提示。都没有时不占地方。
fn conversion_status(session: &PickerSession) -> Option<Element<'static, SessionMessage>> {
    if let Some((finished, total)) = session.conversion_progress() {
        return Some(
            row![
                bennu_theme::controls::spinner(14.0),
                readable_label(tr!(
                    "Preparing %1 of %2...",
                    (finished + 1).min(total),
                    total
                )),
            ]
            .spacing(8)
            .align_y(alignment::Vertical::Center)
            .into(),
        );
    }
    if let Some(reason) = session.conversion_failure() {
        return Some(
            container(readable_label(reason.to_owned()))
                .width(Length::Fill)
                .padding([8, 12])
                .style(bennu_theme::styles::error_notification_style)
                .into(),
        );
    }
    let pending = session.pending_conversions();
    let first = pending.first()?;
    Some(
        readable_label(tr!(
            "Selected files will be converted to %1 first",
            first.extension().to_ascii_uppercase()
        ))
        .style(|theme: &Theme| iced::widget::text::Style {
            color: Some(muted_text_color(theme)),
        })
        .into(),
    )
}

/// 解锁加密分区：放在确认栏上方，和覆盖确认同一处（选择窗没有模态框）。
fn unlock_form(
    unlock: &bennu_sidebar::EncryptedUnlock,
    emit: impl Fn(SessionMessage) -> SessionMessage + Clone + 'static,
) -> Element<'static, SessionMessage> {
    let mut passphrase = text_field(&tr!("Password"), unlock.passphrase().as_str())
        .secure(true)
        .width(Length::Fill);
    let mut remember = check_box(unlock.remembers()).label(tr!("Remember password"));
    let mut submit = suggested_button(readable_label(if unlock.is_unlocking() {
        tr!("Unlocking...")
    } else {
        tr!("Unlock")
    }));
    if !unlock.is_unlocking() {
        let changed = emit.clone();
        let toggled = emit.clone();
        passphrase = passphrase
            .on_input(move |text| {
                changed(SessionMessage::UnlockPassphraseChanged(
                    bennu_sidebar::Passphrase::new(text),
                ))
            })
            .on_submit(emit(SessionMessage::UnlockSubmitted));
        remember = remember
            .on_toggle(move |remember| toggled(SessionMessage::UnlockRememberToggled(remember)));
    }
    if unlock.can_submit() {
        submit = submit.on_press(emit(SessionMessage::UnlockSubmitted));
    }
    let cancel = normal_button(readable_label(tr!("Cancel")))
        .on_press(emit(SessionMessage::UnlockCancelled));
    let mut form = column![
        readable_label(unlock.title()),
        row![passphrase, remember, cancel, submit]
            .spacing(10)
            .align_y(alignment::Vertical::Center),
    ]
    .spacing(6);
    if let Some(problem) = unlock.problem() {
        form = form.push(readable_label(problem.to_owned()));
    }
    container(form)
        .width(Length::Fill)
        .padding([8, 12])
        .style(bennu_theme::styles::context_menu_style)
        .into()
}

fn confirm_footer(
    session: &PickerSession,
    emit: impl Fn(SessionMessage) -> SessionMessage + Clone + 'static,
) -> Element<'static, SessionMessage> {
    let mut layout = column![].spacing(8);

    // choices 行在最上（表单字段优先于动作确认条）。
    if let Some(rows) = choice_rows(session, emit.clone()) {
        layout = layout.push(rows);
    }

    if let Some(unlock) = &session.sidebar().unlock {
        layout = layout.push(unlock_form(unlock, emit.clone()));
    }

    if let Some(status) = conversion_status(session) {
        layout = layout.push(status);
    }

    let overwrite_targets = session.overwrite_targets();
    if overwrite_targets.len() == 1 {
        let target = &overwrite_targets[0];
        layout = layout.push(
            container(
                row![
                    readable_label(tr!(
                        "“%1” already exists. Overwrite it?",
                        target
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    )),
                    Space::new().width(Length::Fill),
                    normal_button(readable_label(tr!("Choose Another Name")))
                        .on_press(emit(SessionMessage::OverwriteDeclined)),
                ]
                .spacing(10)
                .align_y(alignment::Vertical::Center),
            )
            .width(Length::Fill)
            .padding([8, 12])
            .style(bennu_theme::styles::error_notification_style),
        );
    } else if overwrite_targets.len() > 1 {
        // SaveFiles 批量冲突：列出数量而不是逐个文件名（重命名逐个改
        // 名不在本期范围）。
        layout = layout.push(
            container(
                row![
                    readable_label(tr!(
                        "%1 files already exist. Overwrite them?",
                        overwrite_targets.len()
                    )),
                    Space::new().width(Length::Fill),
                    normal_button(readable_label(tr!("Cancel")))
                        .on_press(emit(SessionMessage::OverwriteDeclined)),
                ]
                .spacing(10)
                .align_y(alignment::Vertical::Center),
            )
            .width(Length::Fill)
            .padding([8, 12])
            .style(bennu_theme::styles::error_notification_style),
        );
    }

    let mut footer = row![].spacing(8).align_y(alignment::Vertical::Center);
    // SaveFile：文件名输入框占满左侧，取消/保存贴右边。选文件时选中了照片，左边是去掉拍摄地点的勾选框。
    if let Some(input) = save_name_input(session, emit.clone()) {
        footer = footer.push(input);
    } else {
        if session.offers_photo_options() {
            let chosen = emit.clone();
            footer = footer.push(
                check_box(session.photo_location() == PhotoLocation::Remove)
                    .label(tr!("Remove the photo location"))
                    .on_toggle(move |remove| {
                        chosen(SessionMessage::PhotoLocationChosen(if remove {
                            PhotoLocation::Remove
                        } else {
                            PhotoLocation::Keep
                        }))
                    }),
            );
            let chosen = emit.clone();
            footer = footer.push(bennu_theme::controls::tooltip(
                check_box(session.image_size() == ImageSize::Shrunk)
                    .label(tr!("Shrink large images"))
                    .on_toggle(move |shrink| {
                        chosen(SessionMessage::ImageSizeChosen(if shrink {
                            ImageSize::Shrunk
                        } else {
                            ImageSize::Original
                        }))
                    }),
                readable_label(tr!(
                    "Images longer than %1 pixels are handed over as smaller copies; the originals stay as they are",
                    SHRUNK_LONG_EDGE
                )),
                iced::widget::tooltip::Position::Top,
            ));
        }
        footer = footer.push(Space::new().width(Length::Fill));
    }

    // 过滤器下拉在文件名框与取消按钮之间（仅多规则时显示，与 GTK 一致）；
    // 单规则/无规则不渲染，激活规则只随响应 current_filter 回传。
    if session.filters().len() > 1 {
        let labels: Vec<String> = session
            .filters()
            .iter()
            .map(|rule| rule.name.clone())
            .collect();
        let known_labels = labels.clone();
        let current = Some(session.active_filter_label());
        let pick_emit = emit.clone();
        footer = footer.push(dropdown(
            labels,
            current,
            move |picked: String| match known_labels.iter().position(|label| *label == picked) {
                Some(rule) => pick_emit(SessionMessage::FilterSelected { rule }),
                None => pick_emit(SessionMessage::FilterSelectionIgnored),
            },
        ));
    }

    let cancel =
        normal_button(readable_label(tr!("Cancel"))).on_press(emit(SessionMessage::DismissPressed));

    let mut confirm = suggested_button(readable_label(session.accept_button_label()));
    if session.can_confirm() {
        confirm = confirm.on_press(emit(SessionMessage::ConfirmPressed));
    }

    footer = footer.push(cancel).push(confirm);
    layout = layout.push(footer);

    // 确认栏与内容之间一条细线（主程序面板分隔同色），栏内留白与主程序对话框按钮行同量。
    column![
        container(Space::new().height(Length::Fixed(1.0)))
            .width(Length::Fill)
            .style(|theme: &Theme| container::Style {
                background: Some(bennu_theme::styles::subtle_border_color(theme).into()),
                ..container::Style::default()
            }),
        container(layout).width(Length::Fill).padding([10, 12]),
    ]
    .into()
}

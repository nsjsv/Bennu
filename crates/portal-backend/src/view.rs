//! 选择窗口视图：导航栏（上级 + 面包屑 + 过滤器）、SaveFile 文件名输入
//! 与确认栏、目录列表。纯展示，交互全部转成 `SessionMessage`。
//!
//! 视觉词汇（颜色角色、图标、按钮/行/滚动条/输入框样式）全部来自共享
//! crate `bennu-theme`，与主程序消费同一份活动主题，保证两个进程的
//! FileChooser 窗口看起来是同一个应用。

use bennu_preview::entry_icons::file_entry_icon_symbol;
use bennu_preview::formatting::format_file_size;
use bennu_theme::icons::rotated_chevron_right_view;
use bennu_theme::scroll_report::report_scroll;
use bennu_theme::scrollbar::{enhanced_scrollbar, ScrollbarAxis};
use bennu_theme::smooth_scroll::{smooth_scroll, SmoothScroll};
use bennu_theme::styles::{
    enhanced_scrollbar_style, enhanced_vertical_scrollbar_direction, hovered_row_style,
    list_row_style, muted_icon_svg_style, muted_text_color, selected_icon_svg_style,
    selected_row_style, transparent_icon_button_style,
};
use bennu_theme::ui_colors;
use file_core::entry::FileKind;
use file_core::MediaByName;
use iced::widget::{button, column, container, mouse_area, row, scrollable, text};
use iced::widget::{image, Space};
use iced::{alignment, Color, Element, Length, Padding, Size, Theme};

use crate::picker_request::PickerKind;
use crate::picker_session::scrollbar::{scroll_axis, scroll_id, scrollbar_report};
use crate::picker_session::{
    DirectoryListing, PickerRow, PickerSession, PickerViewMode, SessionMessage,
    SessionScrollRegion, LIST_ROW_HEIGHT, LIST_ROW_SPACING,
};
use crate::{Message, PickerDaemon};
use bennu_preview::window_shell::{split_window, HeaderBar, SplitPane};
use bennu_theme::controls::check_box;
use bennu_theme::controls::dropdown;
use bennu_theme::controls::{text_field, TextField};
use bennu_theme::controls::{normal_button, suggested_button};
use bennu_theme::typography::{BODY_SIZE, BOLD, HEADING_SIZE};
use iced::window;

mod address_bar;
mod columns;
mod icon_grid;
mod preview_window;
mod sidebar;
mod window_frame;

pub(crate) use address_bar::address_input_id;
pub(crate) use preview_window::preview_window_view;

/// 每请求窗口的初始尺寸。
pub(crate) fn window_size() -> Size {
    Size::new(820.0, 560.0)
}

pub(crate) fn window_min_size() -> Size {
    Size::new(640.0, 420.0)
}

/// 子级行相对父级的缩进。
const EXPANSION_INDENT: f32 = 16.0;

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
    let body = column![
        listing_body(session, &daemon.look.theme, emit),
        confirm_footer(session, emit),
    ]
    .spacing(10)
    .padding(Padding {
        top: 0.0,
        right: 10.0,
        bottom: 10.0,
        left: 10.0,
    });
    split_window(
        SplitPane {
            header: HeaderBar::new().title(session_window_title(session)),
            body: sidebar::sidebar_panel(session).map(to_window),
        },
        SplitPane {
            header: HeaderBar::new()
                .center(address_bar::navigation_bar(session, emit).map(to_window)),
            body: Element::from(body).map(to_window),
        },
        session.sidebar_width(),
        &window_frame::window_shell(daemon, window),
    )
}

/// 窗口标题：调用方显式传入 title 则跟随，空缺时回落模式默认标题。
/// 协议规定 title 仅作显示，不参与任何选择语义。
pub(crate) fn session_window_title(session: &PickerSession) -> String {
    session
        .title()
        .map(str::to_string)
        .unwrap_or_else(|| session.kind().default_title().to_string())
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

fn listing_body(
    session: &PickerSession,
    theme: &Theme,
    emit: impl Fn(SessionMessage) -> SessionMessage + Clone + 'static,
) -> Element<'static, SessionMessage> {
    let body: Element<'static, SessionMessage> = match session.listing() {
        DirectoryListing::Pending => {
            centered_hint("正在读取目录…", BODY_SIZE, muted_text_color(theme))
        }
        DirectoryListing::Failed(details) => container(
            column![
                readable_label("目录读取失败".to_string())
                    .size(HEADING_SIZE)
                    .font(BOLD)
                    .color(ui_colors(theme).error),
                readable_label(details.clone()).color(muted_text_color(theme)),
            ]
            .spacing(6),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(alignment::Horizontal::Center)
        .padding(24)
        .into(),
        DirectoryListing::Ready(_) => {
            if session.rows().is_empty() {
                centered_hint("空目录", BODY_SIZE, muted_text_color(theme))
            } else {
                // 视图分派：列表/网格/多栏滚动接线同一套（区域、惯性、
                // 滚动条），仅行几何不同。
                match session.view_mode() {
                    PickerViewMode::Icons => icon_grid::icon_grid_body(session, emit),
                    PickerViewMode::Columns => columns::columns_body(session, emit),
                    PickerViewMode::List => list_body(session, theme, emit),
                }
            }
        }
    };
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
        .padding(6)
        .into()
}

/// 列表视图主体：逐行渲染（访达展开语义）+ 竖向滚动接线。
fn list_body(
    session: &PickerSession,
    theme: &Theme,
    emit: impl Fn(SessionMessage) -> SessionMessage + Clone + 'static,
) -> Element<'static, SessionMessage> {
    let region = SessionScrollRegion::List;
    let mut list = column![].spacing(LIST_ROW_SPACING);
    for (index, row) in session.rows().iter().enumerate() {
        list = list.push(entry_row(
            index,
            row,
            session,
            theme,
            session.row_highlighted(index),
            session.hovered_index() == Some(index),
            emit.clone(),
        ));
    }
    let smooth = smooth_scroll_for(region);
    let list_scroller = scrollable(smooth.capture(list))
        .id(scroll_id(session.request_path(), region))
        .width(Length::Fill)
        .height(Length::Fill)
        .direction(enhanced_vertical_scrollbar_direction())
        .style(enhanced_scrollbar_style);
    report_scroll(
        smooth.drive(enhanced_scrollbar(list_scroller, ScrollbarAxis::Vertical)),
        session.scroll_quiet(region),
        scrollbar_report(region),
    )
}

fn centered_hint(label: &str, size: f32, color: Color) -> Element<'static, SessionMessage> {
    container(readable_label(label.to_string()).size(size).color(color))
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .into()
}

fn entry_row(
    index: usize,
    row: &PickerRow,
    session: &PickerSession,
    theme: &Theme,
    selected: bool,
    hovered: bool,
    emit: impl Fn(SessionMessage) -> SessionMessage + Clone + 'static,
) -> Element<'static, SessionMessage> {
    let entry = &row.entry;
    let icon_tone = if selected {
        selected_icon_svg_style()
    } else {
        muted_icon_svg_style()
    };
    // 图片行有就绪缩略图时用行内 PNG 替换类型图标（18×18 与图标槽同
    // 尺寸；image 默认 ContentFit::Contain 保持纵横比）。句柄只持路径不驻留
    // 像素，每帧重建成本可忽略。
    let icon: Element<'static, SessionMessage> = if entry.kind() == FileKind::File
        && matches!(entry.media_by_name(), MediaByName::Image(_))
    {
        match session.thumbnail_ready(entry.path()) {
            Some(cached) => image(cached.image_handle())
                .width(Length::Fixed(18.0))
                .height(Length::Fixed(18.0))
                .into(),
            // 未就绪/失败 backoff 期间保持类型图标占位。
            None => file_entry_icon_symbol(entry.kind(), entry.name())
                .view(18.0)
                .style(icon_tone)
                .into(),
        }
    } else {
        file_entry_icon_symbol(entry.kind(), entry.name())
            .view(18.0)
            .style(icon_tone)
            .into()
    };

    let meta = match entry.kind() {
        FileKind::Directory => "文件夹".to_string(),
        _ => format_file_size(entry.metadata().len),
    };

    // 目录行首的展开开关（访达列表语义）：箭头随自身展开进度旋转，
    // 收起时同步转回；文件行用等宽占位保证名称列对齐。
    let disclosure: Element<'static, SessionMessage> = if entry.kind() == FileKind::Directory {
        button(rotated_chevron_right_view(row.expand_progress * 90.0, 12.0).style(icon_tone))
            .padding(2.0)
            .style(transparent_icon_button_style)
            .on_press(emit(SessionMessage::EntryExpandToggled { index }))
            .into()
    } else {
        Space::new()
            .width(Length::Fixed(16.0))
            .height(Length::Fixed(12.0))
            .into()
    };

    let mut content = row![].spacing(10).align_y(alignment::Vertical::Center);
    content = content.push(disclosure);
    content = content.push(icon);
    content = content.push(readable_label(entry.name().to_string_lossy().into_owned()));
    content = content.push(Space::new().width(Length::Fill));
    content = content.push(readable_label(meta).color(muted_text_color(theme)));

    // 条纹是常态底色（与主应用同一份实现），选中/悬停态在其上覆盖。
    let stripe_style = list_row_style(row.depth, index);
    let style = move |theme: &Theme| {
        if selected {
            selected_row_style(theme)
        } else if hovered {
            hovered_row_style(theme)
        } else {
            stripe_style(theme)
        }
    };

    let depth_indent = row.depth as f32 * EXPANSION_INDENT;
    let row_surface = mouse_area(
        container(content)
            .width(Length::Fill)
            .height(Length::Fixed(LIST_ROW_HEIGHT))
            .center_y(Length::Fixed(LIST_ROW_HEIGHT))
            .padding(Padding::new(0.0).left(6.0 + depth_indent).right(6.0))
            .style(style),
    )
    .on_enter(emit(SessionMessage::EntryHovered { index: Some(index) }))
    .on_exit(emit(SessionMessage::EntryHovered { index: None }))
    .on_press(emit(SessionMessage::EntryClicked {
        index,
        ctrl: false,
        shift: false,
    }))
    .on_double_click(emit(SessionMessage::EntryDoubleClicked { index }));

    // 展开动画中行高按祖先级联进度裁剪；完成后走普通路径，避免
    // 浮点残差让满高行底部留缝。
    if row.height_progress >= 1.0 {
        row_surface.into()
    } else {
        container(row_surface)
            .width(Length::Fill)
            .height(Length::Fixed(
                LIST_ROW_HEIGHT * row.height_progress.clamp(0.0, 1.0),
            ))
            .clip(true)
            .into()
    }
}

/// SaveFile 的文件名输入框 / SaveFiles 的只读文件名列表：放在确认栏
/// （与取消/保存同一行），占满按钮左侧空间。
fn save_name_input(
    session: &PickerSession,
    emit: impl Fn(SessionMessage) -> SessionMessage + Clone + 'static,
) -> Option<TextField<'static, SessionMessage>> {
    match session.kind() {
        PickerKind::SaveFile { .. } => Some(
            text_field("文件名", session.name_input())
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
            let names = default_names.join(", ");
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

/// 解锁加密分区：放在确认栏上方，和覆盖确认同一处（选择窗没有模态框）。
fn unlock_form(
    unlock: &bennu_sidebar::EncryptedUnlock,
    emit: impl Fn(SessionMessage) -> SessionMessage + Clone + 'static,
) -> Element<'static, SessionMessage> {
    let mut passphrase = text_field(
        &bennu_localization::tr!("Password"),
        unlock.passphrase().as_str(),
    )
    .secure(true)
    .width(Length::Fill);
    let mut remember =
        check_box(unlock.remembers()).label(bennu_localization::tr!("Remember password"));
    let mut submit = suggested_button(readable_label(if unlock.is_unlocking() {
        bennu_localization::tr!("Unlocking...")
    } else {
        bennu_localization::tr!("Unlock")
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
    let cancel = normal_button(readable_label("取消".to_string()))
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

    let overwrite_targets = session.overwrite_targets();
    if overwrite_targets.len() == 1 {
        let target = &overwrite_targets[0];
        layout = layout.push(
            container(
                row![
                    readable_label(format!(
                        "“{}” 已存在，确认覆盖？",
                        target
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    )),
                    Space::new().width(Length::Fill),
                    normal_button(readable_label("换个名字".to_string()))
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
                    readable_label(format!(
                        "{} 个文件已存在，确认覆盖？",
                        overwrite_targets.len()
                    )),
                    Space::new().width(Length::Fill),
                    normal_button(readable_label("取消".to_string()))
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
    // SaveFile：文件名输入框占满左侧，取消/保存贴右边。
    if let Some(input) = save_name_input(session, emit.clone()) {
        footer = footer.push(input);
    } else {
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

    let cancel = normal_button(readable_label("取消".to_string()))
        .on_press(emit(SessionMessage::DismissPressed));

    let mut confirm = suggested_button(readable_label(session.accept_button_label()));
    if session.can_confirm() {
        confirm = confirm.on_press(emit(SessionMessage::ConfirmPressed));
    }

    footer = footer.push(cancel).push(confirm);
    layout = layout.push(footer);

    container(layout).width(Length::Fill).into()
}

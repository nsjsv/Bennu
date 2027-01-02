//! 设置、属性这些窗口里一页的排法：一页一组组往下排；组有个小标题（可以没有），下面一行一项，左边名字和一行灰字说明，
//! 右边控件。不画卡片框；组里项和项之间一条细线，组和组之间靠留白分开。

use std::rc::Rc;

use tondo::{Color, FontWeight};
use tondo_ui::{
    choice_row, column, container, dots, gathering, icon, icon_button, item, row, rule, segmented,
    select, space, spotlight, swap, text, tooltip, unfold, Align, Dot, Edges, Element, Icon,
    Spotlight, TextSize, Tone,
};

use super::app::WindowsApp;
use super::settings::SettingPlace;
use crate::model::Message;

/// 组间距、最矮的行高（逻辑像素）。
const GROUP_GAP: f32 = 30.0;
/// 行里的字离行边多远：能点的行悬停时的底比字宽出这么多，其余的行也照这样缩进，字才对齐。
pub(super) const ROW_INSET: f32 = 12.0;
const ROW_HEIGHT: f32 = 44.0;
/// 右边控件那一栏多宽：下拉框、输入框占满它，左边都对齐；开关、分段这些贴着右边。
const CONTROL_WIDTH: f32 = 260.0;
/// 一排颜色里每个圆点多大，两个之间多少（逻辑像素）：九个刚好占满右边那一栏。
const COLOR_DOT: f32 = 16.0;
const COLOR_GAP: f32 = 3.0;

pub(super) type Item = Element<WindowsApp>;

/// 名字下面那行小字：平常是灰的说明，出了问题（路径不对、端口被占）是红的。
#[derive(Clone, Debug, PartialEq, Hash)]
pub(crate) enum Note {
    Hint(String),
    Error(String),
}

impl Note {
    pub(super) fn view(&self) -> Item {
        let (words, tone) = match self {
            Note::Hint(words) => (words, Tone::Muted),
            Note::Error(words) => (words, Tone::Danger),
        };
        // 说明长了折行，不截掉。
        tondo_ui::paragraph(words.clone())
            .size(TextSize::Caption)
            .tone(tone)
            .width(tondo_ui::fill())
            .into()
    }
}

/// 内容离纸边多远：和页里的组对齐。
pub(super) const SHEET_INSET: f32 = 36.0;

/// 一页：顶上浮着 `header` 那一条（标题、按钮），下面一组组往下排，长了能滚、从那一条的毛玻璃底下过。字离纸的
/// 左右两边一样远（扣掉行的缩进、右边滚动条那一条）。
pub(super) fn sheet(header: Item, groups: Vec<Item>) -> Item {
    let page = tondo_ui::scroll(
        container(gathering(groups).gap(GROUP_GAP))
            .padding(Edges {
                left: SHEET_INSET - ROW_INSET,
                right: SHEET_INSET - ROW_INSET - tondo_ui::SCROLL_GUTTER,
                top: 8.0,
                bottom: SHEET_INSET,
            })
            .width(tondo_ui::fill()),
    )
    .header(header);
    container(page)
        .background(Tone::Sheet)
        .width(tondo_ui::fill())
        .height(tondo_ui::fill())
        .into()
}

/// 一组：可以没有小标题（页里头一组常常不用）。组按标题认，多了少了一组时撑开、收起。
pub(super) fn group(title: Option<String>, entries: Vec<Item>) -> Item {
    match title {
        Some(title) => named_group(title.clone(), under(vec![heading(title)], entries)),
        None => under(Vec::new(), entries),
    }
}

/// 小标题下面还有一段灰字说明这一组是什么的一组。说明跟着标题，和第一项之间不画线。
pub(super) fn described_group(title: String, caption: String, entries: Vec<Item>) -> Item {
    let group = under(vec![heading(title.clone()), described(caption)], entries);
    named_group(title, group)
}

/// 一组亮起来时底往上下多垫多少：小标题自己不留白。
const GROUP_LIGHT_SPILL: f32 = 6.0;

/// 一组、一行按名字认；设置里搜到、跳过来的正是它时亮一下。
fn named_group(title: String, group: Item) -> Item {
    let lit = lit_when_sought(SettingPlace::Group(title.clone()), group);
    Item::from(lit.spill(GROUP_LIGHT_SPILL)).key(title)
}

pub(super) fn named_row(title: String, line: impl Into<Item>) -> Item {
    Item::from(lit_when_sought(SettingPlace::Row(title.clone()), line)).key(title)
}

fn lit_when_sought(place: SettingPlace, content: impl Into<Item>) -> Spotlight<WindowsApp> {
    spotlight(content, move |app: &WindowsApp| app.seeks(&place))
}

/// 标题下面一项项往下排，项和项之间一条细线，和字一样缩进。项按名字认，多了少了一项时撑开、收起，说明那段也是。
fn under(mut children: Vec<Item>, entries: Vec<Item>) -> Item {
    let entries = gathering(entries).gap(2.0).divided(ROW_INSET);
    children.push(Item::from(entries).key("各项"));
    gathering(children).gap(2.0).into()
}

/// 一项由几行组成（一行和挂在它下面的报错、展开的编辑区、录键的那一行）：线画在项和项之间，不把它们切开。
pub(super) fn entry(rows: Vec<Item>) -> Item {
    gathering(rows).gap(2.0).into()
}

fn heading(title: String) -> Item {
    inset(
        text(title)
            .size(TextSize::Caption)
            .weight(FontWeight::Medium)
            .tone(Tone::Muted),
    )
}

/// 自己排的一块（状态、预览）缩进到和行里的字对齐。
pub(super) fn inset(content: impl Into<Item>) -> Item {
    container(content.into())
        .padding(Edges::symmetric(0.0, ROW_INSET))
        .width(tondo_ui::fill())
        .into()
}

/// 行的上下留白和左右缩进。
fn row_edges(vertical: f32) -> Edges {
    Edges::symmetric(vertical, ROW_INSET)
}

/// 一项和挂在它下面、时有时无的几行（展开的编辑区、录键时多出的一行、选了「自定义」才有的输入框）：下面那几行
/// 竖着展开、收起，下面整页跟着让。和 [`entry`] 一样算一项，线画在项和项之间。
pub(super) fn unfolding(row: Item, below: Option<Item>) -> Item {
    column![row, unfold(below).gap(2.0)]
        .width(tondo_ui::fill())
        .into()
}

/// 挂在一项下面、看着也是一项的一行（自定义启动目录、PIN）：上面带着组里那条线，跟着一起展开、收起，线不会
/// 两条挨着。
pub(super) fn dependent(row: Item) -> Item {
    column![inset(rule()), row]
        .gap(2.0)
        .width(tondo_ui::fill())
        .into()
}

/// 组标题下面一段说明这一组是什么的灰字。
fn described(words: String) -> Item {
    let words = container(Note::Hint(words).view())
        .padding(Edges {
            bottom: 6.0,
            ..row_edges(0.0)
        })
        .width(tondo_ui::fill());
    Item::from(words).key("说明")
}

/// 名字和说明那一列。说明来去时撑开、收起。
fn label(title: String, note: Option<Note>) -> Item {
    label_over(title, note.as_ref().map(Note::view))
}

fn label_over(title: String, note: Option<Item>) -> Item {
    column![text(title), unfold(note).gap(3.0)]
        .width(tondo_ui::fill())
        .into()
}

/// 一行：名字、可选的说明，右边控件占那一栏。开关用 [`trailing_setting`]：名字、说明不用给空着的那一栏让地方。
pub(super) fn setting(title: String, note: Option<Note>, control: impl Into<Item>) -> Item {
    // 控件靠右：下拉框、输入框占满那一栏，分段这些贴着右边。
    let line = row![
        label(title.clone(), note),
        space(16, 0),
        container(control.into())
            .align_x(Align::End)
            .align_y(Align::Center)
            .width(CONTROL_WIDTH)
            .named(title.clone()),
        // 撑住最矮的行高：只有一个开关的行和有下拉框的行一样高；说明折了行就跟着长。
        space(0, ROW_HEIGHT),
    ];
    let line = line.align(Align::Center).padding(row_edges(4.0));
    named_row(title, line.width(tondo_ui::fill()))
}

/// 控件比右边那一栏宽的一行（路径输入框、几个键）：名字在上，控件在下面占满。
pub(super) fn wide_setting(title: String, note: Option<Note>, control: impl Into<Item>) -> Item {
    let control = container(control.into()).named(title.clone());
    let lines = column![label(title.clone(), note), control].gap(8.0);
    named_row(title, lines.padding(row_edges(8.0)).width(tondo_ui::fill()))
}

/// 控件按自己的宽贴在右边、名字占剩下的一行（开关、几个键、几个图标按钮）：不受右边那一栏的宽限制。
pub(super) fn trailing_setting(
    title: String,
    note: Option<Note>,
    control: impl Into<Item>,
) -> Item {
    let line = row![
        label(title.clone(), note),
        space(16, 0),
        container(control.into()).named(title.clone()),
        space(0, ROW_HEIGHT)
    ];
    let line = line.align(Align::Center).padding(row_edges(4.0));
    named_row(title, line.width(tondo_ui::fill()))
}

/// 只有一句话的一行（在读、没有东西、出了什么问题）。
pub(super) fn notice(note: Note) -> Item {
    let line = container(note.view()).padding(row_edges(8.0));
    Item::from(line.width(tondo_ui::fill())).key("一句话")
}

/// 整行能点的一行（进二级页、开链接、做一件事）：右边一个小图标说明点了去哪。说明写着做得怎么样了的，换一句时淡过去。
pub(super) fn link(
    title: String,
    note: Option<Note>,
    sign: Icon,
    action: impl Fn(&mut WindowsApp) + 'static,
) -> Item {
    let note = note.map(|note| swap(note.view().key(note)).fading_in().into());
    let line = item(
        row![
            label_over(title.clone(), note),
            space(16, 0),
            icon(sign).size(16.0).tone(Tone::Muted),
            space(0, ROW_HEIGHT),
        ]
        .align(Align::Center)
        .padding(row_edges(4.0))
        .width(tondo_ui::fill()),
    )
    .on_press(action);
    named_row(title, line)
}

/// 名字下面一行灰字、右边不放控件的一行（服务菜单这种只能看的）。
pub(super) fn label_row(title: String, note: Option<Note>) -> Item {
    let line = container(label(title.clone(), note)).padding(row_edges(8.0));
    named_row(title, line.width(tondo_ui::fill()))
}

/// 输入框和后面的小东西（✓、选目录的按钮）隔开多远。
pub(super) const FIELD_GAP: f32 = 6.0;

/// 输入框后面的一串小东西（单位、✓、选目录的按钮），和框对齐成一行。
pub(super) fn field_line(field: Item, trailing: Vec<Item>) -> Item {
    let mut parts = vec![field];
    parts.extend(trailing);
    row(parts)
        .gap(FIELD_GAP)
        .align(Align::Center)
        .width(tondo_ui::fill())
        .into()
}

/// 几项里选一项：每项的值和显示的名字，选的是第几项。快照里放它，界面按它画下拉框或分段。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Choices<T> {
    options: Vec<(T, String)>,
    selected: usize,
}

impl<T: Clone + PartialEq + 'static> Choices<T> {
    /// `selected` 不在 `values` 里时补在最后（配置里写着一个现在装不上的终端、字体）。
    pub(super) fn new(
        values: impl IntoIterator<Item = T>,
        label: impl Fn(&T) -> String,
        selected: &T,
    ) -> Self {
        let mut options: Vec<(T, String)> = values
            .into_iter()
            .map(|value| {
                let name = label(&value);
                (value, name)
            })
            .collect();
        let selected = match options.iter().position(|(value, _)| value == selected) {
            Some(index) => index,
            None => {
                options.push((selected.clone(), label(selected)));
                options.len() - 1
            }
        };
        Self { options, selected }
    }

    /// 选着的那个值。
    pub(super) fn selected(&self) -> Option<&T> {
        self.options.get(self.selected).map(|(value, _)| value)
    }

    fn names(&self) -> Vec<String> {
        self.options.iter().map(|(_, name)| name.clone()).collect()
    }

    /// 选了第几项时发给主窗口的消息。
    fn pick(&self, message: impl Fn(T) -> Message + 'static) -> impl Fn(&mut WindowsApp, usize) {
        let values: Rc<Vec<T>> = Rc::new(
            self.options
                .iter()
                .map(|(value, _)| value.clone())
                .collect(),
        );
        move |app: &mut WindowsApp, index| {
            if let Some(value) = values.get(index) {
                app.send(message(value.clone()));
            }
        }
    }

    /// 点开选一项（项多、名字长的）。
    pub(super) fn dropdown(&self, message: impl Fn(T) -> Message + 'static) -> Item {
        select(self.names(), self.selected)
            .on_select(self.pick(message))
            .width(tondo_ui::fill())
            .into()
    }

    /// 并排几段（两三项、名字短的），按字的宽度。
    pub(super) fn segmented(&self, message: impl Fn(T) -> Message + 'static) -> Item {
        segmented(self.names(), self.selected)
            .on_select(self.pick(message))
            .into()
    }

    /// 一排圆点里挑一个颜色，`color_of` 是各项的颜色；指着写名字，选着的那个底下垫一块，换了滑过去。
    pub(super) fn colors(
        &self,
        color_of: impl Fn(&T) -> Color,
        message: impl Fn(T) -> Message,
    ) -> Item {
        let options = self.options.iter().enumerate();
        let buttons = options.map(|(index, (value, name))| {
            let picked = message(value.clone());
            let dot = dots(vec![Dot::Exact(color_of(value))]).size(COLOR_DOT);
            let button = icon_button(Icon::Check)
                .small()
                .picture(dot)
                .chosen_in_row(index == self.selected)
                .on_press(move |app: &mut WindowsApp| app.send(picked.clone()));
            tooltip(button, name.clone()).into()
        });
        choice_row(buttons.collect(), Some(self.selected))
            .gap(COLOR_GAP)
            .into()
    }
}

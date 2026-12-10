//! 列表一行（表头或条目行）怎么分列宽。主程序和文件选择窗口的列表都经 [`ListColumns`] 排列，
//! 表头和每一行拿同一份 [`ListColumnSizing`]，算出的列宽逐位相同，所以上下对齐。
//!
//! 每列有个最小宽度：它设定的宽度（用户拖出来的列宽）、放得下完整内容的宽度（时间、大小最宽的
//! 样子）、表头标题里最大的那个。窗格比各列最小宽度之和宽时按设定宽度的比例铺满；窄了每列就按
//! 最小宽度排，整行比窗格宽，横向滚动（`horizontal_overflow`，列宽规则就是它要的「最窄能排多宽」）。挤着排的话名字被
//! 压得只剩几个字、时间只剩半截，半窗时什么都看不清（issue #23，2026-12-10 用户对比别的文件
//! 管理器后定的）。

use std::cell::{Ref, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use iced::advanced::{layout, overlay, renderer, text, widget, Clipboard, Layout, Shell, Widget};
use iced::{mouse, Element, Event, Font, Length, Point, Rectangle, Size, Vector};

use crate::horizontal_overflow::NaturalWidth;
use crate::list_rows::{LIST_COLUMN_GAP_WIDTH, LIST_HEADER_LABEL_CHROME, LIST_HEADER_TEXT_SIZE};
use crate::measured_text::measured_text_natural_width;

/// 一份列表所有列的分宽规则；一个窗格每次 view 建一份，表头、各行和滚动区共用。
pub struct ListColumnSizing {
    columns: Vec<ColumnSizing>,
    /// 表头和行在列以外占的横向宽度（左右内边距），取两者大的。
    row_chrome: f32,
    /// 各列最小宽度按哪个字体量的、量出多少。一次 view 里每行都要用，只量一次。
    floors: RefCell<Option<(Font, Vec<f32>)>>,
}

impl ListColumnSizing {
    pub fn new(columns: Vec<ColumnSizing>, row_chrome: f32) -> Rc<Self> {
        Rc::new(Self {
            columns,
            row_chrome,
            floors: RefCell::new(None),
        })
    }

    fn floor_widths<Renderer>(&self, renderer: &Renderer) -> Ref<'_, [f32]>
    where
        Renderer: text::Renderer<Font = Font>,
    {
        let font = renderer.default_font();
        let measured = self
            .floors
            .borrow()
            .as_ref()
            .is_some_and(|(measured_in, _)| *measured_in == font);
        if !measured {
            let widths = self
                .columns
                .iter()
                .map(|column| {
                    column.floor_width(|content, size| {
                        cached_text_width(content, size, font, || {
                            measured_text_natural_width(renderer, content, size)
                        })
                    })
                })
                .collect();
            *self.floors.borrow_mut() = Some((font, widths));
        }
        Ref::map(self.floors.borrow(), |floors| {
            floors
                .as_ref()
                .expect("floors were just measured")
                .1
                .as_slice()
        })
    }

    fn column_widths<Renderer>(&self, budget: f32, renderer: &Renderer) -> Vec<f32>
    where
        Renderer: text::Renderer<Font = Font>,
    {
        let demands = self
            .columns
            .iter()
            .zip(self.floor_widths(renderer).iter())
            .map(|(column, floor)| ColumnDemand {
                weight: column.weight,
                role: column.role,
                floor: *floor,
            })
            .collect::<Vec<_>>();
        allocate_list_column_widths(budget, &demands)
    }
}

/// 一行按各列最小宽度排时有多宽（连分隔和左右内边距）。
impl<Renderer> NaturalWidth<Renderer> for ListColumnSizing
where
    Renderer: text::Renderer<Font = Font>,
{
    fn natural_width(&self, renderer: &Renderer) -> f32 {
        self.floor_widths(renderer).iter().sum::<f32>()
            + LIST_COLUMN_GAP_WIDTH * self.columns.len() as f32
            + self.row_chrome
    }
}

/// 名字列被拖到最窄时还留几个字宽。
const NAME_KEEP_EMS: f32 = 4.0;
/// 值后面至少空这么多，下一列不贴上来（和表头标题两边的空一样）。
const VALUE_TRAILING_SPACE: f32 = 12.0;

/// 一列的分宽规则：设定的宽度（份数）、宽出来的先不先让、最小宽度。
pub struct ColumnSizing {
    weight: f32,
    role: ColumnRole,
    floor: Vec<ColumnFloor>,
}

impl ColumnSizing {
    /// 名字、路径列：不窄于设定的宽度；被拖窄时也至少留 `leading`（名字前面的缩进、箭头、
    /// 图标槽）加四个字宽，压到只剩省略号就认不出是哪个了；也不窄于表头标题。
    pub fn name(weight: f32, header: impl Into<String>, leading: f32, text_size: f32) -> Self {
        Self {
            weight,
            role: ColumnRole::Name,
            floor: vec![
                ColumnFloor::Pixels(weight),
                ColumnFloor::Pixels(leading + NAME_KEEP_EMS * text_size),
                header_floor(header),
            ],
        }
    }

    /// 其余列：不窄于设定的宽度、表头标题和 `widest` 里最宽的那段。格式固定的值（时间、大小）
    /// 传它最宽的样子，内容不定的（类型、所有者）不传。
    pub fn detail(
        weight: f32,
        header: impl Into<String>,
        widest: impl IntoIterator<Item = String>,
        text_size: f32,
    ) -> Self {
        let mut floor = vec![ColumnFloor::Pixels(weight), header_floor(header)];
        floor.extend(widest.into_iter().map(|content| ColumnFloor::Text {
            content,
            size: text_size,
            padding: VALUE_TRAILING_SPACE,
        }));
        Self {
            weight,
            role: ColumnRole::Detail,
            floor,
        }
    }

    fn floor_width(&self, mut measure: impl FnMut(&str, f32) -> f32) -> f32 {
        self.floor
            .iter()
            .map(|part| match part {
                ColumnFloor::Pixels(width) => *width,
                ColumnFloor::Text {
                    content,
                    size,
                    padding,
                } => measure(content, *size) + padding,
            })
            .fold(0.0, f32::max)
    }
}

/// 表头标题的宽度不管这列现在排没排序都把箭头算上：点表头换排序列时列宽不跳。
fn header_floor(header: impl Into<String>) -> ColumnFloor {
    ColumnFloor::Text {
        content: header.into(),
        size: LIST_HEADER_TEXT_SIZE,
        padding: LIST_HEADER_LABEL_CHROME,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ColumnRole {
    /// 名字、路径：比例分到的宽度不够别的列放下完整内容时，先从它们宽出来的部分里扣。
    Name,
    Detail,
}

enum ColumnFloor {
    Pixels(f32),
    Text {
        content: String,
        size: f32,
        padding: f32,
    },
}

#[derive(Debug, Clone, Copy)]
struct ColumnDemand {
    weight: f32,
    role: ColumnRole,
    floor: f32,
}

/// 放不下各列最小宽度时就按最小宽度排，整行比 `budget` 宽（横向滚动）。放得下时按份数比例分，
/// 低于最小宽度的抬上去，差额先从名字列宽出来的部分扣，不够再从其余列扣；各列宽之和等于
/// `budget`。
fn allocate_list_column_widths(budget: f32, columns: &[ColumnDemand]) -> Vec<f32> {
    let floor_total: f32 = columns.iter().map(|column| column.floor).sum();
    if floor_total >= budget {
        return columns.iter().map(|column| column.floor).collect();
    }
    let weight_total: f32 = columns.iter().map(|column| column.weight).sum();
    let mut widths = columns
        .iter()
        .map(|column| (budget * column.weight / weight_total).max(column.floor))
        .collect::<Vec<_>>();
    let mut deficit = widths.iter().sum::<f32>() - budget;
    for role in [ColumnRole::Name, ColumnRole::Detail] {
        let excess: f32 = widths
            .iter()
            .zip(columns)
            .filter(|(_, column)| column.role == role)
            .map(|(width, column)| width - column.floor)
            .sum();
        if deficit <= 0.0 || excess <= 0.0 {
            continue;
        }
        let taken = deficit.min(excess);
        for (width, column) in widths.iter_mut().zip(columns) {
            if column.role == role {
                *width -= (*width - column.floor) * taken / excess;
            }
        }
        deficit -= taken;
    }
    widths
}

const TEXT_WIDTH_CACHE_CAPACITY: usize = 64;

std::thread_local! {
    /// 量过的下限字宽。每次 view 每个窗格都要量一遍表头标题和样本，量过的不再排版；
    /// 换语言、换字体后旧的被挤掉。
    static TEXT_WIDTHS: RefCell<TextWidthCache> = RefCell::new(TextWidthCache::default());
}

fn cached_text_width(content: &str, size: f32, font: Font, measure: impl FnOnce() -> f32) -> f32 {
    TEXT_WIDTHS.with(|cache| cache.borrow_mut().width(content, size, font, measure))
}

#[derive(Default)]
struct TextWidthCache {
    /// 最旧的在前；满了丢最旧的。
    entries: VecDeque<MeasuredTextWidth>,
}

struct MeasuredTextWidth {
    content: String,
    size: f32,
    font: Font,
    width: f32,
}

impl TextWidthCache {
    fn width(
        &mut self,
        content: &str,
        size: f32,
        font: Font,
        measure: impl FnOnce() -> f32,
    ) -> f32 {
        if let Some(known) = self
            .entries
            .iter()
            .find(|known| known.size == size && known.font == font && known.content == content)
        {
            return known.width;
        }
        let width = measure();
        if self.entries.len() == TEXT_WIDTH_CACHE_CAPACITY {
            self.entries.pop_front();
        }
        self.entries.push_back(MeasuredTextWidth {
            content: content.to_owned(),
            size,
            font,
            width,
        });
        width
    }
}

/// 列表的一行：每列后面跟一个分隔（表头里是拖动改宽的热区，行里是空白），宽
/// `LIST_COLUMN_GAP_WIDTH`；列宽按 [`ListColumnSizing`] 分。格子用 `Length::Fill` 填满给它的宽。
pub struct ListColumns<'a, Message, Theme = iced::Theme, Renderer = iced::Renderer> {
    sizing: Rc<ListColumnSizing>,
    children: Vec<Element<'a, Message, Theme, Renderer>>,
}

impl<'a, Message, Theme, Renderer> ListColumns<'a, Message, Theme, Renderer> {
    pub fn new(sizing: Rc<ListColumnSizing>) -> Self {
        let children = Vec::with_capacity(sizing.columns.len() * 2);
        Self { sizing, children }
    }

    pub fn push(
        mut self,
        cell: impl Into<Element<'a, Message, Theme, Renderer>>,
        separator: impl Into<Element<'a, Message, Theme, Renderer>>,
    ) -> Self {
        self.children.push(cell.into());
        self.children.push(separator.into());
        self
    }
}

impl<Message, Theme, Renderer> Widget<Message, Theme, Renderer>
    for ListColumns<'_, Message, Theme, Renderer>
where
    Renderer: text::Renderer<Font = Font>,
{
    fn children(&self) -> Vec<widget::Tree> {
        self.children.iter().map(widget::Tree::new).collect()
    }

    fn diff(&self, tree: &mut widget::Tree) {
        tree.diff_children(&self.children);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut widget::Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        debug_assert_eq!(self.children.len(), self.sizing.columns.len() * 2);
        let max = limits.max();
        let separators = LIST_COLUMN_GAP_WIDTH * self.sizing.columns.len() as f32;
        let column_widths = self.sizing.column_widths(max.width - separators, renderer);

        let widths = (0..self.children.len())
            .map(|index| {
                if index % 2 == 0 {
                    column_widths[index / 2]
                } else {
                    LIST_COLUMN_GAP_WIDTH
                }
            })
            .collect::<Vec<_>>();

        // 高度要填满的子元素（表头里拖动改宽的热区）等别的量完、知道这一行多高再排：拿高度上限
        // 去排，滚动区里上限是无穷大，整行被撑成无穷高，下面的行全被挤出去。
        let mut nodes = Vec::with_capacity(self.children.len());
        let mut content_height: f32 = 0.0;
        for ((child, child_tree), width) in self
            .children
            .iter_mut()
            .zip(&mut tree.children)
            .zip(&widths)
        {
            if child.as_widget().size().height.is_fill() {
                nodes.push(layout::Node::new(Size::ZERO));
                continue;
            }
            let child_limits =
                layout::Limits::new(Size::new(*width, 0.0), Size::new(*width, max.height));
            let node = child
                .as_widget_mut()
                .layout(child_tree, renderer, &child_limits);
            content_height = content_height.max(node.size().height);
            nodes.push(node);
        }

        let total_width: f32 = widths.iter().sum();
        // 放不下各列最小宽度时这一行比给它的宽，超出部分由外面的横向滚动区露出来。
        let mut size = limits.resolve(
            Length::Fill,
            Length::Shrink,
            Size::new(total_width, content_height),
        );
        size.width = size.width.max(total_width);
        let mut x = 0.0;
        for (((child, child_tree), width), node) in self
            .children
            .iter_mut()
            .zip(&mut tree.children)
            .zip(&widths)
            .zip(&mut nodes)
        {
            if child.as_widget().size().height.is_fill() {
                let row_height = Size::new(*width, size.height);
                *node = child.as_widget_mut().layout(
                    child_tree,
                    renderer,
                    &layout::Limits::new(row_height, row_height),
                );
            }
            node.move_to_mut(Point::new(x, (size.height - node.size().height) / 2.0));
            x += width;
        }
        layout::Node::with_children(size, nodes)
    }

    fn operate(
        &mut self,
        tree: &mut widget::Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn widget::Operation,
    ) {
        operation.container(None, layout.bounds());
        operation.traverse(&mut |operation| {
            for ((child, child_tree), child_layout) in self
                .children
                .iter_mut()
                .zip(&mut tree.children)
                .zip(layout.children())
            {
                child
                    .as_widget_mut()
                    .operate(child_tree, child_layout, renderer, operation);
            }
        });
    }

    fn update(
        &mut self,
        tree: &mut widget::Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        for ((child, child_tree), child_layout) in self
            .children
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            child.as_widget_mut().update(
                child_tree,
                event,
                child_layout,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
    }

    fn mouse_interaction(
        &self,
        tree: &widget::Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.children
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .map(|((child, child_tree), child_layout)| {
                child.as_widget().mouse_interaction(
                    child_tree,
                    child_layout,
                    cursor,
                    viewport,
                    renderer,
                )
            })
            .max()
            .unwrap_or_default()
    }

    fn draw(
        &self,
        tree: &widget::Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        if !layout.bounds().intersects(viewport) {
            return;
        }
        for ((child, child_tree), child_layout) in self
            .children
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .filter(|(_, child_layout)| child_layout.bounds().intersects(viewport))
        {
            child.as_widget().draw(
                child_tree,
                renderer,
                theme,
                style,
                child_layout,
                cursor,
                viewport,
            );
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut widget::Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        overlay::from_children(
            &mut self.children,
            tree,
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message, Theme, Renderer> From<ListColumns<'a, Message, Theme, Renderer>>
    for Element<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Theme: 'a,
    Renderer: text::Renderer<Font = Font> + 'a,
{
    fn from(columns: ListColumns<'a, Message, Theme, Renderer>) -> Self {
        Element::new(columns)
    }
}

#[cfg(test)]
#[path = "list_columns_tests.rs"]
mod tests;

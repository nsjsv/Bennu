//! 一条工具栏怎么排：每项多宽、放在哪、哪些按钮收进「»」。只看每项的种类和量出来的
//! 自然宽度，所以能脱开控件单独测；`ToolbarStrip` 在排版时把量好的尺寸喂进来。

/// 排版只认种类，不认是哪一项。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum SlotKind {
    /// 命令、动作按钮。相邻的连成一组（一条底槽），放不下时从末尾起收进「»」。
    Button,
    /// 地址栏：占剩下的宽度，最窄 `min`。
    Field { min: f32 },
    /// 搜索框这类自己定宽的控件。
    Fixed,
    /// 选中统计、键盘状态：自然宽度，按钮都收完还放不下时被裁。
    Text,
    /// 分隔：零宽，只把相邻按钮断成两组。
    Break,
    /// 弹性空白：同一条里有 `Field` 时只有 `min` 宽，否则均分剩下的宽度。`min` 平时是 0；
    /// 编辑时要画成看得见、抓得住的一格。
    Flex { min: f32 },
}

/// 一条栏的尺寸约定（上下两条不同）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct StripMetrics {
    /// 相邻两簇之间的空；一组按钮、一个非按钮项各算一簇。弹性空白和零宽项不算簇。
    pub(crate) cluster_spacing: f32,
    /// 一组按钮两端到底槽边的空（没有底槽的栏是 0）。
    pub(crate) run_inset: f32,
    /// 「»」按钮本身的宽度（不含 `run_inset`，它自成一组）。
    pub(crate) overflow_width: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Span {
    pub(crate) x: f32,
    pub(crate) width: f32,
}

impl Span {
    pub(crate) fn end(self) -> f32 {
        self.x + self.width
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Arrangement {
    /// 每项的位置；`None` 是收进了「»」。
    pub(crate) slots: Vec<Option<Span>>,
    /// 每组按钮的底槽（含「»」自己那组）。
    pub(crate) runs: Vec<Span>,
    /// 每组底槽里第一个和最后一个按钮是第几项（「»」那组是 `None`）：编辑时各按钮各自滑，
    /// 底槽按这两个按钮此刻画在哪重新围，才和按钮对得上。
    pub(crate) run_buttons: Vec<Option<(usize, usize)>>,
    /// 「»」按钮；没有收起的项时为 `None`。
    pub(crate) overflow: Option<Span>,
    /// 收进「»」的项的下标，按原顺序。
    pub(crate) hidden: Vec<usize>,
}

/// `natural` 是各项的自然宽度（`Field` 的取它的最窄值、`Flex` 的取 0 也行，这里不看）。
pub(crate) fn arrange(
    kinds: &[SlotKind],
    natural: &[f32],
    available: f32,
    metrics: &StripMetrics,
) -> Arrangement {
    debug_assert_eq!(kinds.len(), natural.len());
    let mut widths: Vec<f32> = kinds
        .iter()
        .zip(natural)
        .map(|(kind, natural)| match kind {
            SlotKind::Field { min } | SlotKind::Flex { min } => *min,
            SlotKind::Break => 0.0,
            SlotKind::Button | SlotKind::Fixed | SlotKind::Text => *natural,
        })
        .collect();
    let mut hidden = vec![false; kinds.len()];

    // 先收按钮（从末尾起），收完还放不下再从末尾起裁文字；地址栏、搜索框不动。
    let mut excess = walk(kinds, &widths, &hidden, metrics).width - available;
    while excess > 0.0 {
        let Some(last) = (0..kinds.len())
            .rev()
            .find(|&index| kinds[index] == SlotKind::Button && !hidden[index])
        else {
            break;
        };
        hidden[last] = true;
        excess = walk(kinds, &widths, &hidden, metrics).width - available;
    }
    for index in (0..kinds.len()).rev() {
        if excess <= 0.0 {
            break;
        }
        if kinds[index] == SlotKind::Text {
            let cut = excess.min(widths[index]);
            widths[index] -= cut;
            excess -= cut;
        }
    }

    let extra = -excess;
    if extra > 0.0 {
        let takers: Vec<usize> = if kinds
            .iter()
            .any(|kind| matches!(kind, SlotKind::Field { .. }))
        {
            fields(kinds).collect()
        } else {
            (0..kinds.len())
                .filter(|&index| matches!(kinds[index], SlotKind::Flex { .. }))
                .collect()
        };
        let share = extra / takers.len().max(1) as f32;
        for index in takers {
            widths[index] += share;
        }
    }
    walk(kinds, &widths, &hidden, metrics).into_arrangement(hidden)
}

fn fields(kinds: &[SlotKind]) -> impl Iterator<Item = usize> + '_ {
    (0..kinds.len()).filter(|&index| matches!(kinds[index], SlotKind::Field { .. }))
}

struct Walk {
    width: f32,
    slots: Vec<Option<Span>>,
    runs: Vec<Span>,
    run_buttons: Vec<Option<(usize, usize)>>,
    overflow: Option<Span>,
}

impl Walk {
    fn into_arrangement(self, hidden: Vec<bool>) -> Arrangement {
        Arrangement {
            slots: self.slots,
            runs: self.runs,
            run_buttons: self.run_buttons,
            overflow: self.overflow,
            hidden: hidden
                .iter()
                .enumerate()
                .filter_map(|(index, hidden)| hidden.then_some(index))
                .collect(),
        }
    }
}

/// 按给定宽度从左往右摆一遍；量总宽和定位置是同一套规则。
fn walk(kinds: &[SlotKind], widths: &[f32], hidden: &[bool], metrics: &StripMetrics) -> Walk {
    let mut x = 0.0;
    let mut slots = Vec::with_capacity(kinds.len());
    let mut runs = Vec::new();
    let mut run_buttons = Vec::new();
    let mut run_start: Option<f32> = None;
    // 这一组的第一个、最后一个按钮。
    let mut run_first = 0;
    let mut run_last = 0;
    // 前面已经有簇了：下一簇开头要先空 `cluster_spacing`。
    let mut after_cluster = false;

    let open_cluster = |x: &mut f32, after_cluster: &mut bool| {
        if *after_cluster {
            *x += metrics.cluster_spacing;
        }
        *after_cluster = true;
    };

    for (index, kind) in kinds.iter().enumerate() {
        if hidden[index] {
            slots.push(None);
            continue;
        }
        if *kind != SlotKind::Button {
            if let Some(start) = run_start.take() {
                x += metrics.run_inset;
                runs.push(Span {
                    x: start,
                    width: x - start,
                });
                run_buttons.push(Some((run_first, run_last)));
            }
        }
        let width = widths[index];
        match kind {
            SlotKind::Button => {
                if run_start.is_none() {
                    open_cluster(&mut x, &mut after_cluster);
                    run_start = Some(x);
                    run_first = index;
                    x += metrics.run_inset;
                }
                run_last = index;
            }
            SlotKind::Flex { .. } | SlotKind::Break => {}
            SlotKind::Field { .. } | SlotKind::Fixed | SlotKind::Text => {
                if width > 0.0 {
                    open_cluster(&mut x, &mut after_cluster);
                }
            }
        }
        slots.push(Some(Span { x, width }));
        x += width;
    }
    if let Some(start) = run_start.take() {
        x += metrics.run_inset;
        runs.push(Span {
            x: start,
            width: x - start,
        });
        run_buttons.push(Some((run_first, run_last)));
    }
    let overflow = hidden.iter().any(|hidden| *hidden).then(|| {
        open_cluster(&mut x, &mut after_cluster);
        let run = Span {
            x,
            width: metrics.overflow_width + 2.0 * metrics.run_inset,
        };
        runs.push(run);
        run_buttons.push(None);
        x = run.end();
        Span {
            x: run.x + metrics.run_inset,
            width: metrics.overflow_width,
        }
    });
    Walk {
        width: x,
        slots,
        runs,
        run_buttons,
        overflow,
    }
}

#[cfg(test)]
#[path = "strip_arrange_tests.rs"]
mod tests;

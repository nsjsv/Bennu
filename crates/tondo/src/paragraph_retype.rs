//! 排好的一段字换几个字、换个宽：没改的行、排好的字形接着用，只排改了的。

use cosmic_text::{BufferLine, LineEnding};

use super::{line_starts, line_text, wrap_width, Paragraph, LAID};
use crate::text::{shaping_for, TextSystem};

impl Paragraph {
    /// 字换成 `text`，字体、字号、折行宽照旧（整段一种字体的才能这么换）。塑形比别的都慢，一万行的名单里打一个字，
    /// 只排那一行。
    pub fn retype(&mut self, system: &mut TextSystem, text: &str) {
        let starts = line_starts(text);
        let shaping = shaping_for(text);
        let lines = &mut self.buffer.lines;
        // 换了排法字宽就不一样，一行都不能留。
        let most = match shaping == shaping_for(&self.text) {
            true => starts.len().min(lines.len()),
            false => 0,
        };
        let same = |row: usize, line: &BufferLine| line_text(text, &starts, row) == line.text();
        let head = (0..most).take_while(|row| same(*row, &lines[*row])).count();
        let tail = (1..=most - head)
            .take_while(|back| same(starts.len() - back, &lines[lines.len() - back]))
            .count();
        let attrs = lines[0].attrs_list().clone();
        let changed = (head..starts.len() - tail).map(|row| {
            let line = line_text(text, &starts, row);
            BufferLine::new(line, LineEnding::Lf, attrs.clone(), shaping)
        });
        lines.splice(head..lines.len() - tail, changed);
        self.buffer.shape_until_scroll(system.fonts(), false);
        self.starts = starts;
        self.text = text.to_owned();
        self.measure();
    }

    /// 改按 `width` 折行，和一开始就按它排的一样。字形接着用，只重新断行：拖着改窗口的宽时每一帧都要来一遍，
    /// 满屏的字从头塑形一帧排不完。
    pub fn rewrap(&mut self, system: &mut TextSystem, width: f32) {
        let width = wrap_width(width);
        self.buffer.set_size(system.fonts(), Some(width), None);
        self.measure();
    }

    /// 照排好的行量整段多宽多高、每一行从多高开始。
    pub(super) fn measure(&mut self) {
        let (mut widest, mut bottom) = (0.0_f32, 0.0_f32);
        self.tops.clear();
        for line in &self.buffer.lines {
            self.tops.push(bottom);
            for row in line.layout_opt().expect(LAID) {
                widest = widest.max(row.w);
                bottom += row.line_height_opt.unwrap_or(self.line_height);
            }
        }
        self.width = widest;
        self.height = bottom.max(self.line_height);
    }
}

#[cfg(test)]
#[path = "paragraph_retype_tests.rs"]
mod tests;

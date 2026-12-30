//! 排好的一段字换几个字、换个宽：没改的行、排好的字形接着用，只排改了的。

use cosmic_text::{BufferLine, LineEnding};

use super::{line_starts, line_text, wrap_width, Line, Paragraph};
use crate::text::{shaping_for, LineBox, Stature, TextSystem};

impl Paragraph {
    /// 字换成 `text`，字体、字号、折行宽照旧（整段一种字体的才能这么换）。塑形比别的都慢，一万行的名单里打一个字，
    /// 只排那一行。
    pub fn retype(&mut self, system: &mut TextSystem, text: &str) {
        let starts = line_starts(text);
        let shaping = shaping_for(text);
        let lines = &mut self.lines;
        // 换了排法字宽就不一样，一行都不能留。
        let most = match shaping == shaping_for(&self.text) {
            true => starts.len().min(lines.len()),
            false => 0,
        };
        let same = |row: usize, line: &Line| line_text(text, &starts, row) == line.source.text();
        let head = (0..most).take_while(|row| same(*row, &lines[*row])).count();
        let tail = (1..=most - head)
            .take_while(|back| same(starts.len() - back, &lines[lines.len() - back]))
            .count();
        let attrs = lines[0].source.attrs_list().clone();
        let fonts = system.fonts();
        let changed = (head..starts.len() - tail).map(|row| {
            let line = line_text(text, &starts, row);
            let source = BufferLine::new(line, LineEnding::Lf, attrs.clone(), shaping);
            Line::new(fonts, source, self.size)
        });
        lines.splice(head..lines.len() - tail, changed);
        self.starts = starts;
        self.text = text.to_owned();
        self.measure();
    }

    /// 改按 `width` 折行，和一开始就按它排的一样。字形接着用，只重新断行：拖着改窗口的宽时每一帧都要来一遍，
    /// 满屏的字从头塑形一帧排不完。
    pub fn rewrap(&mut self, width: f32) {
        self.fold(Some(wrap_width(width)));
        self.measure();
    }

    /// 量整段多宽多高、每一行从多高开始、字伸出去多远。
    pub(super) fn measure(&mut self) {
        let (mut widest, mut bottom) = (0.0_f32, 0.0_f32);
        self.tops.clear();
        for line in &self.lines {
            self.tops.push(bottom);
            line.measure(self.size, self.room, |width, height| {
                widest = widest.max(width);
                bottom += height.unwrap_or(self.line_height);
            });
        }
        self.width = widest;
        self.height = bottom.max(self.line_height);
        let tallest = (self.lines.iter()).map(Line::stature);
        let tallest = tallest.fold(Stature::default(), Stature::or_taller);
        let row = LineBox {
            top: 0.0,
            baseline: self.line_height / 2.0 + self.baseline,
            height: self.line_height,
        };
        self.overhang = row.overhang(tallest.sized(self.size));
    }
}

#[cfg(test)]
#[path = "paragraph_retype_tests.rs"]
mod tests;

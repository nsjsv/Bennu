//! 指针停在文章里哪个能点的上面：上面是手的样子；链接底下淡入一道线，挪开了淡出。

use tondo::{PointerShape, Spring, SpringParams};

use super::sheet::{Pointed, Spot};

#[derive(Default)]
pub(super) struct Pointing {
    at: Option<Pointed>,
    underlines: Vec<Underline>,
}

struct Underline {
    link: [Spot; 2],
    shown: Spring,
    /// 画的照它（按 1/255）。
    painted: u8,
}

impl Pointing {
    pub(super) fn at(&self) -> Option<Pointed> {
        self.at
    }

    /// 停到了 `at` 上面；和刚才不一样时返回真（要重画、推动画）。
    pub(super) fn aim(&mut self, at: Option<Pointed>) -> bool {
        if self.at == at {
            return false;
        }
        self.at = at;
        let link = match at {
            Some(Pointed::Link(from, to)) => Some([from, to]),
            Some(Pointed::Picture(_) | Pointed::Fold(_)) | None => None,
        };
        for line in &mut self.underlines {
            line.shown
                .set_target(f64::from(u8::from(Some(line.link) == link)));
        }
        if let Some(link) = link {
            if self.underlines.iter().all(|line| line.link != link) {
                let mut shown = Spring::new(0.0, SpringParams::FADE);
                shown.set_target(1.0);
                self.underlines.push(Underline {
                    link,
                    shown,
                    painted: 0,
                });
            }
        }
        true
    }

    /// 块换过了，链接从哪到哪不作数了：指针再动时重新认。
    pub(super) fn forget_links(&mut self) {
        self.underlines.clear();
        self.at
            .take_if(|pointed| matches!(pointed, Pointed::Link(..)));
    }

    pub(super) fn springs(&mut self) -> impl Iterator<Item = &mut Spring> {
        self.underlines.iter_mut().map(|line| &mut line.shown)
    }

    /// 弹簧推过一帧以后：画出来的变了时返回真。
    pub(super) fn repainted(&mut self) -> bool {
        let mut changed = false;
        for line in &mut self.underlines {
            let shown = (line.shown.value().clamp(0.0, 1.0) * 255.0).round() as u8;
            changed |= std::mem::replace(&mut line.painted, shown) != shown;
        }
        self.underlines
            .retain(|line| line.painted > 0 || line.shown.target() > 0.0);
        changed
    }

    /// 要画的那几道线：链接从哪到哪、多浓。
    pub(super) fn underlines(&self) -> impl Iterator<Item = ([Spot; 2], f32)> + '_ {
        (self.underlines.iter()).map(|line| (line.link, f32::from(line.painted) / 255.0))
    }

    /// 能点的上面是手，别处是选字的竖线。
    pub(super) fn shape(&self) -> PointerShape {
        match self.at {
            Some(_) => PointerShape::Pointer,
            None => PointerShape::Text,
        }
    }
}

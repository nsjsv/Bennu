//! 对照两台设备：图标或字，能换着看。接收的弹窗和正在发的那一行共用。

use bennu_tondo::VerificationIcons;
use local_send::Verification;
use tondo_ui::{column, icon, rich_text, row, segmented, span, swap, Align, Element};

use crate::app::transfer::{verification_lines, VerificationLook};

/// 一行四个，和对方那边排得一样，按位置对着看。
const ICONS_PER_ROW: usize = 4;
const ICON_SIZE: f32 = 32.0;
const ICON_GAP: f32 = 12.0;

pub(crate) fn verification_view<A: 'static>(
    icons: &VerificationIcons,
    verification: &Verification,
    look: VerificationLook,
    select: impl Fn(&mut A, VerificationLook) + 'static,
) -> Element<A> {
    let looks = VerificationLook::ALL;
    let chosen = looks
        .iter()
        .position(|each| *each == look)
        .expect("两种都在里面");
    let picker = segmented(
        looks.map(|each| match each {
            VerificationLook::Icons => tr!("Icons"),
            VerificationLook::Text => tr!("Text"),
        }),
        chosen,
    )
    .on_select(move |app: &mut A, at| select(app, looks[at]));
    let code = match look {
        VerificationLook::Icons => icon_rows(icons, &verification.icons),
        VerificationLook::Text => text_rows(&verification.text),
    };
    column(vec![picker.into(), swap(code.key(look)).fading_in().into()])
        .gap(12.0)
        .align(Align::Center)
        .into()
}

fn icon_rows<A: 'static>(icons: &VerificationIcons, shown: &[usize]) -> Element<A> {
    let rows = shown
        .chunks(ICONS_PER_ROW)
        .map(|line| {
            let line = line
                .iter()
                .map(|index| icon(icons.icon(*index)).size(ICON_SIZE).into())
                .collect();
            row(line).gap(ICON_GAP).into()
        })
        .collect();
    column(rows).gap(ICON_GAP).into()
}

fn text_rows<A: 'static>(text: &str) -> Element<A> {
    let lines = verification_lines(text)
        .into_iter()
        .map(|line| rich_text([span(line).monospace()]).into())
        .collect();
    column(lines).gap(4.0).align(Align::Center).into()
}

#[cfg(test)]
mod tests {
    /// 图形表和对照算法各在一个包里：少一个、多一个，两边看到的就不是同一个图标。
    #[test]
    fn every_icon_the_comparison_can_name_has_an_outline() {
        assert_eq!(
            bennu_theme::verification_icons::count(),
            local_send::ICON_ALPHABET_LEN
        );
    }
}

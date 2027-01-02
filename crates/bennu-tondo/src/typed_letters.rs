//! 在文件区直接打字跳转时，底下浮出来的一小块：打了哪几个字、跳到了谁；没有这样开头的就直说。停下不打了自己淡掉。
//! 主窗口和文件选择窗口都用。

use bennu_localization::tr;
use bennu_theme::measured_text::format_middle_ellipsized_text;
use file_core::type_ahead::{LandedOn, TypeAheadBuffer};
use tondo::FontWeight;
use tondo_ui::{
    column, come_and_go, container, fill, fluid, layers, row, see_through, space, text, Align,
    Corner, Edges, Element, Text, Tone,
};

/// 名字没打的那一截最多写几个字。
const REST_MAX_CHARS: usize = 40;
/// 没打的那一截多淡。
const REST_OPACITY: f32 = 0.55;
/// 打的拼音和它对上的名字隔多远；离文件区底边多远（逻辑像素）。
const SPELLING_GAP: f32 = 10.0;
const BOTTOM: f32 = 18.0;

/// `files` 上面压着那一小块 `letters`（[`typed_letters`]），没在打字时没有。指针穿过它。`held_up` 垫在它下面，把它从
/// 底边顶上去，让开那里别的东西。
pub fn with_typed_letters<S: 'static>(
    files: Element<S>,
    letters: Option<Element<S>>,
    held_up: impl Into<Element<S>>,
) -> Element<S> {
    let letters = column![come_and_go(letters), held_up.into()].align(Align::Center);
    let letters = container(letters)
        .padding(Edges {
            bottom: BOTTOM,
            ..Edges::ZERO
        })
        .align_x(Align::Center)
        .align_y(Align::End)
        .width(fill())
        .height(fill());
    layers![files, see_through(letters)]
        .width(fill())
        .height(fill())
        .into()
}

/// 正打着 `typed`，现在选中的叫 `chosen`；`lead` 是打字以前按的那个键（`/`），没有就是空的。
pub fn typed_letters<S: 'static>(
    lead: &str,
    typed: &TypeAheadBuffer,
    chosen: Option<&str>,
) -> Element<S> {
    let strong = |letters: &str| {
        text(letters)
            .weight(FontWeight::Semibold)
            .tone(Tone::OnInverse)
    };
    let faint = |letters: String| -> Text {
        let letters = text(letters).tone(Tone::OnInverse);
        letters.opacity(REST_OPACITY)
    };
    let rest = |name: &str| faint(format_middle_ellipsized_text(name, REST_MAX_CHARS));
    let sought = typed.sought();
    let typing = !sought.is_empty();
    let landed = chosen
        .filter(|_| typing)
        .and_then(|name| Some((name, typed.landed_on(name)?)));
    let said: Element<S> = match landed {
        // 打的就是名字开头：接着把名字写完。
        Some((name, LandedOn::Letters(end))) => {
            row![strong(&name[..end]), rest(&name[end..])].into()
        }
        Some((name, LandedOn::Spelling(end))) => row![
            strong(sought),
            space(SPELLING_GAP, 0),
            strong(&name[..end]),
            rest(&name[end..]),
        ]
        .into(),
        None if typing => row![
            strong(sought),
            space(SPELLING_GAP, 0),
            faint(tr!("Nothing starts with this")),
        ]
        .into(),
        None => space(0, 0).into(),
    };
    container(fluid(row![faint(lead.to_owned()), said]))
        .padding(Edges::symmetric(8.0, 14.0))
        .background(Tone::Inverse)
        .corner(Corner::Popover)
        .shadow(8.0)
        .into()
}

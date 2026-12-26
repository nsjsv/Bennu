// SPDX-License-Identifier: MIT OR Apache-2.0

use alloc::borrow::ToOwned;
use alloc::sync::Arc;
use alloc::vec::Vec;
use fontdb::Family;
use icu_normalizer::properties::CanonicalComposition;
use unicode_script::Script;

use crate::{Attrs, Font, FontMatchAttrs, FontMatchKey, FontSystem};

#[cfg(not(any(all(unix, not(target_os = "android")), target_os = "windows")))]
#[path = "other.rs"]
mod platform;

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;

#[cfg(all(unix, not(any(target_os = "android", target_os = "macos"))))]
#[path = "unix.rs"]
mod platform;

#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod platform;

/// The `Fallback` trait allows for configurable font fallback lists to be set during construction of the [`FontSystem`].
///
/// A custom fallback list can be added via the [`FontSystem::new_with_locale_and_db_and_fallback`] constructor.
///
/// A default implementation is provided by the [`PlatformFallback`] struct, which encapsulates the target platform's pre-configured fallback lists.
///
/// ```rust
/// # use unicode_script::Script;
/// # use cosmic_text::{Fallback, FontSystem};
/// struct MyFallback;
/// impl Fallback for MyFallback {
///     fn common_fallback(&self) -> &[&'static str] {
///         &[
///             "Segoe UI",
///             "Segoe UI Emoji",
///             "Segoe UI Symbol",
///             "Segoe UI Historic",
///         ]
///     }
///
///     fn forbidden_fallback(&self) -> &[&'static str] {
///         &[]
///     }
///
///     fn script_fallback(&self, script: Script, locale: &str) -> &[&'static str] {
///         match script {
///             Script::Adlam => &["Ebrima"],
///             Script::Bengali => &["Nirmala UI"],
///             Script::Canadian_Aboriginal => &["Gadugi"],
///             // ...
///             _ => &[],
///        }
///     }
/// }
///
/// let locale = "en-US".to_string();
/// let db = fontdb::Database::new();
/// let font_system = FontSystem::new_with_locale_and_db_and_fallback(locale, db, MyFallback);
/// ```
pub trait Fallback: Send + Sync {
    /// Fallbacks to use after any script specific fallbacks
    fn common_fallback(&self) -> &[&'static str];

    /// Fallbacks to never use
    fn forbidden_fallback(&self) -> &[&'static str];

    /// Fallbacks to use per script
    fn script_fallback(&self, script: Script, locale: &str) -> &[&'static str];
}

pub use platform::PlatformFallback;

/// Bennu 补丁：界面字体没有的字到哪款字体里拿。
///
/// 上游拿一款款字体把整段字重排一遍，直到不缺字：每款都要加载，要等宽字体时还先把所有等宽字体都加载进来；字体装得多、
/// 名字里杂七杂八的字多时，一行就要几十毫秒。这里按字体的字符表直接定是哪一款，只加载、只排用得上的。先后和上游一样：
/// 要等宽的先找等宽字体，再找各文字的、常用的回退，最后是没禁掉的随便哪款。
pub(crate) struct FallbackFaces<'a> {
    font_system: &'a mut FontSystem,
    keys: Arc<Vec<FontMatchKey>>,
    weight: fontdb::Weight,
    monospace: bool,
    /// 各文字的、常用的回退里装着的字体，按先后。
    preferred: Vec<fontdb::ID>,
    /// 名单以外已经挑中的字体：后面的字它也有就接着用，一串符号不会一个字一种样子。
    picked: Vec<Arc<Font>>,
}

/// 要在一款字体里凑齐的字，有哪几种写法：一个个分开的；拆开写的谚文、带浊点的假名、带音调的字母排字时会拼起来，
/// 字体里有拼好的也行。
struct ClusterChars(Vec<Vec<char>>);

impl ClusterChars {
    fn new(separate: Vec<char>) -> Self {
        if separate.len() < 2 {
            return Self(Vec::from([separate]));
        }
        // 不用 swash 的 `compose`：不成对的谚文字母它也拼，拼出来的数不是字。
        let compositions = CanonicalComposition::new();
        let mut composed: Vec<char> = Vec::with_capacity(separate.len());
        for &c in &separate {
            match composed
                .last()
                .and_then(|last| compositions.compose(*last, c))
            {
                Some(joined) => {
                    composed.pop();
                    composed.push(joined);
                }
                None => composed.push(c),
            }
        }
        match composed.len() == separate.len() {
            true => Self(Vec::from([separate])),
            false => Self(Vec::from([separate, composed])),
        }
    }

    fn fits(&self, has: impl Fn(char) -> bool) -> bool {
        self.0.iter().any(|form| form.iter().all(|c| has(*c)))
    }
}

/// 看不见、字体里没有也不画方框的字（零宽连接符、变体选择符、方向标记……）：排字的库自己处理，不用字体有。
const fn is_default_ignorable(c: char) -> bool {
    matches!(
        c,
        '\u{ad}'
            | '\u{34f}'
            | '\u{61c}'
            | '\u{17b4}'..='\u{17b5}'
            | '\u{180b}'..='\u{180f}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}'
            | '\u{fff0}'..='\u{fff8}'
            | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e0fff}'
    )
}

impl<'a> FallbackFaces<'a> {
    pub(crate) fn new(
        font_system: &'a mut FontSystem,
        attrs: &Attrs<'_>,
        scripts: &[Script],
    ) -> Self {
        let families: Vec<&'static str> = scripts
            .iter()
            .flat_map(|script| {
                font_system
                    .dyn_fallback
                    .script_fallback(*script, font_system.locale())
            })
            .chain(font_system.dyn_fallback.common_fallback())
            .copied()
            .collect();
        let preferred = families
            .into_iter()
            .flat_map(|family| font_system.faces_of_family(attrs, family).to_vec())
            .collect();
        Self {
            keys: font_system.get_font_matches(attrs),
            weight: attrs.weight,
            monospace: attrs.family == Family::Monospace,
            preferred,
            picked: Vec::new(),
            font_system,
        }
    }

    /// 画 `cluster`（一个字形簇）的字体；哪款都凑不齐的给有头一个字的那款（字母画得出来，叠在上面的符号画不出来），
    /// 头一个字 `first`（界面字体）自己就有的、哪款都没有的不换。
    pub(crate) fn font_for(&mut self, cluster: &str, first: &Font) -> Option<Arc<Font>> {
        let chars: Vec<char> = cluster
            .chars()
            .filter(|c| !is_default_ignorable(*c))
            .collect();
        let base = *chars.first()?;
        let single = chars.len() == 1;
        self.font_with(&ClusterChars::new(chars)).or_else(|| {
            let kept = single || first.as_swash().charmap().map(base) != 0;
            (!kept)
                .then(|| self.font_with(&ClusterChars::new(Vec::from([base]))))
                .flatten()
        })
    }

    fn font_with(&mut self, chars: &ClusterChars) -> Option<Arc<Font>> {
        let Self {
            font_system,
            keys,
            weight,
            monospace,
            preferred,
            picked,
        } = self;
        if *monospace {
            let font = font_system
                .font_in_any_face(keys, *weight, chars, |system, id| system.is_monospace(id));
            if font.is_some() {
                return font;
            }
        }
        for id in preferred {
            if font_system.face_fits(*id, chars) {
                if let Some(font) = font_system.get_font(*id, *weight) {
                    return Some(font);
                }
            }
        }
        if let Some(font) = picked
            .iter()
            .find(|font| font_system.face_fits(font.id(), chars))
        {
            return Some(Arc::clone(font));
        }
        let font = font_system.font_in_any_face(keys, *weight, chars, |system, id| {
            let forbidden = system.dyn_fallback.forbidden_fallback();
            !forbidden
                .iter()
                .any(|family| system.face_contains_family(id, family))
        })?;
        picked.push(Arc::clone(&font));
        Some(font)
    }
}

impl FontSystem {
    /// Bennu 补丁：一段字先用哪款字体排：要的家族里字重最接近的一款，没装就照回退的先后挑一款。
    ///
    /// 家族里不要求字重正好相等。上游只认正好相等的：只有 500 一种字重的字体（文泉驿正黑）永远选不上，回退一路落到
    /// 「随便哪个有这个字的字体」，中文界面里挑到日文宋体。
    pub(crate) fn first_font(&mut self, attrs: &Attrs<'_>, scripts: &[Script]) -> Arc<Font> {
        let family = self.db().family_name(&attrs.family).to_owned();
        let closest = self.faces_of_family(attrs, &family).first().copied();
        closest
            .and_then(|id| self.get_font(id, attrs.weight))
            .or_else(|| {
                let any = ClusterChars::new(Vec::new());
                FallbackFaces::new(self, attrs, scripts).font_with(&any)
            })
            .expect("no default font found")
    }

    fn face_contains_family(&self, id: fontdb::ID, family_name: &str) -> bool {
        self.db()
            .face(id)
            .is_some_and(|face| face.families.iter().any(|(name, _)| name == family_name))
    }

    /// `family` 这个家族的字体，和 `attrs` 要的字重最接近的在前。
    fn faces_of_family(&mut self, attrs: &Attrs<'_>, family: &str) -> Arc<[fontdb::ID]> {
        let match_attrs = FontMatchAttrs::from(attrs);
        let known = self.family_faces.get(&match_attrs);
        if let Some(faces) = known.and_then(|known| known.get(family)) {
            return Arc::clone(faces);
        }
        let faces: Arc<[fontdb::ID]> = self
            .get_font_matches(attrs)
            .iter()
            .map(|key| key.id)
            .filter(|id| self.face_contains_family(*id, family))
            .collect();
        self.family_faces
            .entry(match_attrs)
            .or_default()
            .insert(family.to_owned(), Arc::clone(&faces));
        faces
    }

    /// 回退名单里的这一款有没有 `chars`。所有字体的字符表读过了就查那份，快；没读过只看这款自己的，不为它全读。
    fn face_fits(&mut self, id: fontdb::ID, chars: &ClusterChars) -> bool {
        match &self.char_coverage {
            Some(coverage) => chars.fits(|c| coverage.has(id, c)),
            None => self
                .with_charmap(id, |charmap| chars.fits(|c| charmap.map(c).is_some()))
                .is_some_and(|fits| fits),
        }
    }

    /// 所有字体里头一款 `allowed` 收、有 `chars` 的。
    fn font_in_any_face(
        &mut self,
        keys: &[FontMatchKey],
        weight: fontdb::Weight,
        chars: &ClusterChars,
        allowed: impl Fn(&Self, fontdb::ID) -> bool,
    ) -> Option<Arc<Font>> {
        let coverage = self.read_char_coverage();
        let charsets: Vec<usize> = chars
            .0
            .iter()
            .flat_map(|form| coverage.charsets_with(form))
            .collect();
        if charsets.is_empty() {
            return None;
        }
        let id = keys
            .iter()
            .map(|key| key.id)
            .filter(|id| charsets.contains(&coverage.charset_of(*id)))
            .find(|id| allowed(self, *id))?;
        self.get_font(id, weight)
    }
}

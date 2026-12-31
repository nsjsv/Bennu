//! 界面用哪些字体：跟随系统（fontconfig）或用户选的，以及汉字等的回退。
//!
//! 界面字一律用黑体（无衬线）：宋体、明体、楷体、仿宋不进汉字回退，系统里有黑体时连「随便
//! 找个有这个字的字体」那一步也不许落到它们上面。

use std::sync::OnceLock;
use std::time::SystemTime;

use cosmic_text::fontconfig_faces::parse_font_list;
use cosmic_text::{fontdb, Fallback, FontSystem, PlatformFallback};
use unicode_script::Script;

use crate::{fontconfig, remembered_fonts};

/// 家族名里带这些的是宋体、明体、楷体、仿宋一类（fontconfig 不区分衬线与否，只能按名字认）。
const NOT_SANS_MARKERS: [&str; 13] = [
    "serif", "song", "ming", "mincho", "batang", "myeongjo", "myungjo", "kai", "fangsong",
    "simsun", "宋", "明", "楷",
];

/// 系统装的字体，界面语言，以及 fontconfig 答的各用哪款。没有 libfontconfig 时按排版库自己的办法找字体，它默认用哪款
/// 就是哪款。
fn system_fonts() -> (String, fontdb::Database, fontconfig::Answers) {
    // 问不到系统语言时和排版库一样按英文。
    let locale = sys_locale::get_locale().unwrap_or_else(|| "en-US".to_owned());
    let language = HanRegion::of_locale(&locale).fontconfig_language();
    let Some(answers) = remembered_or_asked(language) else {
        let (locale, database) = FontSystem::new().into_locale_and_db();
        return (locale, database, fontconfig::Answers::default());
    };
    let mut database = fontdb::Database::new();
    for face in parse_font_list(&answers.faces) {
        database.push_face_info(face);
    }
    // 只有 SVG 里的字会要衬线体。
    database.set_serif_family("DejaVu Serif");
    (locale, database, answers)
}

/// 上次记住的还能用就用它，不能用才去问；问到的在另一个线程上记下来，第一个窗口不等它写完。
fn remembered_or_asked(language: &str) -> Option<fontconfig::Answers> {
    let circumstances = remembered_fonts::circumstances(language);
    let record = remembered_fonts::record_file();
    let remembered = record
        .as_ref()
        .and_then(|record| remembered_fonts::recall(record, &circumstances));
    if remembered.is_some() {
        return remembered;
    }
    let asked_at = SystemTime::now();
    let answers = fontconfig::ask(language)?;
    if let Some(record) = record {
        let answers = answers.clone();
        std::thread::spawn(move || {
            // 记不下来（磁盘满了、目录不让写）只是下次再问一遍。
            if let Err(error) =
                remembered_fonts::remember(&record, &circumstances, &answers, asked_at)
            {
                tracing::warn!(%error, ?record, "could not remember the fonts");
            }
        });
    }
    Some(answers)
}

/// 应用选的界面字体、等宽字体，见 [`choose_families`]。
static CHOSEN_FAMILIES: OnceLock<(String, String)> = OnceLock::new();

/// 用户在设置里选的界面字体、等宽字体（空串 = 跟随系统；选了但没装也跟随系统）。字体库一个进程定一次，
/// 要在第一次用 [`interface_fonts`]（第一个 [`crate::TextSystem`] 建出来）之前调；改了要重启。
pub fn choose_families(interface: &str, monospace: &str) {
    CHOSEN_FAMILIES
        .set((interface.to_owned(), monospace.to_owned()))
        .expect("界面字体在启动时、第一次排字以前选");
}

/// 定下来的界面字体：字体库（只是字体信息，字体文件按需映射）、回退和界面语言。界面排字、SVG 里的字、拖出去的
/// 图标上的字、终端的格宽都照这一份。
pub struct InterfaceFonts {
    pub database: fontdb::Database,
    pub fallback: CjkFallback,
    pub locale: String,
}

/// 整个进程共用的界面字体：按系统和用户选的家族（空串 = 跟随系统；选了但没装也跟随系统）定下界面字体、等宽字体和
/// 中日韩回退。没记住字体、要问 fontconfig 时得十几毫秒，别在界面线程上头一个调。
///
/// 家族别名（sans-serif、monospace）改在字体库里：排版库把它们写死成一款字体，系统没装时逐字回退，中英文就会落到
/// 不同字体。
pub fn interface_fonts() -> &'static InterfaceFonts {
    static INTERFACE_FONTS: OnceLock<InterfaceFonts> = OnceLock::new();
    INTERFACE_FONTS.get_or_init(|| {
        let (interface, monospace) = CHOSEN_FAMILIES.get_or_init(Default::default);
        let (locale, mut database, answers) = system_fonts();
        assert!(
            !database.is_empty(),
            "no fonts are installed on this system; install one, such as Noto Sans, and start again"
        );
        let region = HanRegion::of_locale(&locale);
        let system = |family: Option<String>| {
            family.map(|family| regional_variant(&database, &family, region))
        };
        let sans = chosen_or_system(&database, interface, system(answers.sans));
        let mono = chosen_or_system(&database, monospace, system(answers.mono));
        let candidates = Candidates::parse(&answers.candidates);
        let han = candidates.sans_supporting(region.fontconfig_language());
        let fallback = CjkFallback::new(region, &han, |family, region| {
            regional_variant(&database, family, region)
        })
        .forbidding(&candidates.not_sans_cjk());
        if let Some(family) = sans {
            database.set_sans_serif_family(family);
        }
        if let Some(family) = mono {
            database.set_monospace_family(family);
        }
        InterfaceFonts {
            database,
            fallback,
            locale,
        }
    })
}

impl InterfaceFonts {
    /// 按界面字体排字的排版库。建一份要复制字体列表，按线程留着用，别每次建。
    pub fn font_system(&self) -> FontSystem {
        FontSystem::new_with_locale_and_db_and_fallback(
            self.locale.clone(),
            self.database.clone(),
            self.fallback,
        )
    }
}

/// 宋体、明体、楷体、仿宋一类的家族；明说是黑体（带 Sans）的不算。
fn is_not_sans(family: &str) -> bool {
    let lower = family.to_lowercase();
    if lower.contains("sans") {
        return false;
    }
    NOT_SANS_MARKERS.iter().any(|marker| lower.contains(marker))
}

/// 用户选的字体装着就用它；没选或已经卸掉了跟随系统。
fn chosen_or_system(
    database: &fontdb::Database,
    chosen: &str,
    system: Option<String>,
) -> Option<String> {
    let installed = database
        .faces()
        .any(|face| face.families.iter().any(|(name, _)| name == chosen));
    if chosen.is_empty() || !installed {
        system
    } else {
        Some(chosen.to_owned())
    }
}

/// 汉字按哪个地区的写法：同一个字在简中、繁中、日文、韩文字体里字形不同。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HanRegion {
    Simplified,
    Taiwan,
    HongKong,
    Japan,
    Korea,
}

impl HanRegion {
    /// 界面语言（`zh-CN`、`ja-JP` 这类）对应的写法；不是中日韩的语言按简中，与排版库一致。
    fn of_locale(locale: &str) -> Self {
        let mut parts = locale.split(['-', '_']);
        let language = parts.next().unwrap_or_default().to_ascii_lowercase();
        let rest: Vec<String> = parts.map(str::to_ascii_lowercase).collect();
        let has = |tag: &str| rest.iter().any(|part| part == tag);
        match language.as_str() {
            "ja" => Self::Japan,
            "ko" => Self::Korea,
            "zh" if has("hk") || has("mo") => Self::HongKong,
            "zh" if has("tw") || has("hant") => Self::Taiwan,
            _ => Self::Simplified,
        }
    }

    fn noto_family(self) -> &'static str {
        match self {
            Self::Simplified => "Noto Sans CJK SC",
            Self::Taiwan => "Noto Sans CJK TC",
            Self::HongKong => "Noto Sans CJK HK",
            Self::Japan => "Noto Sans CJK JP",
            Self::Korea => "Noto Sans CJK KR",
        }
    }

    /// 中日韩字体按地区分版本时家族名末尾的标记（Noto Sans CJK SC、思源黑体 TW、更纱黑体 J）。
    fn family_suffixes(self) -> &'static [&'static str] {
        match self {
            Self::Simplified => &["SC", "CN"],
            Self::Taiwan => &["TC", "TW"],
            Self::HongKong => &["HK", "HC", "TC"],
            Self::Japan => &["JP", "J"],
            Self::Korea => &["KR", "K"],
        }
    }

    fn fontconfig_language(self) -> &'static str {
        match self {
            Self::Simplified => "zh-cn",
            Self::Taiwan => "zh-tw",
            Self::HongKong => "zh-hk",
            Self::Japan => "ja",
            Self::Korea => "ko",
        }
    }
}

/// 同一套中日韩字体换成 `region` 的版本：fontconfig 在几个地区版本字形覆盖一样时随便挑一个
/// （没配置过的系统给中文挑的是 Noto Sans CJK KR），汉字就成了别的地区的写法。装着对应版本才换，
/// 不是分地区命名的字体原样返回。
fn regional_variant(database: &fontdb::Database, family: &str, region: HanRegion) -> String {
    let base = [
        HanRegion::Simplified,
        HanRegion::Taiwan,
        HanRegion::HongKong,
        HanRegion::Japan,
        HanRegion::Korea,
    ]
    .into_iter()
    .flat_map(HanRegion::family_suffixes)
    .find_map(|suffix| family.strip_suffix(suffix)?.strip_suffix(' '));
    let installed = |name: &str| {
        database
            .faces()
            .any(|face| face.families.iter().any(|(known, _)| known == name))
    };
    base.into_iter()
        .flat_map(|base| {
            region
                .family_suffixes()
                .iter()
                .map(move |suffix| format!("{base} {suffix}"))
        })
        .find(|variant| installed(variant))
        .unwrap_or_else(|| family.to_owned())
}

/// 汉字、注音、假名、谚文的回退：先用 fontconfig 给界面语言排好的、支持这门语言的黑体（换成
/// 对应地区的版本），再找对应写法的 Noto Sans CJK，其余文字照排版库的列表。
///
/// 排版库只认得 Noto CJK；系统没装时按字体加载顺序挑第一个有这个字的，会在中文界面挑到
/// 日文宋体，一个词里还会因为缺字混进第二种字体。
#[derive(Clone, Copy)]
pub struct CjkFallback {
    han: &'static [&'static str],
    kana: &'static [&'static str],
    hangul: &'static [&'static str],
    forbidden: &'static [&'static str],
}

impl CjkFallback {
    /// 每个进程只建一次，列表做成 `'static`（回退接口要求的类型）。`variant` 把系统挑的字体
    /// 换成某个地区的版本（`regional_variant`）。
    fn new(
        region: HanRegion,
        system: &[String],
        variant: impl Fn(&str, HanRegion) -> String,
    ) -> Self {
        let list = |region: HanRegion| -> &'static [&'static str] {
            let mut families: Vec<&'static str> = Vec::new();
            for family in system {
                let family = variant(family, region);
                if !families.contains(&family.as_str()) {
                    families.push(Box::leak(family.into_boxed_str()));
                }
            }
            if !families.contains(&region.noto_family()) {
                families.push(region.noto_family());
            }
            Box::leak(families.into_boxed_slice())
        };
        Self {
            han: list(region),
            kana: list(HanRegion::Japan),
            hangul: list(HanRegion::Korea),
            forbidden: PlatformFallback.forbidden_fallback(),
        }
    }

    /// 再禁掉这些宋体、明体一类的中日韩字体：排版库在列表里都找不到这个字时会「随便找个有这个
    /// 字的」，不禁的话就落到它们上面。系统里一款黑体都没有（回退里只有没装的 Noto）时不禁，
    /// 不然中文全成方框。
    fn forbidding(mut self, not_sans: &[String]) -> Self {
        let has_sans = self.han.len() > 1;
        if has_sans && !not_sans.is_empty() {
            let mut forbidden: Vec<&'static str> = self.forbidden.to_vec();
            forbidden.extend(
                not_sans
                    .iter()
                    .map(|family| &*Box::leak(family.clone().into_boxed_str())),
            );
            self.forbidden = Box::leak(forbidden.into_boxed_slice());
        }
        self
    }
}

impl Fallback for CjkFallback {
    fn common_fallback(&self) -> &[&'static str] {
        PlatformFallback.common_fallback()
    }

    fn forbidden_fallback(&self) -> &[&'static str] {
        self.forbidden
    }

    fn script_fallback(&self, script: Script, locale: &str) -> &[&'static str] {
        match script {
            Script::Han | Script::Bopomofo => self.han,
            Script::Hiragana | Script::Katakana => self.kana,
            Script::Hangul => self.hangul,
            _ => PlatformFallback.script_fallback(script, locale),
        }
    }
}

/// fontconfig 排好的候选：每条「家族 US 支持的语言 RS」，语言用 `|` 隔开。
struct Candidates {
    records: Vec<(String, Vec<String>)>,
}

impl Candidates {
    fn parse(sorted: &str) -> Self {
        let records = sorted
            .split('\u{1e}')
            .filter_map(|record| {
                let (family, languages) = record.split_once('\u{1f}')?;
                let family = family.trim();
                (!family.is_empty()).then(|| {
                    (
                        family.to_owned(),
                        languages.split('|').map(str::to_owned).collect(),
                    )
                })
            })
            .collect();
        Self { records }
    }

    /// 支持 `language` 的黑体，按 fontconfig 的先后、去重。只取第一个不行：常见的配置让
    /// sans-serif 先用一款西文字体、再接中文字体，fontconfig 的头一个答案就没有汉字，汉字回退
    /// 整个落空，排版库按字重挑随便哪个有这个字的字体——常规字挑到黑体，粗体挑到只有宋体才有
    /// 的 Bold（论坛 17520 #10）。
    fn sans_supporting(&self, language: &str) -> Vec<String> {
        self.unique(|family, languages| {
            !is_not_sans(family) && languages.iter().any(|supported| supported == language)
        })
    }

    /// 支持任何一种中日韩语言的宋体、明体、楷体、仿宋。
    fn not_sans_cjk(&self) -> Vec<String> {
        const CJK: [&str; 5] = ["zh-cn", "zh-tw", "zh-hk", "ja", "ko"];
        self.unique(|family, languages| {
            is_not_sans(family)
                && languages
                    .iter()
                    .any(|supported| CJK.contains(&supported.as_str()))
        })
    }

    fn unique(&self, wanted: impl Fn(&str, &[String]) -> bool) -> Vec<String> {
        let mut families: Vec<String> = Vec::new();
        for (family, languages) in &self.records {
            if wanted(family, languages) && !families.contains(family) {
                families.push(family.clone());
            }
        }
        families
    }
}

#[cfg(test)]
#[path = "fonts_tests.rs"]
mod tests;

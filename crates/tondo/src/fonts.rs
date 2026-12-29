//! 界面用哪些字体：跟随系统（fontconfig）或用户选的，以及汉字等的回退。
//!
//! 界面字一律用黑体（无衬线）：宋体、明体、楷体、仿宋不进汉字回退，系统里有黑体时连「随便
//! 找个有这个字的字体」那一步也不许落到它们上面。

use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::OnceLock;
use std::time::Duration;

use cosmic_text::{fontdb, Fallback, FontSystem, PlatformFallback};
use unicode_script::Script;

/// fontconfig 首次运行可能要重建缓存；超过这个时间就放弃，界面继续用排版库默认字体。
const FONTCONFIG_QUERY_TIMEOUT: Duration = Duration::from_millis(300);

/// 家族名里带这些的是宋体、明体、楷体、仿宋一类（fontconfig 不区分衬线与否，只能按名字认）。
const NOT_SANS_MARKERS: [&str; 13] = [
    "serif", "song", "ming", "mincho", "batang", "myeongjo", "myungjo", "kai", "fangsong",
    "simsun", "宋", "明", "楷",
];

/// 按系统和用户选的家族（空串 = 跟随系统；选了但没装也跟随系统）定下界面字体、等宽字体和
/// 中日韩回退，返回装好这些的字体库和回退（回退另外交出来：排版库拿走以后读不回来，画 SVG
/// 里的字也要照它找）。
///
/// 排版库把 sans-serif 写死成 "Open Sans"、monospace 写死成 "Noto Sans Mono"，系统没装时
/// 逐字回退，中英文就会落到不同字体。这里改的是家族别名本身。
fn adopt_system_fonts(
    font_system: FontSystem,
    interface: &str,
    monospace: &str,
) -> (FontSystem, CjkFallback) {
    let region = HanRegion::of_locale(font_system.locale());
    let language = region.fontconfig_language();
    let answers = ask_fontconfig(language);
    let (locale, mut database) = font_system.into_locale_and_db();
    let system = |family: &Option<String>| {
        family
            .as_deref()
            .map(|family| regional_variant(&database, family, region))
    };
    let sans = chosen_or_system(&database, interface, system(&answers.sans));
    let mono = chosen_or_system(&database, monospace, system(&answers.mono));
    // 回退和 fontconfig 的回答一样一个进程一份：列表要做成 `'static`，每次建都漏一份。
    static FALLBACK: OnceLock<CjkFallback> = OnceLock::new();
    let fallback = *FALLBACK.get_or_init(|| {
        let han = answers.candidates.sans_supporting(language);
        CjkFallback::new(region, &han, |family, region| {
            regional_variant(&database, family, region)
        })
        .forbidding(&answers.candidates.not_sans_cjk())
    });
    if let Some(family) = sans {
        database.set_sans_serif_family(family);
    }
    if let Some(family) = mono {
        database.set_monospace_family(family);
    }
    (
        FontSystem::new_with_locale_and_db_and_fallback(locale, database, fallback),
        fallback,
    )
}

/// 先在另一个线程上问着 fontconfig：排版库读字体列表（`FontSystem::new` 起 `fc-list`）的同时问，比读完再问快十几
/// 毫秒。之后的 [`adopt_system_fonts`] 直接用答案，还没问完就等它。问的语言和排版库一样按系统语言定。
fn ask_fontconfig_ahead() {
    let locale = sys_locale::get_locale().unwrap_or_default();
    let language = HanRegion::of_locale(&locale).fontconfig_language();
    let _ = std::thread::Builder::new()
        .name("tondo-fontconfig".into())
        .spawn(move || ask_fontconfig(language));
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

/// 整个进程共用的界面字体。第一次要读三十来毫秒（列字体、问 fontconfig），别在界面线程上头一个调。
pub fn interface_fonts() -> &'static InterfaceFonts {
    static INTERFACE_FONTS: OnceLock<InterfaceFonts> = OnceLock::new();
    INTERFACE_FONTS.get_or_init(|| {
        ask_fontconfig_ahead();
        let (interface, monospace) = CHOSEN_FAMILIES.get_or_init(Default::default);
        let (adopted, fallback) = adopt_system_fonts(FontSystem::new(), interface, monospace);
        let (locale, database) = adopted.into_locale_and_db();
        assert!(
            !database.is_empty(),
            "no fonts are installed on this system; install one, such as Noto Sans, and start again"
        );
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

/// `fc-match -s` 排好的候选：每条「家族 US 支持的语言 RS」，语言用 `|` 隔开。
#[derive(Default)]
struct Candidates {
    records: Vec<(String, Vec<String>)>,
}

impl Candidates {
    fn parse(stdout: &[u8]) -> Self {
        let records = String::from_utf8_lossy(stdout)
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

/// fontconfig 对这台机器的回答：拉丁字母用的无衬线、等宽家族（按英文问），和按界面语言排好的无衬线候选。
#[derive(Default)]
struct Answers {
    sans: Option<String>,
    mono: Option<String>,
    candidates: Candidates,
}

/// 问 fontconfig。一个进程只问一次：主程序的界面库和每个 Tondo 运行时（设置窗口每开一次一个）都要，配置一样、
/// 答案一样；`language` 来自系统语言，进程里不变。三个查询并行跑，只等最慢的那个。
///
/// 不在进程里调 libfontconfig：问是快一点（三个 `fc-match` 合计 CPU 约 30 毫秒，进程里约 15），可它读进来的配置和
/// 字体缓存一直留在进程里，常驻内存多 4 MB 多（2026-12-14 量的，900 款字体）。
fn ask_fontconfig(language: &str) -> &'static Answers {
    static ANSWERS: OnceLock<Answers> = OnceLock::new();
    ANSWERS.get_or_init(|| {
        // 拉丁字母的字体按英文问：中文环境下 fontconfig 给 sans-serif 的是中文字体（没配置过时常是韩文版
        // Noto CJK），西文也会用它；汉字另走回退。
        let family = |pattern| start_query("fc-match", &["-f", "%{family[0]}", pattern]);
        let sans = family("sans-serif:lang=en");
        let mono = family("monospace:lang=en");
        let candidates = start_query(
            "fc-match",
            &[
                "-s",
                "-f",
                "%{family[0]}\u{1f}%{lang}\u{1e}",
                &format!("sans-serif:lang={language}"),
            ],
        );
        Answers {
            sans: finish_query(sans).and_then(|stdout| parse_fontconfig_family(&stdout)),
            mono: finish_query(mono).and_then(|stdout| parse_fontconfig_family(&stdout)),
            candidates: finish_query(candidates)
                .map(|stdout| Candidates::parse(&stdout))
                .unwrap_or_default(),
        }
    })
}

/// 在另一个线程上问，边跑边收答案。等它退出了再读的话，答案比管道装得下的长就互相等死，白等到超时：管道平时装
/// 64 KB，可一个用户开的管道多了内核只给 8 KB，字体多的机器上候选这一条就不止。
fn start_query(program: &str, args: &[&str]) -> Receiver<Vec<u8>> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let (answer, answered) = mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("tondo-fontconfig".into())
        .spawn(move || match command.output() {
            // 收的人等不及走了：答案不要了，让它跑完，字体缓存照样建好给下次用。
            Ok(output) => drop(answer.send(output.stdout)),
            Err(error) => tracing::warn!(%error, ?command, "fontconfig query could not start"),
        })
        .inspect_err(|error| tracing::warn!(%error, "no thread to ask fontconfig on"));
    answered
}

fn finish_query(answered: Receiver<Vec<u8>>) -> Option<Vec<u8>> {
    answered
        .recv_timeout(FONTCONFIG_QUERY_TIMEOUT)
        .inspect_err(
            |error| tracing::warn!(%error, "fontconfig did not answer; keeping default fonts"),
        )
        .ok()
}

fn parse_fontconfig_family(stdout: &[u8]) -> Option<String> {
    let family = String::from_utf8_lossy(stdout)
        .lines()
        .next()?
        .trim()
        .to_owned();
    (!family.is_empty()).then_some(family)
}

#[cfg(test)]
#[path = "fonts_tests.rs"]
mod tests;

//! 在进程里直接问 fontconfig 系统有哪些字体、各用哪款，一次问完就把它整个放掉。
//!
//! 原来起一个 `fc-list`、三个 `fc-match`：每个都要从头读一遍配置，合起来 48 ms 的 CPU；在这里读一遍，问完放掉，14 ms，
//! 常驻内存多不到 1 MB（2026-12-29，912 款字体）。

use std::ffi::{CStr, CString};
use std::path::PathBuf;
use std::ptr;
use std::sync::Mutex;

use cosmic_text::fontconfig_faces::FONT_LIST_FORMAT;
use fontconfig_sys::statics::LIB_RESULT;
use fontconfig_sys::{Fc, FcBool, FcChar8, FcMatchPattern, FcPattern, FcResultMatch, FcStrList};

/// 每条「家族 US 支持的语言 RS」。
pub(crate) const CANDIDATE_FORMAT: &str = "%{family[0]}\u{1f}%{lang}\u{1e}";

/// 列字体时要的几样（[`FONT_LIST_FORMAT`] 里用到的）。
const LISTED: [&CStr; 10] = [
    c"file",
    c"index",
    c"variable",
    c"slant",
    c"weight",
    c"width",
    c"spacing",
    c"postscriptname",
    c"family",
    c"familylang",
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Answers {
    /// 照着哪些设置文件、字体文件夹答的：都没动过时，再问一遍还是这些答案。还没有的文件夹也在里面。
    pub(crate) sources: Vec<PathBuf>,
    /// 所有字体，按 [`FONT_LIST_FORMAT`] 一款一条。
    pub(crate) faces: String,
    /// 拉丁字母用的无衬线、等宽家族。按英文问：中文环境下 fontconfig 给 sans-serif 的是中文字体（没配置过时常是韩文版
    /// Noto CJK），西文也会用它；汉字另走回退。
    pub(crate) sans: Option<String>,
    pub(crate) mono: Option<String>,
    /// 按界面语言排好先后的无衬线家族，各支持哪些语言（用 `|` 隔开），一款一条。
    pub(crate) candidates: String,
}

/// `language` 是界面语言（fontconfig 的写法）。没装 fontconfig、它的配置读不了时是 `None`。
pub(crate) fn ask(language: &str) -> Option<Answers> {
    // 配置是整个进程一份的：一处问完放掉时，别处不能正问着。
    static ASKING: Mutex<()> = Mutex::new(());
    let _asking = ASKING.lock().expect("问 fontconfig 不会崩");
    let library = LIB_RESULT
        .as_ref()
        .inspect_err(|error| tracing::warn!(%error, "libfontconfig could not be loaded"))
        .ok()?;
    // SAFETY: 不带参数；读配置、字体缓存，头一次用这台机器时在这里建缓存。
    if unsafe { (library.FcInit)() } == 0 {
        tracing::warn!("fontconfig could not load its configuration");
        return None;
    }
    let fontconfig = Fontconfig(library);
    let sorted_by =
        CString::new(format!("sans-serif:lang={language}")).expect("语言代码里没有 NUL");
    let answers = std::thread::scope(|scope| {
        // 读好的配置可以几个线程一起查（fontconfig 2.10.91 起）。
        let candidates = scope.spawn(|| fontconfig.candidates(&sorted_by));
        Answers {
            sources: fontconfig.sources(),
            sans: fontconfig.family(c"sans-serif:lang=en"),
            mono: fontconfig.family(c"monospace:lang=en"),
            faces: fontconfig.faces(),
            candidates: candidates.join().expect("问 fontconfig 的线程不会崩"),
        }
    });
    // SAFETY: 上面拿到的模式、字体集都放掉了，别处要问的在等 `ASKING`。
    unsafe { (library.FcFini)() };
    Some(answers)
}

/// 用户自己的设置一样都没有时，fontconfig 不说它找过哪里；后来建了这些，答案就变了。
fn personal_settings() -> impl Iterator<Item = PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let settings = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(home.as_ref()?.join(".config")));
    let in_settings = ["fontconfig", "fontconfig/conf.d", "fontconfig/fonts.conf"];
    let in_home = [".fonts.conf", ".fonts.conf.d"];
    let settings = settings.into_iter();
    let home = home.into_iter();
    settings
        .flat_map(move |folder| in_settings.map(|name| folder.join(name)))
        .chain(home.flat_map(move |folder| in_home.map(|name| folder.join(name))))
}

/// 读好了配置的 fontconfig。
struct Fontconfig(&'static Fc);

impl Fontconfig {
    /// 读过的设置文件和它们所在的文件夹（往里加一份也算动过）、所有字体文件夹（连里面一层层的）。
    fn sources(&self) -> Vec<PathBuf> {
        let Self(library) = self;
        // SAFETY: 配置读好了；名单由 `listed` 放掉。
        let (settings, fonts) = unsafe {
            (
                self.listed((library.FcConfigGetConfigFiles)(ptr::null_mut())),
                self.listed((library.FcConfigGetFontDirs)(ptr::null_mut())),
            )
        };
        let folders = settings
            .iter()
            .filter_map(|file| Some(file.parent()?.to_owned()));
        let mut sources: Vec<PathBuf> = folders.chain(personal_settings()).collect();
        sources.extend(settings);
        sources.extend(fonts);
        sources.sort_unstable();
        sources.dedup();
        sources
    }

    /// 名单里的路径，读完把名单放掉。
    ///
    /// # Safety
    ///
    /// `list` 是 fontconfig 刚给的。
    unsafe fn listed(&self, list: *mut FcStrList) -> Vec<PathBuf> {
        let Self(library) = self;
        let mut paths = Vec::new();
        loop {
            let path = (library.FcStrListNext)(list);
            if path.is_null() {
                break;
            }
            let path = CStr::from_ptr(path.cast()).to_string_lossy();
            paths.push(PathBuf::from(path.into_owned()));
        }
        (library.FcStrListDone)(list);
        paths
    }

    /// 按配置补全 `wanted`（`sans-serif:lang=en` 这种写法），交给 `ask` 问，问完放掉。
    fn with_pattern<T>(&self, wanted: &CStr, ask: impl FnOnce(*mut FcPattern) -> T) -> T {
        let Self(library) = self;
        // SAFETY: `wanted` 以 NUL 结尾；写法是我们自己的，解析得出来，得到的模式在这里建、在这里放。
        unsafe {
            let pattern = (library.FcNameParse)(wanted.as_ptr().cast());
            (library.FcConfigSubstitute)(ptr::null_mut(), pattern, FcMatchPattern);
            (library.FcDefaultSubstitute)(pattern);
            let answer = ask(pattern);
            (library.FcPatternDestroy)(pattern);
            answer
        }
    }

    /// `wanted` 用哪个家族；一款字体都没装时没有。
    fn family(&self, wanted: &CStr) -> Option<String> {
        let Self(library) = self;
        self.with_pattern(wanted, |pattern| {
            let mut result = FcResultMatch;
            // SAFETY: `pattern` 是活着的；找到的那款由我们放。
            unsafe {
                let found = (library.FcFontMatch)(ptr::null_mut(), pattern, &mut result);
                if found.is_null() {
                    return None;
                }
                let family = self.format(found, c"%{family[0]}");
                (library.FcPatternDestroy)(found);
                (!family.is_empty()).then_some(family)
            }
        })
    }

    fn candidates(&self, wanted: &CStr) -> String {
        let Self(library) = self;
        let format = CString::new(CANDIDATE_FORMAT).expect("里面没有 NUL");
        // 和 `fc-match -s` 一样去掉没带来新字的。
        const TRIM: FcBool = 1;
        self.with_pattern(wanted, |pattern| {
            let mut result = FcResultMatch;
            let mut candidates = String::new();
            // SAFETY: `pattern` 是活着的；排好的一组、每款补全的那份都由我们放。
            unsafe {
                let sorted = (library.FcFontSort)(
                    ptr::null_mut(),
                    pattern,
                    TRIM,
                    ptr::null_mut(),
                    &mut result,
                );
                if sorted.is_null() {
                    return candidates;
                }
                for index in 0..(*sorted).nfont as usize {
                    let font = *(*sorted).fonts.add(index);
                    let whole = (library.FcFontRenderPrepare)(ptr::null_mut(), pattern, font);
                    candidates.push_str(&self.format(whole, &format));
                    (library.FcPatternDestroy)(whole);
                }
                (library.FcFontSetDestroy)(sorted);
            }
            candidates
        })
    }

    fn faces(&self) -> String {
        let Self(library) = self;
        let format = CString::new(FONT_LIST_FORMAT).expect("里面没有 NUL");
        let mut faces = String::new();
        // SAFETY: 这几样东西在这里建、在这里放；列出来的字体在放掉那一组之前都活着。
        unsafe {
            let every = (library.FcPatternCreate)();
            let listed = (library.FcObjectSetCreate)();
            for object in LISTED {
                (library.FcObjectSetAdd)(listed, object.as_ptr());
            }
            let fonts = (library.FcFontList)(ptr::null_mut(), every, listed);
            for index in 0..(*fonts).nfont as usize {
                faces.push_str(&self.format(*(*fonts).fonts.add(index), &format));
            }
            (library.FcFontSetDestroy)(fonts);
            (library.FcObjectSetDestroy)(listed);
            (library.FcPatternDestroy)(every);
        }
        faces
    }

    /// 按 `format` 写出 `font` 的几样。
    ///
    /// # Safety
    ///
    /// `font` 是活着的。
    unsafe fn format(&self, font: *mut FcPattern, format: &CStr) -> String {
        let Self(library) = self;
        let written: *mut FcChar8 = (library.FcPatternFormat)(font, format.as_ptr().cast());
        assert!(!written.is_null(), "格式是我们自己写的，一定写得出来");
        let text = CStr::from_ptr(written.cast())
            .to_string_lossy()
            .into_owned();
        (library.FcStrFree)(written);
        text
    }
}

#[cfg(test)]
#[path = "fontconfig_tests.rs"]
mod tests;

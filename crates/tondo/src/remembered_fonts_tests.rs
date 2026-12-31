//! 记住的字体只在和当时一模一样的情形下用；别的情形都当没记过，照旧去问。

use std::fs;
use std::time::Duration;

use super::*;

/// 一个装字体的文件夹，和照着它问到的答案。
struct Asked {
    folder: PathBuf,
    record: PathBuf,
    answers: Answers,
}

impl Asked {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("tondo-{name}-{}", std::process::id()));
        let fonts = folder.join("fonts");
        fs::create_dir_all(&fonts).unwrap();
        fs::write(fonts.join("Old.ttf"), "").unwrap();
        let answers = Answers {
            sources: vec![folder.join("fonts.conf"), fonts],
            faces: "Old.ttf\u{1f}0\u{1e}".to_owned(),
            sans: Some("宋体 Sans".to_owned()),
            mono: None,
            candidates: "Old\u{1f}zh-cn|en\u{1e}".to_owned(),
        };
        let record = folder.join("cache/fonts/tondo");
        Self {
            folder,
            record,
            answers,
        }
    }

    /// 文件夹刚建好，说成是一分钟以后问的才算早就停下来了。
    fn remembered(name: &str) -> Self {
        let asked = Self::new(name);
        let later = SystemTime::now() + Duration::from_secs(60);
        remember(&asked.record, "zh-cn", &asked.answers, later).unwrap();
        assert_eq!(asked.recalled().as_ref(), Some(&asked.answers));
        asked
    }

    fn recalled(&self) -> Option<Answers> {
        recall(&self.record, "zh-cn")
    }
}

impl Drop for Asked {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.folder).unwrap();
    }
}

#[test]
fn fonts_are_asked_for_again_once_one_is_installed_or_removed() {
    let asked = Asked::remembered("installed");
    fs::write(asked.folder.join("fonts/New.ttf"), "").unwrap();
    assert_eq!(asked.recalled(), None);

    let asked = Asked::remembered("removed");
    fs::remove_file(asked.folder.join("fonts/Old.ttf")).unwrap();
    assert_eq!(asked.recalled(), None);
}

/// 问的时候还没有的设置文件，后来写了一份。
#[test]
fn fonts_are_asked_for_again_once_settings_appear() {
    let asked = Asked::remembered("settings");
    fs::write(asked.folder.join("fonts.conf"), "").unwrap();
    assert_eq!(asked.recalled(), None);
}

/// 换进来的文件夹修改时间和原来的一样（有的系统全设成同一个时间）。
#[test]
fn a_swapped_folder_with_the_same_time_is_noticed() {
    let asked = Asked::remembered("swapped");
    let fonts = asked.folder.join("fonts");
    let modified = fs::metadata(&fonts).unwrap().modified().unwrap();
    fs::rename(&fonts, asked.folder.join("before")).unwrap();
    fs::create_dir(&fonts).unwrap();
    fs::File::open(&fonts)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    assert_eq!(asked.recalled(), None);
}

#[test]
fn another_language_or_environment_is_asked_about_again() {
    let asked = Asked::remembered("language");
    assert_eq!(recall(&asked.record, "ja"), None);
    let of = |file: Option<&str>| describe("ja", &[("FONTCONFIG_FILE", file.map(OsString::from))]);
    assert_ne!(of(None), of(Some("")));
    assert_ne!(of(Some("a")), of(Some("b")));
}

/// 断电、写到一半、别的程序改过：每一处截断、每一个字节改掉都认得出来，不会读出半份字体。
#[test]
fn a_damaged_record_is_never_used() {
    let asked = Asked::remembered("damaged");
    let whole = fs::read(&asked.record).unwrap();
    for length in 0..whole.len() {
        fs::write(&asked.record, &whole[..length]).unwrap();
        assert_eq!(asked.recalled(), None, "只剩 {length} 字节");
    }
    for changed in 0..whole.len() {
        let mut damaged = whole.clone();
        damaged[changed] ^= 1;
        fs::write(&asked.record, damaged).unwrap();
        assert_eq!(asked.recalled(), None, "第 {changed} 个字节改了");
    }
    fs::write(&asked.record, whole).unwrap();
    assert_eq!(asked.recalled().as_ref(), Some(&asked.answers));
}

/// 正在装字体的时候问的，答案可能是装到一半的，记住了就一直少几款。
#[test]
fn fonts_still_being_installed_are_not_remembered() {
    let asked = Asked::new("installing");
    remember(&asked.record, "zh-cn", &asked.answers, SystemTime::now()).unwrap();
    assert!(!asked.record.exists());
}

/// 记不下来也不在缓存目录里留东西：每开一次多一个，没人会去清。
#[test]
fn a_record_that_cannot_be_written_leaves_nothing_behind() {
    let asked = Asked::new("unwritable");
    fs::create_dir_all(&asked.record).unwrap();
    let later = SystemTime::now() + Duration::from_secs(60);
    remember(&asked.record, "zh-cn", &asked.answers, later).unwrap_err();
    let folder = asked.record.parent().unwrap();
    assert_eq!(fs::read_dir(folder).unwrap().count(), 1);
    assert_eq!(asked.recalled(), None);
}

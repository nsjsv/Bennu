use std::sync::Arc;

use cosmic_text::fontdb;
use unicode_script::Script;

use super::*;

/// 只有名字的字体（选字体、换地区版本只看名字，不读字形）。
fn database_with_families(families: &[&str]) -> fontdb::Database {
    let mut database = fontdb::Database::new();
    for family in families {
        database.push_face_info(fontdb::FaceInfo {
            id: fontdb::ID::dummy(),
            source: fontdb::Source::Binary(Arc::new(Vec::<u8>::new())),
            index: 0,
            families: vec![((*family).to_owned(), fontdb::Language::English_UnitedStates)],
            post_script_name: (*family).replace(' ', ""),
            style: fontdb::Style::Normal,
            weight: fontdb::Weight::NORMAL,
            stretch: fontdb::Stretch::Normal,
            monospaced: false,
        });
    }
    database
}

#[test]
fn takes_the_first_family_line() {
    assert_eq!(
        parse_fontconfig_family(b"Noto Sans\n"),
        Some("Noto Sans".to_owned())
    );
    assert_eq!(
        parse_fontconfig_family(b"  Noto Sans CJK SC \nignored"),
        Some("Noto Sans CJK SC".to_owned())
    );
}

#[test]
fn rejects_empty_output() {
    assert_eq!(parse_fontconfig_family(b""), None);
    assert_eq!(parse_fontconfig_family(b"   \n"), None);
}

/// sans-serif 先配了一款西文字体时，fontconfig 排在头一个的没有汉字；汉字要用排在后面、真正支持
/// 简中的黑体，按 fontconfig 的先后。日文宋体这种不支持简中的不算，支持简中的宋体也不算。
#[test]
fn han_candidates_are_the_sorted_families_that_support_the_language() {
    let sorted = "Noto Sans\u{1f}aa|af|en|fr\u{1e}\
WenQuanYi Micro Hei\u{1f}en|ja|zh-cn|zh-tw\u{1e}\
Source Han Serif JP\u{1f}en|ja\u{1e}\
WenQuanYi Micro Hei\u{1f}en|zh-cn\u{1e}\
Noto Serif CJK SC\u{1f}ja|ko|zh-cn\u{1e}\
Sarasa UI SC\u{1f}zh-cn\u{1e}\
Broken\u{1e}";
    let candidates = Candidates::parse(sorted.as_bytes());
    assert_eq!(
        candidates.sans_supporting("zh-cn"),
        ["WenQuanYi Micro Hei", "Sarasa UI SC"]
    );
    assert_eq!(candidates.sans_supporting("ja"), ["WenQuanYi Micro Hei"]);
    // zh-cn 只能整项相等，zh-cn 的前缀 zh 不算。
    assert!(candidates.sans_supporting("zh").is_empty());
}

/// 界面字一律黑体：宋体、明体、楷体、仿宋都认得出来，明说是黑体（带 Sans）的不误伤。
#[test]
fn song_ming_kai_and_fangsong_families_are_not_sans() {
    for family in [
        "Noto Serif CJK SC",
        "Source Han Serif",
        "思源宋体",
        "AR PL UMing CN",
        "AR PL UKai TW",
        "LXGW WenKai",
        "SimSun",
        "FangSong",
        "MS Mincho",
        "Nanum Myeongjo",
    ] {
        assert!(is_not_sans(family), "{family}");
    }
    for family in [
        "Noto Sans CJK SC",
        "Source Han Sans SC",
        "WenQuanYi Micro Hei",
        "Sarasa UI SC",
        "HarmonyOS Sans SC",
        "Microsoft Sans Serif",
        "Droid Sans Fallback",
    ] {
        assert!(!is_not_sans(family), "{family}");
    }
}

/// 有黑体时，支持中日韩的宋体一类全部禁掉，「随便找个有这个字的字体」那一步也落不到它们上面；
/// 西文的衬线字体不在其中。一款黑体都没有时不禁，不然中文全成方框。
#[test]
fn not_sans_cjk_families_are_forbidden_once_a_sans_family_exists() {
    let sorted = "Noto Sans\u{1f}en\u{1e}\
DejaVu Serif\u{1f}en|fr\u{1e}\
WenQuanYi Zen Hei\u{1f}zh-cn\u{1e}\
AR PL UMing CN\u{1f}zh-cn|zh-tw\u{1e}\
Noto Serif CJK JP\u{1f}ja\u{1e}";
    let candidates = Candidates::parse(sorted.as_bytes());
    let same = |family: &str, _region: HanRegion| family.to_owned();
    let not_sans = candidates.not_sans_cjk();
    assert_eq!(not_sans, ["AR PL UMing CN", "Noto Serif CJK JP"]);

    let with_sans = CjkFallback::new(
        HanRegion::Simplified,
        &candidates.sans_supporting("zh-cn"),
        same,
    )
    .forbidding(&not_sans);
    for family in &not_sans {
        assert!(
            with_sans.forbidden_fallback().contains(&family.as_str()),
            "{family}"
        );
    }
    assert!(!with_sans.forbidden_fallback().contains(&"DejaVu Serif"));

    let only_serif = CjkFallback::new(HanRegion::Simplified, &[], same).forbidding(&not_sans);
    assert!(!only_serif.forbidden_fallback().contains(&"AR PL UMing CN"));
}

/// 系统挑出的几款都排在 Noto CJK 前面，换成对应地区的版本后重复的只留一个。
#[test]
fn every_han_candidate_goes_before_noto() {
    let database = database_with_families(&["Sarasa UI J", "Sarasa UI SC"]);
    let fallback = CjkFallback::new(
        HanRegion::Simplified,
        &[
            "WenQuanYi Micro Hei".to_owned(),
            "Sarasa UI J".to_owned(),
            "Sarasa UI SC".to_owned(),
        ],
        |family, region| regional_variant(&database, family, region),
    );
    assert_eq!(
        fallback.script_fallback(Script::Han, "zh-CN"),
        ["WenQuanYi Micro Hei", "Sarasa UI SC", "Noto Sans CJK SC"]
    );
}

/// 界面语言决定汉字按哪个地区的写法；带地区的日文、韩文也要认出来（排版库只认光秃秃的 ja、ko）。
#[test]
fn the_interface_language_picks_the_han_region() {
    for (locale, region) in [
        ("zh-CN", HanRegion::Simplified),
        ("zh_CN", HanRegion::Simplified),
        ("zh-Hans-SG", HanRegion::Simplified),
        ("zh-TW", HanRegion::Taiwan),
        ("zh-Hant", HanRegion::Taiwan),
        ("zh-HK", HanRegion::HongKong),
        ("ja-JP", HanRegion::Japan),
        ("ja", HanRegion::Japan),
        ("ko-KR", HanRegion::Korea),
        ("en-US", HanRegion::Simplified),
        ("", HanRegion::Simplified),
    ] {
        assert_eq!(HanRegion::of_locale(locale), region, "{locale}");
    }
}

/// 汉字先用系统给的（换成对应地区的版本），再找对应写法的 Noto CJK；假名、谚文各按日、韩；
/// 别的文字照旧。
#[test]
fn cjk_scripts_fall_back_to_the_system_choice_then_noto() {
    let same = |family: &str, _region: HanRegion| family.to_owned();
    let fallback = CjkFallback::new(HanRegion::Taiwan, &["WenQuanYi Zen Hei".to_owned()], same);
    assert_eq!(
        fallback.script_fallback(Script::Han, "zh-TW"),
        ["WenQuanYi Zen Hei", "Noto Sans CJK TC"]
    );
    assert_eq!(
        fallback.script_fallback(Script::Katakana, "zh-TW"),
        ["WenQuanYi Zen Hei", "Noto Sans CJK JP"]
    );
    assert_eq!(
        fallback.script_fallback(Script::Hangul, "zh-TW"),
        ["WenQuanYi Zen Hei", "Noto Sans CJK KR"]
    );
    assert_eq!(
        fallback.script_fallback(Script::Arabic, "zh-TW"),
        PlatformFallback.script_fallback(Script::Arabic, "zh-TW")
    );

    let without_system = CjkFallback::new(HanRegion::Simplified, &[], same);
    assert_eq!(
        without_system.script_fallback(Script::Han, "zh-CN"),
        ["Noto Sans CJK SC"]
    );

    // 系统挑的是韩文版 Noto CJK：换成简中版以后与 Noto 那一项相同，不重复。
    let database = database_with_families(&["Noto Sans CJK KR", "Noto Sans CJK SC"]);
    let korean = CjkFallback::new(
        HanRegion::Simplified,
        &["Noto Sans CJK KR".to_owned()],
        |family, region| regional_variant(&database, family, region),
    );
    assert_eq!(
        korean.script_fallback(Script::Han, "zh-CN"),
        ["Noto Sans CJK SC"]
    );
    assert_eq!(
        korean.script_fallback(Script::Hangul, "zh-CN"),
        ["Noto Sans CJK KR"]
    );
}

/// 分地区命名的字体换成界面语言的版本（装着才换）；不分地区的原样。
#[test]
fn a_regional_cjk_family_is_swapped_for_the_interface_region() {
    let database = database_with_families(&[
        "Noto Sans CJK KR",
        "Noto Sans CJK SC",
        "Source Han Sans TW",
        "Sarasa UI J",
        "Sarasa UI SC",
    ]);
    let variant = |family, region| regional_variant(&database, family, region);
    assert_eq!(
        variant("Noto Sans CJK KR", HanRegion::Simplified),
        "Noto Sans CJK SC"
    );
    assert_eq!(
        variant("Sarasa UI J", HanRegion::Simplified),
        "Sarasa UI SC"
    );
    assert_eq!(
        variant("Noto Sans CJK SC", HanRegion::Korea),
        "Noto Sans CJK KR"
    );
    // 没装对应版本：保持原样。
    assert_eq!(
        variant("Source Han Sans TW", HanRegion::Simplified),
        "Source Han Sans TW"
    );
    assert_eq!(
        variant("WenQuanYi Zen Hei", HanRegion::Japan),
        "WenQuanYi Zen Hei"
    );
    assert_eq!(variant("Noto Sans", HanRegion::Simplified), "Noto Sans");
}

/// 选了没装的字体等于跟随系统；没选也跟随系统。
#[test]
fn a_missing_choice_follows_the_system() {
    let database = database_with_families(&["Fira Sans"]);
    let system = || Some("System Sans".to_owned());
    assert_eq!(
        chosen_or_system(&database, "Fira Sans", system()),
        Some("Fira Sans".to_owned())
    );
    assert_eq!(chosen_or_system(&database, "Gone Sans", system()), system());
    assert_eq!(chosen_or_system(&database, "", system()), system());
}

/// 答案再长也收得全：比管道装得下的长时，等它退出了才读就会互相等死。
#[test]
fn an_answer_longer_than_the_pipe_arrives_whole() {
    let answered = start_query("head", &["-c", "300000", "/dev/zero"]);
    assert_eq!(
        finish_query(answered).map(|answer| answer.len()),
        Some(300_000)
    );
}

const CHOSEN_FONT_CHILD_ENV: &str = "TONDO_CHOSEN_FONT_TEST";

/// 子进程那一头：字体库一个进程定一次，和别的测试分开跑。
#[test]
fn chosen_font_test_child() {
    if std::env::var_os(CHOSEN_FONT_CHILD_ENV).is_none() {
        return;
    }
    choose_families("Iced-Icons", "Iced-Icons");
    let mut text = crate::TextSystem::new();
    let laid_out_with = text.fonts().db();
    for alias in [fontdb::Family::SansSerif, fontdb::Family::Monospace] {
        assert_eq!(laid_out_with.family_name(&alias), "Iced-Icons");
        assert_eq!(interface_fonts().database.family_name(&alias), "Iced-Icons");
    }
}

/// 用户选的字体用在界面排的字上，不只是字体库里记着（0.7.0 的头两个测试版就是选了不起作用）。
#[test]
fn the_interface_is_laid_out_in_the_chosen_fonts() {
    let config = std::env::temp_dir().join(format!("tondo-chosen-font-{}", std::process::id()));
    let fonts = concat!(env!("CARGO_MANIFEST_DIR"), "/test-data/fonts");
    std::fs::write(
        &config,
        format!("<fontconfig><dir>{fonts}</dir><cachedir prefix=\"xdg\">tondo-test</cachedir></fontconfig>"),
    )
    .expect("write a fontconfig file");
    let child = Command::new(std::env::current_exe().expect("locate the test executable"))
        .args(["--exact", "fonts::tests::chosen_font_test_child"])
        .env(CHOSEN_FONT_CHILD_ENV, "1")
        .env("FONTCONFIG_FILE", &config)
        .output()
        .expect("run the child");
    std::fs::remove_file(&config).expect("remove the fontconfig file");
    assert!(
        child.status.success(),
        "{}",
        String::from_utf8_lossy(&child.stdout)
    );
}

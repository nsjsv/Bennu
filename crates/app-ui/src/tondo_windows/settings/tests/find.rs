//! 设置里搜：打字列出搜到的，点了、回车跳到那一行。

use std::collections::BTreeSet;

use file_search::{SearchPathPreferences, VersionedSearchPathPreferences};

use super::*;
use crate::model::{SearchEndpointState, SearchServiceDiagnostic, SearchServiceDiagnosticKind};
use crate::tondo_windows::{setting_names, SettingPlace, SettingsDestination, SoughtSetting};

/// 名单里的每一处在它那一页上都真有，跳过去会亮。
#[test]
fn every_listed_setting_is_on_its_page_and_lights_up() {
    let mut browser = browser_on(SettingsCategory::General);
    // 索引服务连不上、设置读到了：索引那一页各组都在，也没有一直转着的圈。
    let service = &mut browser.search_service;
    service.endpoint = SearchEndpointState::Unavailable {
        diagnostic: SearchServiceDiagnostic::new(
            SearchServiceDiagnosticKind::EndpointUnavailable,
            "socket missing",
        ),
    };
    service.path_settings.confirmed = Some(VersionedSearchPathPreferences {
        revision: 1,
        preferences: SearchPathPreferences::default(),
    });
    let mut missing = Vec::new();
    for name in setting_names() {
        let category = name.category;
        browser.selected_settings_category = category;
        browser.sought_setting = Some(SoughtSetting {
            place: name.place.clone(),
            turn: 0,
        });
        let window = open(&browser);
        // 亮着的那一行过一会儿要叫醒一次好淡掉；别的都停了。
        if window.runtime.next_wakeup(window.window).is_none() {
            missing.push((category, name.place));
        }
        browser.sought_setting = None;
        let quiet = open(&browser);
        assert!(
            quiet.runtime.next_wakeup(quiet.window).is_none(),
            "没在找：{category:?} 那一页什么也不等"
        );
    }
    assert!(missing.is_empty(), "{missing:#?}");
}

/// 新加了一项设置要记得放进名单：页上带名字的开关、下拉框、分段都搜得到。
#[test]
fn every_named_control_on_the_pages_can_be_found() {
    let listed: BTreeSet<String> = setting_names()
        .into_iter()
        .filter(|name| matches!(name.place, SettingPlace::Row(_)))
        .map(|name| name.place.name().to_owned())
        .collect();
    let mut left_out = BTreeSet::new();
    let mut seen = 0;
    for category in SettingsCategory::ALL {
        let browser = browser_on(category);
        let mut window = open(&browser);
        for name in window.named(&[Role::Switch, Role::ComboBox, Role::RadioGroup]) {
            seen += 1;
            if !listed.contains(&name) {
                left_out.insert(name);
            }
        }
    }
    assert!(seen > 20, "页上的控件带着名字：{seen}");
    assert!(left_out.is_empty(), "{left_out:#?}");
}

fn type_in_search(window: &mut Opened, words: &str) {
    let press = |text: &str| (Key::Other, Some(text.to_owned()));
    let (key, text) = press("f");
    let ctrl = Modifiers {
        ctrl: true,
        ..Modifiers::default()
    };
    window.key(key, text.as_deref(), ctrl);
    window.settle();
    window.type_text(words);
    window.settle();
}

#[test]
fn enter_goes_to_the_first_match_and_a_click_to_that_one() {
    let browser = browser_on(SettingsCategory::General);
    let mut window = open(&browser);
    type_in_search(&mut window, "font");
    window.sent();
    window.key(Key::Enter, None, Modifiers::default());
    let sent = window.sent();
    let sought = |name: &str| SettingsDestination {
        category: SettingsCategory::Appearance,
        place: Some(SettingPlace::Row(name.to_owned())),
    };
    assert!(
        matches!(sent.as_slice(), [Message::SettingSought(to)] if *to == sought("Interface font")),
        "{sent:?}"
    );
    let spot = window.words("Text size");
    window.click(spot);
    let sent = window.sent();
    assert!(
        matches!(sent.as_slice(), [Message::SettingSought(to)] if *to == sought("Text size")),
        "{sent:?}"
    );
}

/// 正看着的那一条再点一次也跳：滚走了、亮过了的重新来。
#[test]
fn the_setting_already_shown_can_be_sought_again() {
    let mut browser = browser_on(SettingsCategory::Appearance);
    let place = SettingPlace::Row("Text size".to_owned());
    browser.sought_setting = Some(SoughtSetting { place, turn: 0 });
    let mut window = open(&browser);
    type_in_search(&mut window, "font");
    window.sent();
    let spot = window.words("Text size");
    window.click(spot);
    assert!(matches!(
        window.sent().as_slice(),
        [Message::SettingSought(..)]
    ));
}

/// 名字就是它的排在前面，只是别的叫法对得上的在后。
#[test]
fn a_setting_by_that_name_comes_before_ones_also_called_that() {
    let named: Vec<_> = super::super::names::matching_settings("font")
        .into_iter()
        .map(|(_, name)| name.place.name().to_owned())
        .collect();
    let place = |name: &str| named.iter().position(|each| each == name);
    assert!(place("Interface font") < place("Text size"), "{named:?}");
}

/// 打着字时 Esc 只把字清掉，分类回来；再按一下才是关窗口。
#[test]
fn escape_clears_the_words_before_it_closes_the_window() {
    let browser = browser_on(SettingsCategory::General);
    let mut window = open(&browser);
    type_in_search(&mut window, "font");
    assert!(window.find("About").is_none(), "换成了搜到的");
    window.sent();
    window.key(Key::Escape, None, Modifiers::default());
    window.settle();
    assert!(window.find("About").is_some(), "分类回来了");
    assert!(window.sent().is_empty(), "没告诉主窗口要关");
    window.key(Key::Escape, None, Modifiers::default());
    assert!(
        matches!(window.sent().as_slice(), [Message::SideWindowKey(..)]),
        "再按才关"
    );
}

/// 搜的是别的说法、快捷键页里的命令，也找得到。
#[test]
fn other_names_and_shortcut_commands_are_found_too() {
    let found = |words: &str| {
        super::super::names::matching_settings(words)
            .into_iter()
            .map(|(_, name)| (name.category, name.place.name().to_owned()))
            .collect::<Vec<_>>()
    };
    assert!(found("夜间").contains(&(SettingsCategory::Appearance, "Mode".to_owned())));
    let copy = ShortcutAction::Copy.label();
    assert!(found(&copy).contains(&(SettingsCategory::Shortcuts, copy.clone())));
    assert!(found("没有这种设置").is_empty());
}

use std::path::PathBuf;

use super::*;

fn application(desktop_id: &str, name: &str) -> Application {
    Application {
        desktop_id: desktop_id.to_owned(),
        name: name.to_owned(),
        icon: Some(ApplicationIcon::Named(
            desktop_id.trim_end_matches(".desktop").to_owned(),
        )),
    }
}

fn markdown_types() -> OpenWithTypes {
    OpenWithTypes {
        listed: "text/markdown".to_owned(),
        default_for: Some("text/markdown".to_owned()),
    }
}

fn listed_state() -> OpenWithState {
    let mut state = OpenWithState::new(vec![PathBuf::from("/notes/a.md")], None);
    state.accept_listing(
        markdown_types(),
        TypeApplications {
            default: Some(application("viewer.desktop", "Viewer")),
            recommended: vec![application("reader.desktop", "Reader")],
            related: vec![application("editor.desktop", "Text Editor")],
        },
    );
    state
}

fn shown(rows: &[OpenWithRow<'_>]) -> Vec<String> {
    rows.iter()
        .map(|row| match row {
            OpenWithRow::Section(section) => format!("{section:?}"),
            OpenWithRow::Application(application) => application.desktop_id.clone(),
            OpenWithRow::ShowAll => "show all".to_owned(),
            OpenWithRow::LoadingOthers => "loading".to_owned(),
            OpenWithRow::Command(command_line) => format!("command {command_line}"),
        })
        .collect()
}

#[test]
fn nothing_is_listed_until_the_types_are_known() {
    let state = OpenWithState::new(vec![PathBuf::from("/notes/a.md")], None);

    assert!(state.rows().is_empty());
    assert!(!state.offers_default());
    assert_eq!(state.first_launch(), None);
}

#[test]
fn programs_come_in_groups_and_the_rest_behind_show_all() {
    let mut state = listed_state();
    state.accept_listing(
        markdown_types(),
        TypeApplications {
            default: Some(application("viewer.desktop", "Viewer")),
            recommended: Vec::new(),
            related: vec![application("editor.desktop", "Text Editor")],
        },
    );

    assert_eq!(
        shown(&state.rows()),
        [
            "Default",
            "viewer.desktop",
            "Related",
            "editor.desktop",
            "show all"
        ]
    );
}

#[test]
fn showing_all_adds_the_other_programs_once() {
    let mut state = listed_state();

    assert!(state.begin_loading_others());
    assert!(!state.begin_loading_others());
    assert_eq!(
        shown(&state.rows())[6..],
        ["Other".to_owned(), "loading".to_owned()]
    );
    state.accept_others(vec![
        application("editor.desktop", "Text Editor"),
        application("image.desktop", "Image Viewer"),
    ]);
    assert_eq!(
        shown(&state.rows())[6..],
        ["Other".to_owned(), "image.desktop".to_owned()]
    );
}

#[test]
fn typing_searches_every_group_and_offers_the_text_as_a_command_last() {
    let mut state = listed_state();

    // 有字就要在全部程序里搜：只读一次。
    assert!(state.change_query(" view".to_owned()));
    assert!(!state.change_query("VIEW".to_owned()));
    state.accept_others(vec![
        application("image.desktop", "Image Viewer"),
        application("player.desktop", "Player"),
    ]);

    assert_eq!(
        shown(&state.rows()),
        [
            "Default",
            "viewer.desktop",
            "Other",
            "image.desktop",
            "command VIEW"
        ]
    );
    // 按 desktop ID 也能找到。
    state.change_query("player.desk".to_owned());
    assert_eq!(
        shown(&state.rows()),
        ["Other", "player.desktop", "command player.desk"]
    );
}

/// 回车只打开搜到的程序；搜不到时不把搜的词当命令跑，命令要点那一行（B-019）。
#[test]
fn enter_opens_the_first_program_and_never_runs_the_query_as_a_command() {
    let mut state = listed_state();
    state.change_query("reader".to_owned());
    assert_eq!(
        state.first_launch(),
        Some((
            ApplicationLaunch::Installed("reader.desktop".to_owned()),
            None
        ))
    );

    state.change_query("  mytool --fast  ".to_owned());
    state.accept_others(Vec::new());
    state.select_command_host(CommandHost::Terminal);
    assert_eq!(state.first_launch(), None);
    // 「运行命令」那一行还在，点它才跑。
    assert!(state
        .rows()
        .contains(&OpenWithRow::Command("mytool --fast")));
    assert_eq!(
        state.command_launch(),
        (
            ApplicationLaunch::Command {
                command_line: "mytool --fast".to_owned(),
                host: CommandHost::Terminal,
            },
            None
        )
    );
}

#[test]
fn the_default_is_set_only_when_asked_and_not_for_the_current_default() {
    let mut state = listed_state();
    assert!(state.offers_default());
    assert_eq!(state.application_launch("reader.desktop").1, None);

    state.select_set_as_default(true);
    assert_eq!(
        state.application_launch("reader.desktop").1.as_deref(),
        Some("text/markdown")
    );
    assert_eq!(state.application_launch("viewer.desktop").1, None);
    state.change_query("mytool".to_owned());
    assert_eq!(state.command_launch().1.as_deref(), Some("text/markdown"));
}

#[test]
fn mixed_types_and_folders_do_not_offer_a_default() {
    let mut state = OpenWithState::new(
        vec![PathBuf::from("/notes/a.md"), PathBuf::from("/notes/b.png")],
        None,
    );
    state.accept_listing(
        OpenWithTypes {
            listed: "text/markdown".to_owned(),
            default_for: None,
        },
        TypeApplications::default(),
    );
    state.select_set_as_default(true);

    assert!(!state.offers_default());
    assert_eq!(state.application_launch("reader.desktop").1, None);
    assert_eq!(state.rows(), [OpenWithRow::ShowAll]);
}

#[test]
fn icons_are_asked_for_once_per_program_and_kept_while_open() {
    let mut state = listed_state();
    let asked = |icons: Vec<(String, ApplicationIcon)>| {
        icons
            .into_iter()
            .map(|(desktop_id, _)| desktop_id)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        asked(state.listing_icons()),
        ["viewer.desktop", "reader.desktop", "editor.desktop"]
    );
    assert!(state.other_icons().is_empty());

    state.begin_loading_others();
    let mut without_icon = application("bare.desktop", "Bare");
    without_icon.icon = None;
    state.accept_others(vec![
        application("editor.desktop", "Text Editor"),
        application("image.desktop", "Image Viewer"),
        without_icon,
    ]);
    // 按类型列出的那些已经在解了；没有图标的不用解。
    assert_eq!(asked(state.other_icons()), ["image.desktop"]);

    assert!(state.icon("image.desktop").is_none());
    state.accept_icons(vec![(
        "image.desktop".to_owned(),
        tondo::Image::from_rgba(1, 1, vec![0, 0, 0, 255]).expect("一个像素四个字节"),
    )]);
    assert!(state.icon("image.desktop").is_some());
}

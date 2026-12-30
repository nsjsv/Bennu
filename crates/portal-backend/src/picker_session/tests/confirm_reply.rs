//! 确认回信载荷测试：choices 回传、SaveFile 扩展名补全与覆盖确认、
//! SaveFiles 批量目标、current_filter 回传。从 tests/mod.rs 拆出以守住
//! 800 行上限；共享构造器见 tests/mod.rs。

use super::*;

fn session_full(
    kind: PickerKind,
    filters: Vec<FilterRule>,
    choices: Vec<crate::picker_request::PickerChoice>,
) -> (PickerSession, oneshot::Receiver<PickerResolution>) {
    let (reply, receiver) = oneshot::channel();
    let base = tempfile::tempdir().unwrap();
    let mut request = spec(kind, filters);
    request.choices = choices;
    let session = PickerSession::new(
        &request,
        "/req/test".to_string(),
        base.keep(),
        crate::picker_session::DisplayChoices::viewing(crate::picker_session::PickerViewMode::List),
        reply,
    );
    (session, receiver)
}

fn session_with_choices(
    kind: PickerKind,
    choices: Vec<crate::picker_request::PickerChoice>,
) -> (PickerSession, oneshot::Receiver<PickerResolution>) {
    session_full(kind, Vec::new(), choices)
}

fn choice(id: &str, selected: &str) -> crate::picker_request::PickerChoice {
    crate::picker_request::PickerChoice {
        id: id.to_string(),
        label: id.to_string(),
        options: vec![
            ("true".to_string(), "开".to_string()),
            ("false".to_string(), "关".to_string()),
        ],
        selected: selected.to_string(),
    }
}

#[test]
fn choice_selection_updates_by_id_and_keeps_order() {
    let (mut session, _receiver) = session_with_choices(
        PickerKind::SaveFile { default_name: None },
        vec![choice("fmt", "false"), choice("tag", "false")],
    );
    session.update(SessionMessage::ChoiceSelected {
        id: "tag".to_string(),
        value: "true".to_string(),
    });
    // 回信按请求顺序携带全部 id+选中值。
    assert_eq!(
        session.selected_choices_for_reply(),
        vec![
            ("fmt".to_string(), "false".to_string()),
            ("tag".to_string(), "true".to_string())
        ]
    );
}

#[test]
fn unknown_choice_id_is_silently_ignored() {
    let (mut session, _receiver) = session_with_choices(
        PickerKind::OpenFile {
            multiple: false,
            directory: false,
        },
        vec![choice("fmt", "false")],
    );
    session.update(SessionMessage::ChoiceSelected {
        id: "ghost".to_string(),
        value: "true".to_string(),
    });
    assert_eq!(
        session.selected_choices_for_reply(),
        vec![("fmt".to_string(), "false".to_string())]
    );
}

#[test]
fn savefiles_confirm_requires_names_and_blocks_trash() {
    let (mut trash_session, mut receiver) = session(PickerKind::SaveFiles {
        default_names: vec!["a.txt".into(), "b.txt".into()],
    });
    assert!(trash_session.can_confirm());

    // 回收站视图禁止确认（与 SaveFile 同一守卫）。
    trash_session.update(SessionMessage::SidebarTrashPressed);
    trash_session.apply_scan(DirectoryScanResult {
        location: PickerLocation::Trash,
        outcome: Ok(DirectoryScanOutcome {
            entries: Vec::new(),
            ..Default::default()
        }),
    });
    assert!(!trash_session.can_confirm());
    assert!(matches!(
        press_confirm(&mut trash_session),
        SessionEffect::None
    ));
    assert!(receiver.try_recv().is_err());

    // 空名字列表禁用确认。
    let (empty_session, _empty_receiver) = session(PickerKind::SaveFiles {
        default_names: Vec::new(),
    });
    assert!(!empty_session.can_confirm());
}

fn glob_filter(pattern: &str) -> Vec<FilterRule> {
    vec![FilterRule {
        name: "PNG".to_string(),
        patterns: vec![FilePattern::Glob(pattern.to_string())],
    }]
}

#[test]
fn savefile_extension_completion_lands_before_overwrite_check() {
    // 目录里已有 "照片.png"：输入 "照片" 补全后应命中覆盖确认，
    // 而不是静默生成 "照片.png"（AC2）。
    let existing = tempfile::tempdir().unwrap();
    let existing_png = existing.path().join("照片.png");
    fs::write(&existing_png, "x").unwrap();

    let (reply, receiver) = oneshot::channel();
    let mut request = spec(
        PickerKind::SaveFile {
            default_name: Some("照片".to_string()),
        },
        glob_filter("*.png"),
    );
    request.active_filter = Some(0);
    let mut session = PickerSession::new(
        &request,
        "/req/test".to_string(),
        existing.path().to_path_buf(),
        crate::picker_session::DisplayChoices::viewing(crate::picker_session::PickerViewMode::List),
        reply,
    );

    assert!(matches!(press_confirm(&mut session), SessionEffect::None));
    assert_eq!(session.overwrite_targets(), [existing_png.as_path()]);

    press_confirm(&mut session);
    assert!(matches!(
        receiver.blocking_recv().unwrap(),
        PickerResolution::Confirmed(payload) if payload.paths == vec![existing_png]
    ));
}

#[test]
fn savefile_without_filter_or_with_user_extension_stays_put() {
    let base = tempfile::tempdir().unwrap();

    // 无过滤：不补。
    let (reply, receiver) = oneshot::channel();
    let mut session = PickerSession::new(
        &spec(
            PickerKind::SaveFile {
                default_name: Some("照片".to_string()),
            },
            Vec::new(),
        ),
        "/req/test".to_string(),
        base.path().to_path_buf(),
        crate::picker_session::DisplayChoices::viewing(crate::picker_session::PickerViewMode::List),
        reply,
    );
    press_confirm(&mut session);
    assert!(matches!(
        receiver.blocking_recv().unwrap(),
        PickerResolution::Confirmed(payload) if payload.paths == vec![base.path().join("照片")]
    ));

    // 用户已带扩展名：不改写（无同名文件，直接确认）。
    let (reply, receiver) = oneshot::channel();
    let mut request = spec(
        PickerKind::SaveFile {
            default_name: Some("照片.bmp".to_string()),
        },
        glob_filter("*.png"),
    );
    request.active_filter = Some(0);
    let mut session = PickerSession::new(
        &request,
        "/req/test".to_string(),
        base.path().to_path_buf(),
        crate::picker_session::DisplayChoices::viewing(crate::picker_session::PickerViewMode::List),
        reply,
    );
    press_confirm(&mut session);
    assert!(matches!(
        receiver.blocking_recv().unwrap(),
        PickerResolution::Confirmed(payload) if payload.paths == vec![base.path().join("照片.bmp")]
    ));
}

#[test]
fn savefiles_confirm_returns_all_targets_and_conflict_gates_overwrite() {
    let base = tempfile::tempdir().unwrap();
    fs::write(base.path().join("b.txt"), "x").unwrap();

    let names: Vec<std::ffi::OsString> = vec!["a.txt".into(), "b.txt".into(), "c.txt".into()];
    let mut request = spec(
        PickerKind::SaveFiles {
            default_names: names.clone(),
        },
        Vec::new(),
    );
    request.choices = vec![choice("fmt", "pdf")];
    let (reply, mut receiver) = oneshot::channel();
    let mut session = PickerSession::new(
        &request,
        "/req/test".to_string(),
        base.path().to_path_buf(),
        crate::picker_session::DisplayChoices::viewing(crate::picker_session::PickerViewMode::List),
        reply,
    );

    // 第一次确认：b.txt 冲突 → 只把冲突子集送进覆盖确认，不完成。
    assert!(matches!(press_confirm(&mut session), SessionEffect::None));
    assert_eq!(
        session.overwrite_targets(),
        [base.path().join("b.txt").as_path()]
    );
    // 确认未完成前不回信。
    assert!(receiver.try_recv().is_err());

    // 二次确认：返回全部目标（含未冲突项）+ choices 回传。
    press_confirm(&mut session);
    let PickerResolution::Confirmed(payload) = receiver.blocking_recv().unwrap() else {
        panic!("应为 Confirmed 载荷");
    };
    assert_eq!(
        payload.paths,
        names
            .iter()
            .map(|name| base.path().join(name))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        payload.choices,
        vec![("fmt".to_string(), "pdf".to_string())]
    );
    // 无过滤规则：不带 current_filter。
    assert_eq!(payload.current_filter, None);
}

#[test]
fn confirmed_reply_carries_active_filter_rule() {
    let (mut session, receiver) = session_full(
        PickerKind::OpenFile {
            multiple: false,
            directory: false,
        },
        glob_filter("*.png"),
        Vec::new(),
    );
    let entries = vec![DirectoryEntry::new(
        session.current_directory().unwrap().join("a.png"),
        FileKind::File,
        file_core::entry::EntryMetadata::default(),
        false,
    )];
    session.apply_scan(DirectoryScanResult {
        location: session.location().clone(),
        outcome: Ok(DirectoryScanOutcome {
            entries,
            ..Default::default()
        }),
    });
    session.update(session.entry_click(0, false, false));
    press_confirm(&mut session);
    let PickerResolution::Confirmed(payload) = receiver.blocking_recv().unwrap() else {
        panic!("应为 Confirmed 载荷");
    };
    // 结构与传入规则一致（R4）。
    assert_eq!(
        payload.current_filter,
        Some(FilterRule {
            name: "PNG".to_string(),
            patterns: vec![FilePattern::Glob("*.png".to_string())],
        })
    );
}

fn saving_as(name: &str, folder: &Path) -> (PickerSession, oneshot::Receiver<PickerResolution>) {
    let (reply, receiver) = oneshot::channel();
    let kind = PickerKind::SaveFile {
        default_name: Some(name.to_string()),
    };
    let mut request = spec(kind, glob_filter("*.png"));
    request.filters.push(FilterRule {
        name: "JPG".to_string(),
        patterns: vec![FilePattern::Glob("*.jpg".to_string())],
    });
    request.active_filter = Some(0);
    let view =
        crate::picker_session::DisplayChoices::viewing(crate::picker_session::PickerViewMode::List);
    let session = PickerSession::new(
        &request,
        "/req/test".to_string(),
        folder.to_path_buf(),
        view,
        reply,
    );
    (session, receiver)
}

/// 答应覆盖的是问的那一份：问完换了文件夹、换了格式，再点保存存的是眼前这个地方，不许盖掉原来那一份。
#[test]
fn agreeing_to_overwrite_counts_only_for_the_file_asked_about() {
    let base = tempfile::tempdir().unwrap();
    let elsewhere = base.path().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    fs::write(base.path().join("photo.png"), "x").unwrap();
    let moves = [
        (
            SessionMessage::SidebarLocationPressed {
                path: elsewhere.clone(),
            },
            elsewhere.join("photo.png"),
        ),
        (
            SessionMessage::FilterSelected { rule: 1 },
            base.path().join("photo.jpg"),
        ),
    ];
    for (moved, saved) in moves {
        let (mut session, receiver) = saving_as("photo", base.path());
        press_confirm(&mut session);
        assert_eq!(
            session.overwrite_targets(),
            [base.path().join("photo.png").as_path()]
        );

        session.update(moved);
        assert!(session.overwrite_targets().is_empty());
        assert_eq!(session.accept_button_label(), tr!("Save"));

        press_confirm(&mut session);
        let PickerResolution::Confirmed(payload) = receiver.blocking_recv().unwrap() else {
            panic!("应为 Confirmed 载荷");
        };
        assert_eq!(payload.paths, [saved]);
    }
}

#[test]
fn a_place_nothing_can_be_saved_to_is_explained_instead_of_handed_over() {
    let base = tempfile::tempdir().unwrap();
    fs::write(base.path().join("note.txt"), "x").unwrap();
    let too_long = "长".repeat(100);
    for name in ["missing/photo.png", "note.txt/photo.png", &too_long] {
        let (mut session, mut receiver) = saving_as(name, base.path());
        press_confirm(&mut session);
        assert!(session.save_problem().is_some(), "{name}");
        assert!(receiver.try_recv().is_err(), "{name}");

        session.update(SessionMessage::NameInputChanged("photo.png".to_string()));
        assert_eq!(session.save_problem(), None);
        press_confirm(&mut session);
        assert!(receiver.try_recv().is_ok(), "{name}");
    }

    // 建好了缺的文件夹，再点一次就行。
    let (mut session, mut receiver) = saving_as("missing/photo.png", base.path());
    press_confirm(&mut session);
    fs::create_dir(base.path().join("missing")).unwrap();
    press_confirm(&mut session);
    assert!(receiver.try_recv().is_ok());
}

/// 点「保存」只交代要看哪里，自己不碰盘；看的时候又改了名字，迟来的回信说的就不是要存的那个了。
#[test]
fn an_answer_about_a_name_typed_over_meanwhile_is_not_used() {
    let base = tempfile::tempdir().unwrap();
    let (mut session, mut receiver) = saving_as("photo", base.path());
    let SessionEffect::CheckAnswer(unchecked) = session.update(SessionMessage::ConfirmPressed)
    else {
        panic!("要先在后台看");
    };
    session.update(SessionMessage::NameInputChanged("other".to_string()));

    let checked = now(confirm::check_answer(unchecked));
    session.update(SessionMessage::AnswerChecked(checked));

    assert!(receiver.try_recv().is_err());
    press_confirm(&mut session);
    assert!(matches!(
        receiver.try_recv().unwrap(),
        PickerResolution::Confirmed(payload) if payload.paths == [base.path().join("other.png")]
    ));
}

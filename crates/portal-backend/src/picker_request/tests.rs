use super::*;
use zbus::zvariant::Str;

fn options(pairs: Vec<(&str, Value<'static>)>) -> HashMap<String, Value<'static>> {
    pairs
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .collect()
}

#[test]
fn empty_options_yields_defaults() {
    let spec = PickerRequestSpec::from_options(
        PickerKind::OpenFile {
            multiple: false,
            directory: false,
        },
        "",
        &options(Vec::new()),
    );
    assert_eq!(
        spec.kind,
        PickerKind::OpenFile {
            multiple: false,
            directory: false
        }
    );
    assert_eq!(spec.accept_label, None);
    assert_eq!(spec.title, None);
    assert!(spec.filters.is_empty());
    assert_eq!(spec.active_filter, None);
}

#[test]
fn empty_title_normalizes_to_none() {
    let spec = PickerRequestSpec::from_options(
        PickerKind::SaveFile { default_name: None },
        "",
        &options(Vec::new()),
    );
    assert_eq!(spec.title, None);
}

#[test]
fn whitespace_title_normalizes_to_none() {
    let spec = PickerRequestSpec::from_options(
        PickerKind::SaveFile { default_name: None },
        " ",
        &options(Vec::new()),
    );
    assert_eq!(spec.title, None);
}

#[test]
fn caller_title_parses() {
    let spec = PickerRequestSpec::from_options(
        PickerKind::SaveFile { default_name: None },
        "导出报告",
        &options(Vec::new()),
    );
    assert_eq!(spec.title.as_deref(), Some("导出报告"));
}

#[test]
fn open_file_flags_parse() {
    let spec = PickerRequestSpec::from_options(
        PickerKind::OpenFile {
            multiple: false,
            directory: false,
        },
        "",
        &options(vec![
            ("multiple", Value::Bool(true)),
            ("directory", Value::Bool(true)),
            ("accept_label", Value::Str(Str::from("上传"))),
        ]),
    );
    assert_eq!(
        spec.kind,
        PickerKind::OpenFile {
            multiple: true,
            directory: true
        }
    );
    assert_eq!(spec.accept_label.as_deref(), Some("上传"));
}

#[test]
fn save_file_default_name_parses() {
    let spec = PickerRequestSpec::from_options(
        PickerKind::SaveFile { default_name: None },
        "",
        &options(vec![("current_name", Value::Str(Str::from("报告.pdf")))]),
    );
    assert_eq!(
        spec.kind,
        PickerKind::SaveFile {
            default_name: Some("报告.pdf".to_string())
        }
    );
}

/// 调用方建议的名字只当文件名用：带目录的只取最后一段，`..` 这种不是名字的不填。保存位置不会
/// 跑出界面上显示的文件夹。
#[test]
fn a_suggested_save_name_cannot_leave_the_shown_folder() {
    for (suggested, expected) in [
        ("../.config/autostart/evil.desktop", Some("evil.desktop")),
        ("/etc/passwd", Some("passwd")),
        ("..", None),
        ("/", None),
    ] {
        let spec = PickerRequestSpec::from_options(
            PickerKind::SaveFile { default_name: None },
            "",
            &options(vec![("current_name", Value::Str(Str::from(suggested)))]),
        );
        assert_eq!(
            spec.kind,
            PickerKind::SaveFile {
                default_name: expected.map(str::to_owned)
            },
            "{suggested}"
        );
    }
}

#[test]
fn multiple_flag_ignored_for_save_file() {
    let spec = PickerRequestSpec::from_options(
        PickerKind::SaveFile { default_name: None },
        "",
        &options(vec![("multiple", Value::Bool(true))]),
    );
    assert_eq!(spec.kind, PickerKind::SaveFile { default_name: None });
}

#[test]
fn current_folder_accepts_bytes_and_str() {
    for value in [
        Value::Str(Str::from("/tmp")),
        Value::Array(zbus::zvariant::Array::from(b"/tmp".to_vec())),
    ] {
        let spec = PickerRequestSpec::from_options(
            PickerKind::OpenFile {
                multiple: false,
                directory: false,
            },
            "",
            &options(vec![("current_folder", value)]),
        );
        assert_eq!(
            spec.start_folder.as_deref(),
            Some(std::path::Path::new("/tmp"))
        );
    }
}

#[test]
fn current_folder_bytes_drop_the_trailing_nul_and_keep_raw_bytes() {
    use std::os::unix::ffi::OsStrExt;
    // 真实调用方（GTK、ashpd）发的就是带结尾 \0 的字节串；非 UTF-8 文件名也得原样保留。
    for (bytes, expected) in [
        (
            b"/tmp/\xe7\x85\xa7\xe7\x89\x87\0".to_vec(),
            b"/tmp/\xe7\x85\xa7\xe7\x89\x87".to_vec(),
        ),
        (b"/tmp/raw-\xff\0".to_vec(), b"/tmp/raw-\xff".to_vec()),
    ] {
        let spec = PickerRequestSpec::from_options(
            PickerKind::OpenFile {
                multiple: false,
                directory: false,
            },
            "",
            &options(vec![(
                "current_folder",
                Value::Array(zbus::zvariant::Array::from(bytes)),
            )]),
        );
        assert_eq!(
            spec.start_folder
                .as_deref()
                .map(|path| path.as_os_str().as_bytes()),
            Some(expected.as_slice())
        );
    }
}

#[test]
fn save_current_file_sets_folder_and_name_over_the_other_options() {
    let spec = PickerRequestSpec::from_options(
        PickerKind::SaveFile { default_name: None },
        "",
        &options(vec![
            ("current_name", Value::Str(Str::from("新名字.txt"))),
            (
                "current_folder",
                Value::Array(zbus::zvariant::Array::from(b"/srv\0".to_vec())),
            ),
            (
                "current_file",
                Value::Array(zbus::zvariant::Array::from(
                    "/home/u/报告.pdf\0".as_bytes().to_vec(),
                )),
            ),
        ]),
    );
    assert_eq!(
        spec.kind,
        PickerKind::SaveFile {
            default_name: Some("报告.pdf".to_string())
        }
    );
    assert_eq!(spec.start_folder.as_deref(), Some(Path::new("/home/u")));
}

#[test]
fn current_file_is_ignored_outside_save_file() {
    let spec = PickerRequestSpec::from_options(
        PickerKind::OpenFile {
            multiple: false,
            directory: false,
        },
        "",
        &options(vec![(
            "current_file",
            Value::Array(zbus::zvariant::Array::from(b"/home/u/a.txt\0".to_vec())),
        )]),
    );
    assert_eq!(spec.start_folder, None);
}

#[test]
fn current_folder_rejects_relative_text() {
    let spec = PickerRequestSpec::from_options(
        PickerKind::OpenFile {
            multiple: false,
            directory: false,
        },
        "",
        &options(vec![("current_folder", Value::Str(Str::from("relative")))]),
    );
    assert_eq!(spec.start_folder, None);
}

#[test]
fn filter_rules_parse_with_current_filter_index() {
    let glob_pattern = Value::Structure(zbus::zvariant::Structure::from((0u32, "*.png")));
    let mime_pattern = Value::Structure(zbus::zvariant::Structure::from((1u32, "image/jpeg")));
    let png_rule = Value::Structure(zbus::zvariant::Structure::from((
        "PNG 图片",
        zbus::zvariant::Array::from(vec![glob_pattern]),
    )));
    let jpeg_rule = Value::Structure(zbus::zvariant::Structure::from((
        "JPEG 图片",
        zbus::zvariant::Array::from(vec![mime_pattern]),
    )));

    let filters = Value::Array(zbus::zvariant::Array::from(vec![
        png_rule.clone(),
        jpeg_rule.clone(),
    ]));
    let current = jpeg_rule;

    let spec = PickerRequestSpec::from_options(
        PickerKind::OpenFile {
            multiple: false,
            directory: false,
        },
        "",
        &options(vec![("filters", filters), ("current_filter", current)]),
    );

    assert_eq!(spec.filters.len(), 2);
    assert_eq!(spec.filters[0].name, "PNG 图片");
    assert_eq!(
        spec.filters[0].patterns,
        vec![FilePattern::Glob("*.png".to_string())]
    );
    assert_eq!(spec.active_filter, Some(1));
}

#[test]
fn malformed_filter_rule_is_skipped() {
    let broken = Value::Structure(zbus::zvariant::Structure::from((7u8, 9u8)));
    let spec = PickerRequestSpec::from_options(
        PickerKind::OpenFile {
            multiple: false,
            directory: false,
        },
        "",
        &options(vec![(
            "filters",
            Value::Array(zbus::zvariant::Array::from(vec![broken])),
        )]),
    );
    assert!(spec.filters.is_empty());
}

/// 构造一条 `a(ssa(ss)s)` 里的 choice 结构。
fn choice_value(id: &str, label: &str, opts: Vec<(&str, &str)>, selected: &str) -> Value<'static> {
    let options = zbus::zvariant::Array::from(
        opts.into_iter()
            .map(|(value, text)| {
                Value::Structure(zbus::zvariant::Structure::from((
                    value.to_string(),
                    text.to_string(),
                )))
            })
            .collect::<Vec<_>>(),
    );
    Value::Structure(zbus::zvariant::Structure::from((
        id.to_string(),
        label.to_string(),
        options,
        selected.to_string(),
    )))
}

/// 协议给的文件名：`aay`，每个以 `\0` 结尾。
fn file_names(names: &[&[u8]]) -> Value<'static> {
    Value::Array(zbus::zvariant::Array::from(
        names
            .iter()
            .map(|name| [*name, b"\0"].concat())
            .collect::<Vec<Vec<u8>>>(),
    ))
}

/// 一次保存多个文件：名字在 `files`（`aay`）里，按字节读、去掉结尾的 `\0`，不是 UTF-8 的名字
/// 原样保留。原来读不存在的 `current_names`，拿不到名字，点保存没反应（2026-12-07）。
#[test]
fn save_files_names_come_from_files_as_raw_bytes() {
    use std::os::unix::ffi::OsStrExt;

    let spec = PickerRequestSpec::from_options(
        PickerKind::SaveFiles {
            default_names: Vec::new(),
        },
        "",
        &options(vec![("files", file_names(&[b"a.txt", b"caf\xe9.txt"]))]),
    );
    let PickerKind::SaveFiles { default_names } = &spec.kind else {
        panic!("kind changed: {:?}", spec.kind);
    };
    assert_eq!(
        default_names
            .iter()
            .map(|name| name.as_bytes())
            .collect::<Vec<_>>(),
        [b"a.txt".as_slice(), b"caf\xe9.txt".as_slice()]
    );
}

/// 名字只取最后一段，空的、不是名字的丢掉：带 `../` 的名字不能让保存位置跑出选的文件夹。
#[test]
fn save_files_keep_only_the_last_part_of_each_name() {
    let spec = PickerRequestSpec::from_options(
        PickerKind::SaveFiles {
            default_names: vec!["stale".into()],
        },
        "",
        &options(vec![(
            "files",
            file_names(&[b"/tmp/a.txt", b"../escape.txt", b"", b".."]),
        )]),
    );
    assert_eq!(
        spec.kind,
        PickerKind::SaveFiles {
            default_names: vec!["a.txt".into(), "escape.txt".into()]
        }
    );

    // 不是数组的值不算名字。
    let spec = PickerRequestSpec::from_options(
        PickerKind::SaveFiles {
            default_names: Vec::new(),
        },
        "",
        &options(vec![("files", Value::Str(Str::from("a.txt")))]),
    );
    assert_eq!(
        spec.kind,
        PickerKind::SaveFiles {
            default_names: Vec::new()
        }
    );
}

#[test]
fn choices_parse_dropdown_form() {
    let spec = PickerRequestSpec::from_options(
        PickerKind::OpenFile {
            multiple: false,
            directory: false,
        },
        "",
        &options(vec![(
            "choices",
            Value::Array(zbus::zvariant::Array::from(vec![
                choice_value("fmt", "格式", vec![("pdf", "PDF"), ("docx", "DOCX")], "pdf"),
                choice_value("tag", "标签", vec![("a", "甲")], "b"),
            ])),
        )]),
    );
    assert_eq!(spec.choices.len(), 2);
    assert_eq!(spec.choices[0].id, "fmt");
    assert_eq!(spec.choices[0].label, "格式");
    assert_eq!(
        spec.choices[0].options,
        vec![
            ("pdf".to_string(), "PDF".to_string()),
            ("docx".to_string(), "DOCX".to_string())
        ]
    );
    assert_eq!(spec.choices[0].selected, "pdf");
    // current_value 不在 options 里仍保留（原样回传由调用方裁决）。
    assert_eq!(spec.choices[1].selected, "b");
}

#[test]
fn choices_parse_boolean_form_and_variant_wrapped_value() {
    let spec = PickerRequestSpec::from_options(
        PickerKind::SaveFile { default_name: None },
        "",
        &options(vec![
            // a{sv} 取值可能整体包在 variant 里（av 陷阱）。
            (
                "choices",
                Value::Value(Box::new(Value::Array(zbus::zvariant::Array::from(vec![
                    choice_value("compress", "压缩", Vec::new(), "true"),
                ])))),
            ),
        ]),
    );
    assert_eq!(spec.choices.len(), 1);
    assert_eq!(spec.choices[0].id, "compress");
    assert!(spec.choices[0].options.is_empty());
    assert_eq!(spec.choices[0].selected, "true");
}

#[test]
fn malformed_choice_entries_are_skipped() {
    let spec = PickerRequestSpec::from_options(
        PickerKind::OpenFile {
            multiple: false,
            directory: false,
        },
        "",
        &options(vec![(
            "choices",
            Value::Array(zbus::zvariant::Array::from(vec![
                Value::U8(7),
                Value::Structure(zbus::zvariant::Structure::from((
                    "bad".to_string(),
                    1u8,
                    2u8,
                ))),
                choice_value("ok", "可用", Vec::new(), "false"),
            ])),
        )]),
    );
    assert_eq!(spec.choices.len(), 1);
    assert_eq!(spec.choices[0].id, "ok");
}

#[test]
fn choices_parse_for_all_modes() {
    for kind_seed in [
        PickerKind::OpenFile {
            multiple: false,
            directory: false,
        },
        PickerKind::SaveFile { default_name: None },
        PickerKind::SaveFiles {
            default_names: Vec::new(),
        },
    ] {
        let spec = PickerRequestSpec::from_options(
            kind_seed,
            "",
            &options(vec![(
                "choices",
                Value::Array(zbus::zvariant::Array::from(vec![choice_value(
                    "fmt",
                    "格式",
                    vec![("pdf", "PDF")],
                    "pdf",
                )])),
            )]),
        );
        assert_eq!(spec.choices.len(), 1, "三种模式都要解析 choices");
    }
}

#[test]
fn the_accept_button_shows_no_shortcut_marks() {
    for (given, shown) in [
        ("_Open", "Open"),
        ("Save _As", "Save As"),
        ("打开(_O)", "打开"),
        ("a__b", "a_b"),
        ("Import (_)", "Import ()"),
        ("Upload", "Upload"),
    ] {
        let spec = PickerRequestSpec::from_options(
            PickerKind::SaveFile { default_name: None },
            "",
            &options(vec![("accept_label", Value::Str(given.into()))]),
        );
        assert_eq!(spec.accept_label.as_deref(), Some(shown), "{given}");
    }
}

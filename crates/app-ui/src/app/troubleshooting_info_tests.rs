use super::*;

fn app() -> AppSummary {
    AppSummary {
        startup_backend: "vulkan",
        gpu_preference: "display",
        interface_scale: 1.0,
        theme_mode: "dark",
        color_scheme: "default",
        accent_color: "scheme",
        language_setting: "system",
    }
}

#[test]
fn text_lists_the_environment_line_by_line() {
    let system = SystemSummary {
        distribution: Some("Arch Linux".to_owned()),
        kernel: Some("7.3.6-zen1-2-zen".to_owned()),
        desktop: Some("niri".to_owned()),
        display_protocol: Some("wayland"),
        locale: Some("zh_CN.UTF-8".to_owned()),
    };
    let text = troubleshooting_text(&app(), Some(1.25), &system);
    assert_eq!(
        text,
        format!(
            "Bennu {}\n\
             System: Arch Linux, kernel 7.3.6-zen1-2-zen\n\
             Desktop: niri, wayland\n\
             Renderer: CPU\n\
             Startup probe: vulkan, GPU preference: display\n\
             Scale: window 1.25, interface 1.00\n\
             Theme: dark, color scheme default, accent scheme\n\
             Language: system (zh_CN.UTF-8)",
            env!("CARGO_PKG_VERSION")
        )
    );
}

/// 读不到的项写 unknown，不会让整段文字出不来。
#[test]
fn missing_values_read_as_unknown() {
    let text = troubleshooting_text(&app(), None, &SystemSummary::default());
    assert!(text.contains("System: unknown, kernel unknown"), "{text}");
    assert!(text.contains("Desktop: unknown, unknown"), "{text}");
    assert!(text.contains("Scale: window unknown"), "{text}");
    assert!(text.contains("Language: system (unknown)"), "{text}");
}

#[test]
fn distribution_comes_from_pretty_name_then_name() {
    assert_eq!(
        pretty_name("NAME=\"Arch Linux\"\nPRETTY_NAME=\"Arch Linux\"\nID=arch\n").as_deref(),
        Some("Arch Linux")
    );
    assert_eq!(
        pretty_name("NAME='Fedora Linux'\nID=fedora\n").as_deref(),
        Some("Fedora Linux")
    );
    assert_eq!(
        pretty_name("PRETTY_NAME=\"\"\nNAME=Debian\n").as_deref(),
        Some("Debian")
    );
    assert_eq!(pretty_name("ID=unknown\n"), None);
}

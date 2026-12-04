use super::*;

fn renderer(backend: &str, adapter: &str) -> system::Information {
    system::Information {
        system_name: None,
        system_kernel: None,
        system_version: None,
        system_short_version: None,
        cpu_brand: String::new(),
        cpu_cores: None,
        memory_total: 0,
        memory_used: None,
        graphics_backend: backend.to_owned(),
        graphics_adapter: adapter.to_owned(),
    }
}

fn app() -> AppSummary {
    AppSummary {
        startup_backend: "vulkan",
        gpu_preference: "display",
        interface_scale: 1.0,
        theme_mode: "dark",
        color_scheme: "default",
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
    let text = troubleshooting_text(
        &app(),
        &renderer("Vulkan", "AMD Radeon 780M (radv Mesa 25.2.0)"),
        1.25,
        &system,
    );
    assert_eq!(
        text,
        format!(
            "Bennu {}\n\
             System: Arch Linux, kernel 7.3.6-zen1-2-zen\n\
             Desktop: niri, wayland\n\
             Renderer: Vulkan, AMD Radeon 780M (radv Mesa 25.2.0)\n\
             Startup probe: vulkan, GPU preference: display\n\
             Scale: window 1.25, interface 1.00\n\
             Theme: dark, color scheme default\n\
             Language: system (zh_CN.UTF-8)",
            env!("CARGO_PKG_VERSION")
        )
    );
}

/// 读不到的项写 unknown，不会让整段文字出不来。
#[test]
fn missing_values_read_as_unknown() {
    let text = troubleshooting_text(&app(), &renderer("", ""), 1.0, &SystemSummary::default());
    assert!(text.contains("System: unknown, kernel unknown"), "{text}");
    assert!(text.contains("Desktop: unknown, unknown"), "{text}");
    assert!(text.contains("Renderer: unknown, unknown"), "{text}");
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

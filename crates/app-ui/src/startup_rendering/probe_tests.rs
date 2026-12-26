use std::ffi::OsStr;
use std::path::PathBuf;

use super::*;

const PROBE_TEST_MODE_ENV: &str = "FILE_MANAGER_RENDERER_PROBE_TEST_MODE";
const INTEGRATED: ProbedCard = ProbedCard {
    backend: StartupRenderingBackend::Vulkan,
    power: PowerPreference::LowPower,
};

/// 子进程那一头：测试程序再起一遍自己、只跑这一条，照环境变量装成各种探针。
#[test]
fn renderer_probe_test_child() {
    match std::env::var(PROBE_TEST_MODE_ENV).as_deref() {
        Ok("usable") => println!("\n{}", INTEGRATED.report()),
        Ok("failure") => std::process::exit(7),
        Ok("timeout") => std::thread::sleep(Duration::from_secs(10)),
        Ok(_) | Err(_) => {}
    }
}

fn test_probe_command(mode: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().expect("locate test executable"));
    command
        .args([
            "--exact",
            "startup_rendering::probe::tests::renderer_probe_test_child",
            "--nocapture",
        ])
        .env(PROBE_TEST_MODE_ENV, mode)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    command
}

#[test]
fn the_probe_runs_ourselves_and_sees_only_the_card_it_should_try() {
    let executable = PathBuf::from("/tmp/bennu-renderer-probe-test");
    let display_gpu = DisplayRendererGpu::from_drm_ids("0x1002", "0x15bf");
    let command = probe_command(
        executable.clone(),
        RenderingGpuPreference::DisplayGpu,
        Some(&display_gpu),
    );

    assert_eq!(command.get_program(), executable.as_os_str());
    assert_eq!(
        command.get_args().collect::<Vec<_>>(),
        [OsStr::new(crate::command_line::RENDERER_PROBE_ARGUMENT)]
    );
    let variables = command
        .get_envs()
        .map(|(name, value)| Some((name.to_str()?, value?.to_str()?)))
        .collect::<Option<Vec<_>>>();
    assert_eq!(
        variables,
        Some(vec![
            ("MESA_VK_DEVICE_SELECT", "1002:15bf!"),
            ("VK_LOADER_DRIVERS_SELECT", "*amd*,*radeon*"),
            ("WGPU_POWER_PREF", "none"),
        ])
    );
}

#[test]
fn a_report_survives_what_drivers_print_and_nothing_else_counts() {
    for card in [INTEGRATED, ProbedCard::UNUSABLE] {
        let output = format!("driver says hello\n{}\n", card.report());
        assert_eq!(ProbedCard::from_output(output.as_bytes()), Some(card));
    }
    for output in [
        "",
        "bennu-renderer-probe\tgl\tnone",
        "bennu-renderer-probe\tvulkan\t$LD_PRELOAD",
        "bennu-renderer-probe\tvulkan\tlow\textra",
    ] {
        assert_eq!(ProbedCard::from_output(output.as_bytes()), None, "{output}");
    }
}

#[test]
fn a_frame_on_the_gpu_settles_it() {
    assert_eq!(
        conclusion_of(test_probe_command("usable"), Duration::from_secs(5)),
        Ok(INTEGRATED)
    );
}

/// 探针崩了或读回的像素不对（非零退出）：这条路确定不能用。
#[test]
fn probe_failure_is_a_verdict_against_the_gpu() {
    assert_eq!(
        conclusion_of(test_probe_command("failure"), Duration::from_secs(5)),
        Ok(ProbedCard::UNUSABLE)
    );
}

/// 起不来、超时、什么都没说：这次用软件画，但不当成显卡坏了。
#[test]
fn a_probe_that_never_answers_is_inconclusive() {
    let missing = Command::new("/path/that/does/not/exist");
    assert!(conclusion_of(missing, Duration::from_secs(1)).is_err());
    assert!(conclusion_of(test_probe_command("silent"), Duration::from_secs(5)).is_err());
    assert!(conclusion_of(test_probe_command("timeout"), Duration::from_millis(30)).is_err());
}

#[test]
fn probe_timeout_kills_and_reaps_the_child() {
    let mut child = test_probe_command("timeout")
        .spawn()
        .expect("spawn timeout probe child");

    assert!(wait_for_probe(&mut child, Duration::from_millis(30)).is_err());
    assert!(child.try_wait().expect("check reaped child").is_some());
}

//! 起探针子进程（见 `probe_process`）、等它、读它的回话。

use std::io::Read;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use desktop_linux::DisplayRendererGpu;
use tondo_gpu::wgpu::PowerPreference;

use super::{card_variables, power_from_name, power_name, StartupRenderingBackend};
use crate::config::RenderingGpuPreference;

const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
const REPORT_PREFIX: &str = "bennu-renderer-probe";

/// 试出来的：能不能在上面画，和向 wgpu 要卡时怎么说。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProbedCard {
    pub(crate) backend: StartupRenderingBackend,
    pub(crate) power: PowerPreference,
}

impl ProbedCard {
    /// 软件画不碰显卡驱动，哪里都画得出来。
    pub(crate) const UNUSABLE: Self = Self {
        backend: StartupRenderingBackend::Software,
        power: PowerPreference::None,
    };

    /// 探针写在标准输出上的一行。
    pub(super) fn report(self) -> String {
        format!(
            "{REPORT_PREFIX}\t{}\t{}",
            self.backend.name(),
            power_name(self.power)
        )
    }

    /// 驱动也可能往标准输出上写字，只认自己的那一行。
    fn from_output(output: &[u8]) -> Option<Self> {
        String::from_utf8_lossy(output).lines().find_map(|line| {
            let mut fields = line
                .strip_prefix(REPORT_PREFIX)?
                .strip_prefix('\t')?
                .split('\t');
            let card = Self {
                backend: StartupRenderingBackend::from_name(fields.next()?)?,
                power: power_from_name(fields.next()?)?,
            };
            fields.next().is_none().then_some(card)
        })
    }
}

/// 在 `display_gpu`（选高性能显卡时没有，由 wgpu 挑）上真画一帧试试。画不出来（崩了、读回的像素不对）也是
/// 结论，以后不再试；`Err` 是没得出结论（超时、起不来）和原因。
pub(super) fn probe_card(
    preference: RenderingGpuPreference,
    display_gpu: Option<&DisplayRendererGpu>,
) -> Result<ProbedCard, String> {
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    conclusion_of(
        probe_command(executable, preference, display_gpu),
        PROBE_TIMEOUT,
    )
}

fn probe_command(
    executable: std::path::PathBuf,
    preference: RenderingGpuPreference,
    display_gpu: Option<&DisplayRendererGpu>,
) -> Command {
    // 画桌面的卡是核显还是独显要探针问了驱动才知道；选高性能显卡时直接要强的。
    let power = match preference {
        RenderingGpuPreference::DisplayGpu => PowerPreference::None,
        RenderingGpuPreference::HighPerformanceGpu => PowerPreference::HighPerformance,
    };
    let mut command = Command::new(executable);
    command
        .arg(crate::command_line::RENDERER_PROBE_ARGUMENT)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for (name, value) in card_variables(display_gpu, power) {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    command
}

fn conclusion_of(mut command: Command, timeout: Duration) -> Result<ProbedCard, String> {
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    let status = wait_for_probe(&mut child, timeout)?;
    if !status.success() {
        return Ok(ProbedCard::UNUSABLE);
    }
    let mut output = Vec::new();
    child
        .stdout
        .take()
        .expect("标准输出接在管道上")
        .read_to_end(&mut output)
        .map_err(|error| error.to_string())?;
    ProbedCard::from_output(&output).ok_or_else(|| "the probe reported nothing".to_owned())
}

/// 等探针退出：子进程的 pidfd 在它退出时变为可读，poll 带超时等这一次，
/// 不反复查状态。没等到的杀掉、收掉。
fn wait_for_probe(child: &mut Child, timeout: Duration) -> Result<ExitStatus, String> {
    let gave_up = match child_exits_within(child, timeout) {
        Ok(true) => return child.wait().map_err(|error| error.to_string()),
        Ok(false) => format!("no answer within {timeout:?}"),
        Err(error) => error.to_string(),
    };
    // 正好自己退出了也没关系，反正要收。
    let _ = child.kill();
    child.wait().map_err(|error| error.to_string())?;
    Err(gave_up)
}

fn child_exits_within(child: &Child, timeout: Duration) -> rustix::io::Result<bool> {
    use rustix::event::{poll, PollFd, PollFlags, Timespec};
    use rustix::process::{pidfd_open, Pid, PidfdFlags};

    let pidfd = pidfd_open(Pid::from_child(child), PidfdFlags::empty())?;
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = Timespec::try_from(deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| rustix::io::Errno::INVAL)?;
        match poll(&mut [PollFd::new(&pidfd, PollFlags::IN)], Some(&remaining)) {
            Ok(ready) => return Ok(ready > 0),
            // 被信号打断不算结果，按剩余时间接着等。
            Err(rustix::io::Errno::INTR) => {}
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
#[path = "probe_tests.rs"]
mod tests;

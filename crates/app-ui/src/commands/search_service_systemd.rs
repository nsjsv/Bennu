use std::ffi::OsString;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use file_search::SearchRuntimeIdentity;
use tokio::process::Command;

use bennu_subprocess::read_bounded_child_output;

pub(super) use snapshot::{SearchUnitSnapshot, UnitActiveState};

const SEARCH_CONTROL_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(1);
/// 比 unit 的 TimeoutStopSec + TimeoutStartSec（30 + 30 秒）多留一点：超时由
/// systemd 判定并报失败，这里只防 systemctl 本身卡住。
const SEARCH_UNIT_JOB_TIMEOUT: Duration = Duration::from_secs(65);
const MAXIMUM_SYSTEMCTL_STDOUT_BYTES: usize = 64 * 1024;
const MAXIMUM_SYSTEMCTL_STDERR_BYTES: usize = 16 * 1024;
const REQUIRED_MEMORY_HIGH: u64 = 512_000_000;
const REQUIRED_MEMORY_MAX: u64 = 640_000_000;
const REQUIRED_MEMORY_SWAP_MAX: u64 = 0;
const MAXIMUM_SUPPORTED_BASE_PAGE_BYTES: u64 = 65_536;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SearchUnitAction {
    Show,
    DaemonReload,
    Start,
    Restart,
    Stop,
    KillControlGroup,
    ResetFailed,
}

impl SearchUnitAction {
    pub(super) fn arguments(self, runtime_identity: SearchRuntimeIdentity) -> Vec<OsString> {
        let arguments = match self {
            Self::Show => vec![
                "--user",
                "--no-pager",
                "--property=ActiveState",
                "--property=SubState",
                "--property=MainPID",
                "--property=ControlGroup",
                "--property=MemoryHigh",
                "--property=MemoryMax",
                "--property=MemorySwapMax",
                "--property=Slice",
                "--property=CPUQuotaPerSecUSec",
                "--property=Result",
                "--property=ExecMainStatus",
                "--property=NRestarts",
                "--property=FragmentPath",
                "--property=DropInPaths",
                "--property=ExecStart",
                "show",
            ],
            Self::DaemonReload => vec!["--user", "--no-pager", "daemon-reload"],
            // 不加 --no-block：unit 是 Type=notify，systemctl 等服务报就绪
            // （或启动失败、超时）才返回，返回即可直接确认端点。
            Self::Start => vec!["--user", "--no-pager", "start"],
            Self::Restart => vec!["--user", "--no-pager", "restart"],
            // 同样不加 --no-block：关索引要等进程真退出了才能删库。
            Self::Stop => vec!["--user", "--no-pager", "stop"],
            Self::KillControlGroup => vec![
                "--user",
                "--no-pager",
                "--signal=SIGKILL",
                "--kill-whom=all",
                "kill",
            ],
            Self::ResetFailed => vec!["--user", "--no-pager", "reset-failed"],
        };
        let mut arguments = arguments
            .into_iter()
            .map(OsString::from)
            .collect::<Vec<_>>();
        if self != Self::DaemonReload {
            arguments.push(OsString::from(runtime_identity.systemd_unit()));
        }
        arguments
    }

    /// start/restart/stop 要等 systemd 走完停止和启动（unit 里各最多 30 秒），
    /// 其余操作是即时的。
    fn attempt_timeout(self) -> Duration {
        match self {
            Self::Start | Self::Restart | Self::Stop => SEARCH_UNIT_JOB_TIMEOUT,
            Self::Show | Self::DaemonReload | Self::KillControlGroup | Self::ResetFailed => {
                SEARCH_CONTROL_ATTEMPT_TIMEOUT
            }
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Show => "show",
            Self::DaemonReload => "daemon-reload",
            Self::Start => "start",
            Self::Restart => "restart",
            Self::Stop => "stop",
            Self::KillControlGroup => "kill",
            Self::ResetFailed => "reset-failed",
        }
    }
}

pub(super) struct SearchUnitController {
    pub(super) runtime_identity: SearchRuntimeIdentity,
    pub(super) systemctl_executable: PathBuf,
    pub(super) cgroup_root: PathBuf,
}

impl SearchUnitController {
    pub(super) fn system(runtime_identity: SearchRuntimeIdentity) -> Self {
        Self {
            runtime_identity,
            systemctl_executable: PathBuf::from("systemctl"),
            cgroup_root: PathBuf::from("/sys/fs/cgroup"),
        }
    }

    pub(super) async fn execute(&self, action: SearchUnitAction) -> Result<String, String> {
        let systemd_unit = self.runtime_identity.systemd_unit();
        let mut command = Command::new(&self.systemctl_executable);
        command
            .args(action.arguments(self.runtime_identity))
            .kill_on_drop(true)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|error| {
            format!(
                "could not execute systemctl --user {} {}: {error}",
                action.name(),
                systemd_unit
            )
        })?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "systemctl stdout pipe was unavailable".to_owned())?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| "systemctl stderr pipe was unavailable".to_owned())?;
        let command_result = tokio::time::timeout(action.attempt_timeout(), async move {
            let (status_result, stdout_result, stderr_result) = tokio::join!(
                child.wait(),
                read_bounded_child_output(stdout, MAXIMUM_SYSTEMCTL_STDOUT_BYTES),
                read_bounded_child_output(stderr, MAXIMUM_SYSTEMCTL_STDERR_BYTES),
            );
            Ok::<_, std::io::Error>((status_result?, stdout_result?, stderr_result?))
        })
        .await
        .map_err(|_| {
            format!(
                "systemctl --user {} {} timed out",
                action.name(),
                systemd_unit
            )
        })?
        .map_err(|error| {
            format!(
                "could not collect systemctl --user {} {} output: {error}",
                action.name(),
                systemd_unit
            )
        })?;
        let (command_status, stdout_output, stderr_output) = command_result;

        if stdout_output.exceeded_limit {
            return Err(format!(
                "systemctl --user {} {} stdout exceeded {} bytes",
                action.name(),
                systemd_unit,
                MAXIMUM_SYSTEMCTL_STDOUT_BYTES
            ));
        }
        if stderr_output.exceeded_limit {
            return Err(format!(
                "systemctl --user {} {} stderr exceeded {} bytes",
                action.name(),
                systemd_unit,
                MAXIMUM_SYSTEMCTL_STDERR_BYTES
            ));
        }

        if !command_status.success() {
            let stderr = String::from_utf8_lossy(&stderr_output.bytes)
                .trim()
                .to_owned();
            let detail = if stderr.is_empty() {
                command_status.to_string()
            } else {
                stderr
            };
            return Err(format!(
                "systemctl --user {} {} failed: {detail}",
                action.name(),
                systemd_unit
            ));
        }

        Ok(String::from_utf8_lossy(&stdout_output.bytes).into_owned())
    }

    pub(super) async fn show(&self) -> Result<SearchUnitSnapshot, String> {
        SearchUnitSnapshot::parse(
            &self.execute(SearchUnitAction::Show).await?,
            self.runtime_identity,
        )
    }

    pub(super) async fn reload_then_execute(&self, action: SearchUnitAction) -> Result<(), String> {
        self.execute(SearchUnitAction::DaemonReload).await?;
        self.execute(action).await?;
        Ok(())
    }

    async fn validate_effective_cgroup(&self, snapshot: &SearchUnitSnapshot) -> Result<(), String> {
        let relative_control_group = snapshot
            .control_group
            .as_ref()
            .expect("ready service snapshot has a ControlGroup")
            .strip_prefix("/")
            .expect("validated ControlGroup is absolute");
        let cgroup_directory = self.cgroup_root.join(relative_control_group);

        for (file_name, required_value) in [
            ("memory.high", REQUIRED_MEMORY_HIGH),
            ("memory.max", REQUIRED_MEMORY_MAX),
        ] {
            let limit_path = cgroup_directory.join(file_name);
            let limit_text = read_effective_cgroup_setting(&limit_path, snapshot).await?;
            let effective_value = limit_text.trim().parse::<u64>().map_err(|error| {
                format!(
                    "effective cgroup limit {} is invalid: {error}; {}",
                    limit_path.display(),
                    snapshot.description()
                )
            })?;
            // Linux memcg 会按基础页向下取整；这里只接受不会放宽配置上限的小幅取整。
            let rounding_difference = required_value.saturating_sub(effective_value);
            let is_safe_kernel_rounding = effective_value <= required_value
                && rounding_difference < MAXIMUM_SUPPORTED_BASE_PAGE_BYTES;
            if !is_safe_kernel_rounding {
                return Err(format!(
                    "effective cgroup limit {}={} is not a safe page-rounded value for {}; {}",
                    limit_path.display(),
                    effective_value,
                    required_value,
                    snapshot.description()
                ));
            }
        }

        let swap_limit_path = cgroup_directory.join("memory.swap.max");
        let swap_limit_text = read_effective_cgroup_setting(&swap_limit_path, snapshot).await?;
        let effective_swap_limit = swap_limit_text.trim().parse::<u64>().map_err(|error| {
            format!(
                "effective cgroup limit {} is invalid: {error}; {}",
                swap_limit_path.display(),
                snapshot.description()
            )
        })?;
        if effective_swap_limit != REQUIRED_MEMORY_SWAP_MAX {
            return Err(format!(
                "effective cgroup limit {}={} does not equal required value {}; {}",
                swap_limit_path.display(),
                effective_swap_limit,
                REQUIRED_MEMORY_SWAP_MAX,
                snapshot.description()
            ));
        }

        validate_optional_unbounded_cpu_max(&cgroup_directory.join("cpu.max"), snapshot).await?;
        Ok(())
    }

    pub(super) async fn validated_main_pid(
        &self,
        snapshot: &SearchUnitSnapshot,
    ) -> Result<NonZeroU32, String> {
        let main_pid = snapshot.ready_main_pid()?;
        self.validate_effective_cgroup(snapshot).await?;
        Ok(main_pid)
    }
}

async fn validate_optional_unbounded_cpu_max(
    cpu_max_path: &Path,
    snapshot: &SearchUnitSnapshot,
) -> Result<(), String> {
    let cpu_max_text = match tokio::fs::read_to_string(cpu_max_path).await {
        Ok(cpu_max_text) => cpu_max_text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(format!(
                "could not read effective cgroup limit {}: {error}; {}",
                cpu_max_path.display(),
                snapshot.description()
            ));
        }
    };
    let cpu_max_fields = cpu_max_text.split_whitespace().collect::<Vec<_>>();
    let [quota_text, period_text] = cpu_max_fields.as_slice() else {
        return Err(format!(
            "effective cgroup limit {} must contain quota and period; {}",
            cpu_max_path.display(),
            snapshot.description()
        ));
    };
    let period = period_text.parse::<u64>().map_err(|error| {
        format!(
            "effective cgroup period {} is invalid: {error}; {}",
            cpu_max_path.display(),
            snapshot.description()
        )
    })?;
    if *quota_text != "max" || period == 0 {
        return Err(format!(
            "effective cgroup limit {}={} {} is not unbounded; {}",
            cpu_max_path.display(),
            quota_text,
            period_text,
            snapshot.description()
        ));
    }
    Ok(())
}

async fn read_effective_cgroup_setting(
    setting_path: &Path,
    snapshot: &SearchUnitSnapshot,
) -> Result<String, String> {
    tokio::fs::read_to_string(setting_path)
        .await
        .map_err(|error| {
            format!(
                "could not read effective cgroup limit {}: {error}; {}",
                setting_path.display(),
                snapshot.description()
            )
        })
}

fn replace_once<T>(target: &mut Option<T>, value: T, property_name: &str) -> Result<(), String> {
    if target.replace(value).is_some() {
        return Err(format!("systemctl show repeated {property_name}"));
    }
    Ok(())
}

#[path = "search_service_systemd_snapshot.rs"]
mod snapshot;

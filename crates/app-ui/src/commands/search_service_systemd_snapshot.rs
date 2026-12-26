//! systemd 说的搜索服务现在什么样，和我们装的那份对不对得上。

use std::fmt;
use std::num::NonZeroU32;
use std::path::{Component, Path, PathBuf};

use file_search::SearchRuntimeIdentity;

use super::{replace_once, REQUIRED_MEMORY_HIGH, REQUIRED_MEMORY_MAX, REQUIRED_MEMORY_SWAP_MAX};

const MAXIMUM_SYSTEMD_SOURCE_FIELD_CHARS: usize = 4096;
const MAXIMUM_SYSTEMD_EXEC_START_FIELD_CHARS: usize = 16 * 1024;

const REQUIRED_SERVICE_SLICE: &str = "background.slice";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::commands) enum UnitActiveState {
    Active,
    Activating,
    Inactive,
    Failed,
    Deactivating,
    Other(String),
}

impl UnitActiveState {
    pub(super) fn parse(value: &str) -> Result<Self, String> {
        if value.is_empty() {
            return Err("systemd reported empty ActiveState".to_owned());
        }
        Ok(match value {
            "active" => Self::Active,
            "activating" => Self::Activating,
            "inactive" => Self::Inactive,
            "failed" => Self::Failed,
            "deactivating" => Self::Deactivating,
            value => Self::Other(value.to_owned()),
        })
    }
}

impl fmt::Display for UnitActiveState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Active => formatter.write_str("active"),
            Self::Activating => formatter.write_str("activating"),
            Self::Inactive => formatter.write_str("inactive"),
            Self::Failed => formatter.write_str("failed"),
            Self::Deactivating => formatter.write_str("deactivating"),
            Self::Other(value) => formatter.write_str(value),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SearchUnitDefinitionSource {
    Expected,
    UserOverride,
    Unexpected,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::commands) struct SearchUnitSnapshot {
    pub(in crate::commands) runtime_identity: SearchRuntimeIdentity,
    pub(in crate::commands) active_state: UnitActiveState,
    pub(in crate::commands) sub_state: String,
    pub(in crate::commands) main_pid: Option<NonZeroU32>,
    pub(in crate::commands) control_group: Option<PathBuf>,
    pub(in crate::commands) memory_high: u64,
    pub(in crate::commands) memory_max: u64,
    pub(in crate::commands) memory_swap_max: u64,
    pub(in crate::commands) service_slice: String,
    pub(in crate::commands) cpu_quota_per_sec_usec: String,
    pub(in crate::commands) service_result: String,
    pub(in crate::commands) exec_main_status: u32,
    pub(in crate::commands) restart_count: u64,
    pub(in crate::commands) fragment_path: String,
    pub(in crate::commands) drop_in_paths: String,
    pub(in crate::commands) exec_start_path: String,
}

impl SearchUnitSnapshot {
    pub(in crate::commands) fn parse(
        command_stdout: &str,
        runtime_identity: SearchRuntimeIdentity,
    ) -> Result<Self, String> {
        let mut active_state = None;
        let mut sub_state = None;
        let mut main_pid = None;
        let mut main_pid_observed = false;
        let mut control_group = None;
        let mut memory_high = None;
        let mut memory_max = None;
        let mut memory_swap_max = None;
        let mut service_slice = None;
        let mut cpu_quota_per_sec_usec = None;
        let mut service_result = None;
        let mut exec_main_status = None;
        let mut restart_count = None;
        let mut fragment_path = None;
        let mut drop_in_paths = None;
        let mut exec_start_path = None;

        for property_line in command_stdout.lines() {
            let Some((property_name, property_value)) = property_line.split_once('=') else {
                return Err("systemctl show returned a malformed property line".to_owned());
            };
            let property_name = property_name.trim();
            let property_value = property_value.trim();
            let maximum_property_chars = if property_name == "ExecStart" {
                MAXIMUM_SYSTEMD_EXEC_START_FIELD_CHARS
            } else {
                MAXIMUM_SYSTEMD_SOURCE_FIELD_CHARS
            };
            validate_systemd_property_value(property_name, property_value, maximum_property_chars)?;
            match property_name {
                "ActiveState" => replace_once(
                    &mut active_state,
                    UnitActiveState::parse(property_value)?,
                    property_name,
                )?,
                "SubState" => {
                    if property_value.is_empty() {
                        return Err("systemd reported empty SubState".to_owned());
                    }
                    replace_once(&mut sub_state, property_value.to_owned(), property_name)?;
                }
                "MainPID" => {
                    let parsed_pid = property_value
                        .parse::<u32>()
                        .map_err(|error| format!("systemd reported invalid MainPID: {error}"))?;
                    if main_pid_observed {
                        return Err("systemctl show repeated MainPID".to_owned());
                    }
                    main_pid = NonZeroU32::new(parsed_pid);
                    main_pid_observed = true;
                }
                "ControlGroup" => replace_once(
                    &mut control_group,
                    Self::parse_control_group(property_value)?,
                    property_name,
                )?,
                "MemoryHigh" => replace_once(
                    &mut memory_high,
                    parse_u64_property(property_name, property_value)?,
                    property_name,
                )?,
                "MemoryMax" => replace_once(
                    &mut memory_max,
                    parse_u64_property(property_name, property_value)?,
                    property_name,
                )?,
                "MemorySwapMax" => replace_once(
                    &mut memory_swap_max,
                    parse_u64_property(property_name, property_value)?,
                    property_name,
                )?,
                "Slice" => {
                    if property_value.is_empty() {
                        return Err("systemd reported empty Slice".to_owned());
                    }
                    replace_once(&mut service_slice, property_value.to_owned(), property_name)?;
                }
                "CPUQuotaPerSecUSec" => {
                    if property_value.is_empty() {
                        return Err("systemd reported empty CPUQuotaPerSecUSec".to_owned());
                    }
                    replace_once(
                        &mut cpu_quota_per_sec_usec,
                        property_value.to_owned(),
                        property_name,
                    )?;
                }
                "Result" => {
                    if property_value.is_empty() {
                        return Err("systemd reported empty Result".to_owned());
                    }
                    replace_once(
                        &mut service_result,
                        property_value.to_owned(),
                        property_name,
                    )?;
                }
                "ExecMainStatus" => replace_once(
                    &mut exec_main_status,
                    parse_u32_property(property_name, property_value)?,
                    property_name,
                )?,
                "NRestarts" => replace_once(
                    &mut restart_count,
                    parse_u64_property(property_name, property_value)?,
                    property_name,
                )?,
                "FragmentPath" => {
                    replace_once(&mut fragment_path, property_value.to_owned(), property_name)?
                }
                "DropInPaths" => {
                    replace_once(&mut drop_in_paths, property_value.to_owned(), property_name)?
                }
                "ExecStart" => replace_once(
                    &mut exec_start_path,
                    parse_exec_start_path(property_value)?,
                    property_name,
                )?,
                _ => {}
            }
        }

        if !main_pid_observed {
            return Err("systemctl show omitted MainPID".to_owned());
        }
        Ok(Self {
            runtime_identity,
            active_state: required_property(active_state, "ActiveState")?,
            sub_state: required_property(sub_state, "SubState")?,
            main_pid,
            control_group: required_property(control_group, "ControlGroup")?,
            memory_high: required_property(memory_high, "MemoryHigh")?,
            memory_max: required_property(memory_max, "MemoryMax")?,
            memory_swap_max: required_property(memory_swap_max, "MemorySwapMax")?,
            service_slice: required_property(service_slice, "Slice")?,
            cpu_quota_per_sec_usec: required_property(
                cpu_quota_per_sec_usec,
                "CPUQuotaPerSecUSec",
            )?,
            service_result: required_property(service_result, "Result")?,
            exec_main_status: required_property(exec_main_status, "ExecMainStatus")?,
            restart_count: required_property(restart_count, "NRestarts")?,
            fragment_path: required_property(fragment_path, "FragmentPath")?,
            drop_in_paths: required_property(drop_in_paths, "DropInPaths")?,
            exec_start_path: required_property(exec_start_path, "ExecStart")?,
        })
    }

    fn parse_control_group(property_value: &str) -> Result<Option<PathBuf>, String> {
        if property_value.is_empty() {
            return Ok(None);
        }
        let control_group = PathBuf::from(property_value);
        let mut components = control_group.components();
        let has_absolute_root = components.next() == Some(Component::RootDir);
        let has_safe_first_segment = matches!(components.next(), Some(Component::Normal(_)));
        let remaining_segments_are_safe =
            components.all(|component| matches!(component, Component::Normal(_)));
        if !has_absolute_root || !has_safe_first_segment || !remaining_segments_are_safe {
            return Err(format!(
                "systemd reported unsafe ControlGroup={property_value}"
            ));
        }
        Ok(Some(control_group))
    }

    pub(in crate::commands) fn ready_main_pid(&self) -> Result<NonZeroU32, String> {
        if self.active_state != UnitActiveState::Active || self.sub_state != "running" {
            return Err(format!(
                "search service unit is not active/running: {}",
                self.description()
            ));
        }
        if self.control_group.is_none() {
            return Err(format!(
                "active/running search service unit reported an empty ControlGroup: {}",
                self.description()
            ));
        }
        if self.memory_high != REQUIRED_MEMORY_HIGH
            || self.memory_max != REQUIRED_MEMORY_MAX
            || self.memory_swap_max != REQUIRED_MEMORY_SWAP_MAX
        {
            return Err(format!(
                "search service unit effective memory properties do not match the required envelope: {}",
                self.description()
            ));
        }
        if self.service_slice != REQUIRED_SERVICE_SLICE || self.cpu_quota_per_sec_usec != "infinity"
        {
            return Err(format!(
                "search service unit does not use the required unbounded background CPU policy: {}",
                self.description()
            ));
        }
        if self.service_result != "success" || self.exec_main_status != 0 || self.restart_count != 0
        {
            return Err(format!(
                "search service unit has failed or restarted: {}",
                self.description()
            ));
        }
        self.main_pid.ok_or_else(|| {
            format!(
                "active/running search service unit reported MainPID=0: {}",
                self.description()
            )
        })
    }

    pub(in crate::commands) fn main_pid(&self) -> Option<NonZeroU32> {
        self.main_pid
    }

    pub(in crate::commands) fn may_have_processes(&self) -> bool {
        self.main_pid.is_some()
            || !matches!(
                &self.active_state,
                UnitActiveState::Inactive | UnitActiveState::Failed
            )
    }

    pub(in crate::commands) fn description(&self) -> String {
        let control_group = display_optional_path(self.control_group.as_deref());
        let fragment_path = display_optional_text(&self.fragment_path);
        let drop_in_paths = display_optional_text(&self.drop_in_paths);
        let exec_start_path = display_optional_text(&self.exec_start_path);
        let facts = format!(
            "Unit={}, ActiveState={}, SubState={}, MainPID={}, ControlGroup={}, MemoryHigh={}, MemoryMax={}, MemorySwapMax={}, Slice={}, CPUQuotaPerSecUSec={}, Result={}, ExecMainStatus={}, NRestarts={}, FragmentPath={}, DropInPaths={}, ExecStartPath={}",
            self.runtime_identity.systemd_unit(),
            self.active_state,
            self.sub_state,
            self.main_pid.map_or(0, NonZeroU32::get),
            control_group,
            self.memory_high,
            self.memory_max,
            self.memory_swap_max,
            self.service_slice,
            self.cpu_quota_per_sec_usec,
            self.service_result,
            self.exec_main_status,
            self.restart_count,
            fragment_path,
            drop_in_paths,
            exec_start_path,
        );
        match self.definition_source() {
            SearchUnitDefinitionSource::Expected => facts,
            SearchUnitDefinitionSource::UserOverride => format!(
                "{facts}; unit source guidance: a user unit definition or drop-in overrides the expected service; remove or migrate the FragmentPath/DropInPaths shown above, run systemctl --user daemon-reload, then retry"
            ),
            SearchUnitDefinitionSource::Unexpected => format!(
                "{facts}; unit source guidance: FragmentPath/ExecStartPath do not match the current bundle; {}",
                unexpected_definition_action(self.runtime_identity)
            ),
        }
    }

    fn definition_source(&self) -> SearchUnitDefinitionSource {
        if !self.drop_in_paths.is_empty() {
            return SearchUnitDefinitionSource::UserOverride;
        }
        if self.runtime_identity == SearchRuntimeIdentity::Release
            && expected_user_fragment(SearchRuntimeIdentity::Release)
                == Path::new(&self.fragment_path)
        {
            return SearchUnitDefinitionSource::UserOverride;
        }
        if self.matches_expected_definition() {
            SearchUnitDefinitionSource::Expected
        } else {
            SearchUnitDefinitionSource::Unexpected
        }
    }

    fn matches_expected_definition(&self) -> bool {
        let runs_installed_daemon =
            installed_search_daemon().is_some_and(|path| path == Path::new(&self.exec_start_path));
        match self.runtime_identity {
            // 正式版的 unit 文件在哪由安装方式定（发行版的包在 /usr/lib/systemd/user，NixOS 在
            // /etc/systemd/user），只认它起的是不是和本程序装在一起的那份搜索服务。
            SearchRuntimeIdentity::Release => runs_installed_daemon,
            SearchRuntimeIdentity::Development => {
                runs_installed_daemon
                    && expected_user_fragment(SearchRuntimeIdentity::Development)
                        == Path::new(&self.fragment_path)
            }
        }
    }
}

fn validate_systemd_property_value(
    property_name: &str,
    property_value: &str,
    maximum_chars: usize,
) -> Result<(), String> {
    if property_value.chars().count() > maximum_chars {
        return Err(format!(
            "systemd reported {property_name} longer than {maximum_chars} characters"
        ));
    }
    if property_value.chars().any(char::is_control) {
        return Err(format!(
            "systemd reported {property_name} containing control characters"
        ));
    }
    Ok(())
}

fn parse_exec_start_path(property_value: &str) -> Result<String, String> {
    if property_value.is_empty() {
        return Ok(String::new());
    }
    let Some(path_start) = property_value.find("path=") else {
        return Ok("<unrecognized>".to_owned());
    };
    let path_value = &property_value[path_start + "path=".len()..];
    let path_end = path_value
        .find(';')
        .or_else(|| path_value.find('}'))
        .unwrap_or(path_value.len());
    let executable_path = path_value[..path_end].trim();
    if executable_path.is_empty() {
        return Err("systemd reported ExecStart with an empty executable path".to_owned());
    }
    validate_systemd_property_value(
        "ExecStart executable path",
        executable_path,
        MAXIMUM_SYSTEMD_SOURCE_FIELD_CHARS,
    )?;
    Ok(executable_path.to_owned())
}

fn required_property<T>(property: Option<T>, property_name: &str) -> Result<T, String> {
    property.ok_or_else(|| format!("systemctl show omitted {property_name}"))
}

fn parse_u64_property(property_name: &str, property_value: &str) -> Result<u64, String> {
    property_value
        .parse::<u64>()
        .map_err(|error| format!("systemd reported invalid {property_name}: {error}"))
}

fn parse_u32_property(property_name: &str, property_value: &str) -> Result<u32, String> {
    property_value
        .parse::<u32>()
        .map_err(|error| format!("systemd reported invalid {property_name}: {error}"))
}

fn display_optional_path(path: Option<&Path>) -> String {
    path.map(|path| path.display().to_string())
        .unwrap_or_else(|| "<none>".to_owned())
}

fn display_optional_text(value: &str) -> &str {
    if value.is_empty() {
        "<none>"
    } else {
        value
    }
}

pub(super) fn expected_user_fragment(runtime_identity: SearchRuntimeIdentity) -> PathBuf {
    file_core::app_dirs::user_config_dir()
        .join("systemd/user")
        .join(runtime_identity.systemd_unit())
}

/// 和本程序装在一起的搜索服务：`<前缀>/bin/bennu` 对应 `<前缀>/lib/bennu/bennu-searchd`，前缀是
/// /usr、/nix/store/… 还是开发安装都一样。
pub(super) fn installed_search_daemon() -> Option<PathBuf> {
    let application_path = std::env::current_exe().ok()?;
    let install_prefix = application_path.parent()?.parent()?;
    Some(install_prefix.join("lib/bennu/bennu-searchd"))
}

fn unexpected_definition_action(runtime_identity: SearchRuntimeIdentity) -> &'static str {
    match runtime_identity {
        SearchRuntimeIdentity::Release => {
            "reinstall the current Bennu package, run systemctl --user daemon-reload, then retry"
        }
        SearchRuntimeIdentity::Development => {
            "run scripts/install-bennu-dev.sh install --yes to restore the managed development unit, then retry"
        }
    }
}

#[cfg(test)]
#[path = "search_service_systemd_snapshot_tests.rs"]
mod tests;

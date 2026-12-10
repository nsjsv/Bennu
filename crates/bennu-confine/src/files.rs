//! landlock：只读得到系统目录、字体和给它的文件，只写得了给它的目录；TCP 连不出去；连不上域外的抽象
//! unix socket、发不了信号给域外进程。内核支持多少用多少（不支持的权限照常放行，主程序已记日志）。

use std::path::PathBuf;

use landlock::{
    path_beneath_rules, Access, AccessFs, AccessNet, BitFlags, Ruleset, RulesetAttr,
    RulesetCreatedAttr, RulesetError, Scope, ABI,
};

use crate::Invocation;

/// 这个 crate 认得的最新 ABI；老内核上 landlock 自动降级。
const ABI: ABI = ABI::V10;

/// 程序、库、配置：读、执行。NixOS 的程序、库都在 /nix/store（`/run/current-system/sw`、显卡驱动的
/// `/run/opengl-driver` 都是指过去的链接，按链接指到的文件判断）；没有的目录 landlock 跳过。
const SYSTEM: [&str; 8] = [
    "/usr",
    "/etc",
    "/opt",
    "/bin",
    "/sbin",
    "/lib",
    "/lib64",
    "/nix/store",
];
/// 只读的零碎：`/proc/self` 打开时就解析成本进程自己的目录（exec 后 pid 不变），别的进程的 `environ`、
/// `cmdline` 读不到；`/sys` 给 CPU 拓扑、显卡驱动。
const READ_ONLY: [&str; 7] = [
    "/proc/self",
    "/proc/cpuinfo",
    "/proc/meminfo",
    "/sys",
    "/dev/zero",
    "/dev/urandom",
    "/dev/random",
];
/// 用户的字体和 fontconfig：poppler、LibreOffice 替换没嵌进文档的字体要用。
const FONTS: [&str; 4] = [
    ".local/share/fonts",
    ".fonts",
    ".config/fontconfig",
    ".cache/fontconfig",
];
/// 视频硬解要的设备节点（render 节点、NVIDIA 的控制设备）。
const GPU_DIRECTORY: &str = "/dev/dri";

/// 工具能在 /tmp 里做什么。
pub(crate) enum TmpAccess {
    /// 和别的系统目录一样，碰不到。
    None,
    /// /tmp、运行目录换成了它自己的空内存盘（`private_dirs`，这里是换掉的目录）：读写都行。
    Private(Vec<PathBuf>),
    /// 进不了私有 /tmp 时退一步：真正的 /tmp 里只许建 socket、删东西（LibreOffice 退出时删自己的单实例管道，删不掉
    /// 就当转换失败；landlock 的删除权不分文件类型，粘滞位挡住别人的文件）。读、建普通文件和目录照样不行。
    SocketsInRealTmp,
}

pub(crate) fn restrict(invocation: &Invocation, tmp: TmpAccess) -> Result<(), RulesetError> {
    let read = AccessFs::from_read(ABI);
    let read_write = AccessFs::from_all(ABI);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let fonts = home
        .iter()
        .flat_map(|home| FONTS.iter().map(move |font| home.join(font)));
    let mut ruleset = Ruleset::default()
        .handle_access(AccessFs::from_all(ABI))?
        .handle_access(AccessNet::from_all(ABI))?
        .scope(Scope::from_all(ABI))?
        .create()?
        .add_rules(path_beneath_rules(SYSTEM, read))?
        .add_rules(path_beneath_rules(READ_ONLY, read_without_execute()))?
        .add_rules(path_beneath_rules(fonts, read_without_execute()))?
        .add_rules(path_beneath_rules(["/dev/null"], read_write))?
        // 工具本身可能不在系统目录里（`~/.local/bin`、测试用的替身）。
        .add_rules(path_beneath_rules([&invocation.tool], read))?
        .add_rules(path_beneath_rules(
            &invocation.reads,
            read_without_execute(),
        ))?
        .add_rules(path_beneath_rules(&invocation.writes, read_write))?;
    ruleset = match tmp {
        TmpAccess::None => ruleset,
        TmpAccess::Private(hidden) => {
            ruleset.add_rules(path_beneath_rules(hidden, read_write & !AccessFs::Execute))?
        }
        TmpAccess::SocketsInRealTmp => ruleset.add_rules(path_beneath_rules(
            ["/tmp"],
            AccessFs::MakeSock | AccessFs::RemoveFile,
        ))?,
    };
    if invocation.gpu {
        ruleset = ruleset
            .add_rules(path_beneath_rules([GPU_DIRECTORY], read_write))?
            .add_rules(path_beneath_rules(nvidia_devices(), read_write))?;
    }
    ruleset.restrict_self()?;
    Ok(())
}

fn read_without_execute() -> BitFlags<AccessFs> {
    AccessFs::from_read(ABI) & !AccessFs::Execute
}

/// `/dev/nvidia0`、`/dev/nvidiactl`、`/dev/nvidia-uvm`……（没有就是空的）。
fn nvidia_devices() -> Vec<PathBuf> {
    std::fs::read_dir("/dev")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_name().as_encoded_bytes().starts_with(b"nvidia"))
        .map(|entry| entry.path())
        .collect()
}

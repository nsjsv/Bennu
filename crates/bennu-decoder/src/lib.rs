//! 受限解码进程的实现。只给 `bennu-decoder` 二进制、它自己的测试和红队载荷用；别的 crate 依赖它就等于
//! 把解码器搬回了主程序。
// 不可信内容就是在这里解的：主程序那边禁用的解码入口（见 clippy.toml）在这里正是要用的。
#![allow(clippy::disallowed_methods)]

pub mod animation;
mod conversion;
mod font_broker;
mod font_specimen;
pub mod image_decode;
pub mod lockdown;
#[cfg(feature = "red-team")]
pub mod red_team;
mod memory_grant;
mod parent;
pub mod self_test;
pub mod serve;
pub mod source;
mod sqlite;
pub mod svg;

/// 主程序把 socket 当 stdin 交过来（这样它能用 posix_spawn 起进程）。
pub const SOCKET_FD: i32 = 0;
/// stdin（socket）、stdout（/dev/null）、stderr（日志管道）留着，其余锁死时关掉。
pub const LAST_KEPT_FD: u32 = 2;

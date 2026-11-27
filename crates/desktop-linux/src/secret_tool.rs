//! 系统钥匙串的命令行入口 `secret-tool`（libsecret）的共用部分：网络连接密码和加密分区密码都走它。

use std::process::Output;

pub(crate) const SECRET_TOOL: &str = "secret-tool";

pub(crate) fn stderr_text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).trim().to_owned()
}

/// `secret-tool lookup` 的输出：只去掉结尾的换行，密码本身的空格原样保留；空的算没存。
pub(crate) fn password_from_lookup_stdout(stdout: &[u8]) -> Option<String> {
    let mut bytes = stdout;
    if let Some(stripped) = bytes.strip_suffix(b"\n") {
        bytes = stripped;
    }
    if let Some(stripped) = bytes.strip_suffix(b"\r") {
        bytes = stripped;
    }
    (!bytes.is_empty()).then(|| String::from_utf8_lossy(bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_stdout_strips_line_ending_without_trimming_spaces() {
        assert_eq!(
            password_from_lookup_stdout(b" secret-password \n").as_deref(),
            Some(" secret-password ")
        );
        assert_eq!(
            password_from_lookup_stdout(b"secret-password\r\n").as_deref(),
            Some("secret-password")
        );
    }

    #[test]
    fn empty_lookup_stdout_is_missing_secret() {
        assert!(password_from_lookup_stdout(b"").is_none());
        assert!(password_from_lookup_stdout(b"\n").is_none());
    }
}

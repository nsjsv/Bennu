//! 附加 ffmpeg 参数：用户手打的一串，按 shell 词法切成参数数组，直接交给进程，不经 shell。
//!
//! 它排在输出路径前面，所以要照 ffmpeg 的读法认清每个词是参数名还是它的值：多出来的一个词会被当成
//! 第二个输出文件，缺值的参数会把输出路径吞掉。

/// 不带值的参数（ffmpeg 的布尔开关，都能加 `no` 前缀）。其余参数一律带一个值。
const SWITCHES: &[&str] = &[
    "accurate_seek",
    "an",
    "auto_conversion_filters",
    "autorotate",
    "autoscale",
    "benchmark",
    "benchmark_all",
    "bitexact",
    "copy_unknown",
    "copyinkf",
    "copypriorss",
    "copyts",
    "debug_ts",
    "display_hflip",
    "display_vflip",
    "dn",
    "dump",
    "find_stream_info",
    "fix_sub_duration",
    "fix_sub_duration_heartbeat",
    "force_fps",
    "hex",
    "hide_banner",
    "ignore_unknown",
    "recast_media",
    "seek_timestamp",
    "shortest",
    "sn",
    "start_at_zero",
    "stats",
    "vn",
];

/// 加输入输出、另写文件、从文件里读参数值、只打印信息就退出的参数。
const FORBIDDEN: &[&str] = &[
    "?",
    "L",
    "attach",
    "bsfs",
    "buildconf",
    "codecs",
    "colors",
    "decoders",
    "demuxers",
    "devices",
    "dispositions",
    "dump_attachment",
    "encoders",
    "f",
    "filter_complex_script",
    "filter_script",
    "filters",
    "formats",
    "h",
    "help",
    "-help",
    "hwaccels",
    "i",
    "layouts",
    "license",
    "muxers",
    "n",
    "pass",
    "passlogfile",
    "pix_fmts",
    "print_graphs",
    "print_graphs_file",
    "progress",
    "protocols",
    "report",
    "sample_fmts",
    "sdp_file",
    "sinks",
    "sources",
    "stats_enc_post",
    "stats_enc_pre",
    "stats_mux_pre",
    "stdin",
    "version",
    "vstats",
    "vstats_file",
    "y",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtraArgsError {
    /// 引号或转义没收尾。
    Unterminated,
    /// 不跟在任何参数名后面的词：ffmpeg 会把它当成输出文件。
    StrayWord(String),
    Forbidden(String),
    MissingValue(String),
}

/// 查过的附加参数；只能由 [`ExtraArgs::parse`] 做出来。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtraArgs(Vec<String>);

impl ExtraArgs {
    pub fn parse(text: &str) -> Result<Self, ExtraArgsError> {
        let words = shlex::split(text).ok_or(ExtraArgsError::Unterminated)?;
        let mut remaining = words.iter();
        while let Some(word) = remaining.next() {
            let Some(option) = word.strip_prefix('-').filter(|option| !option.is_empty()) else {
                return Err(ExtraArgsError::StrayWord(word.clone()));
            };
            // `-c:v` 里冒号后面是给哪条流的。
            let name = option.split(':').next().unwrap_or(option);
            let negated = name.strip_prefix("no");
            let is_switch =
                SWITCHES.contains(&name) || negated.is_some_and(|name| SWITCHES.contains(&name));
            if FORBIDDEN.contains(&name)
                || negated.is_some_and(|name| FORBIDDEN.contains(&name))
                || name.starts_with('/')
            {
                return Err(ExtraArgsError::Forbidden(word.clone()));
            }
            if !is_switch && remaining.next().is_none() {
                return Err(ExtraArgsError::MissingValue(word.clone()));
            }
        }
        Ok(Self(words))
    }

    pub fn as_slice(&self) -> &[String] {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(text: &str) -> Vec<String> {
        ExtraArgs::parse(text).expect("accepted").0
    }

    #[test]
    fn extra_arguments_split_like_shell_words_without_running_a_shell() {
        assert_eq!(
            parsed(r#"-metadata title="a b; rm -rf /" -an -itsoffset -2"#),
            [
                "-metadata",
                "title=a b; rm -rf /",
                "-an",
                "-itsoffset",
                "-2"
            ]
        );
        assert_eq!(
            parsed("-x264-params 'ref=4:bframes=$(id)'")[1],
            "ref=4:bframes=$(id)"
        );
        assert!(parsed("   ").is_empty());
        assert_eq!(
            ExtraArgs::parse("-metadata 'oops"),
            Err(ExtraArgsError::Unterminated)
        );
    }

    #[test]
    fn extra_arguments_cannot_add_inputs_or_outputs() {
        let stray = |word: &str| Err(ExtraArgsError::StrayWord(word.to_owned()));
        assert_eq!(ExtraArgs::parse("other.mp4"), stray("other.mp4"));
        assert_eq!(ExtraArgs::parse("-an other.mp4"), stray("other.mp4"));
        assert_eq!(
            ExtraArgs::parse("-noautorotate other.mp4"),
            stray("other.mp4")
        );
        assert_eq!(ExtraArgs::parse("-crf 20 -"), stray("-"));
        for forbidden in [
            "-i /etc/passwd",
            "-y",
            "-f tee",
            "-report",
            "-progress /tmp/x",
            "-/filter_complex /tmp/x",
            "-dump_attachment:t x",
            "-version",
        ] {
            assert!(
                matches!(
                    ExtraArgs::parse(forbidden),
                    Err(ExtraArgsError::Forbidden(_))
                ),
                "{forbidden}"
            );
        }
        assert_eq!(
            ExtraArgs::parse("-crf"),
            Err(ExtraArgsError::MissingValue("-crf".to_owned()))
        );
    }
}

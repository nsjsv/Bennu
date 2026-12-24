//! 画面：编码器参数和滤镜链。

use std::path::Path;

use super::super::card::{CardEncoder, EncodingUnit, PROBE_SIZE};
use super::super::media_facts::PictureFacts;
use super::super::tuning::{
    ColorRange, ColorSpace, Deinterlace, Dimensions, EncodeTuning, FilterStrength, Flip,
    FrameHandling, RateControl, Scaler, ToneMap, TwoPassSyntax, VideoEncoder,
};
use super::super::{
    ConversionQualityPreset, ConversionRequest, QualitySpec, ResizeSpec, VideoRotation,
    VideoTargetFormat,
};
use super::ResolvedRate;
use crate::FileError;

/// 画面从解码到编码走哪条路。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum PictureRoute<'a> {
    /// 解出来的帧一直留在显卡上，直接编。
    WithinCard(CardEncoder<'a>),
    /// 在显卡上解，搬回内存过滤镜，再传上去编。
    ThroughMemory(CardEncoder<'a>),
    Cpu(VideoEncoder),
}

impl<'a> PictureRoute<'a> {
    fn encoder(self) -> VideoEncoder {
        match self {
            Self::WithinCard(on_card) | Self::ThroughMemory(on_card) => on_card.encoder,
            Self::Cpu(encoder) => encoder,
        }
    }

    fn on_card(self) -> Option<CardEncoder<'a>> {
        match self {
            Self::WithinCard(on_card) | Self::ThroughMemory(on_card) => Some(on_card),
            Self::Cpu(_) => None,
        }
    }

    /// 写在 `-i` 前面、说在哪解的参数。
    pub(super) fn decoding_args(self) -> Vec<String> {
        let Some(on_card) = self.on_card() else {
            return Vec::new();
        };
        let mut args = on_card.card.decoding_arguments();
        args.extend(pair("-filter_hw_device", "hw"));
        if matches!(self, Self::WithinCard(_)) {
            args.extend(pair("-hwaccel_output_format", on_card.card.api()));
        }
        args
    }
}

/// 依次试的几条路，前一条不成就换下一条：显卡的在前，最后才用 CPU。留在卡上的帧转不了向，有的 ffmpeg 会连旋转标记也
/// 丢掉：源带着标记、或者没读出带没带时不走那条。
///
/// 选了显卡的编码器、或者设了只对它有意义的项时没有 CPU 那条：换个编码器这些值就不算数了，编不了应该报出来。
pub(in super::super) fn picture_routes<'a>(
    request: &'a ConversionRequest,
    format: VideoTargetFormat,
    picture: Option<&PictureFacts>,
) -> Result<Vec<PictureRoute<'a>>, FileError> {
    let usable = request.encoders.video_encoders(format);
    let chosen = match request.tuning.video_encoder {
        Some(encoder) => usable.contains(&encoder).then_some(encoder),
        None => usable.first().copied(),
    };
    let chosen = chosen.ok_or_else(|| FileError::Convert {
        path: request.source.clone(),
        message: format!("ffmpeg lacks the encoder required for {format:?} output"),
    })?;
    let Some(on_card) = request.encoders.card_encoder(chosen) else {
        return Ok(vec![PictureRoute::Cpu(chosen)]);
    };
    let mut routes = Vec::new();
    let stands_upright = picture.is_some_and(|picture| !picture.is_marked_rotated);
    if stands_upright && filter_chain(request, picture, None).is_empty() {
        routes.push(PictureRoute::WithinCard(on_card));
    }
    routes.push(PictureRoute::ThroughMemory(on_card));
    if !request.tuning.is_tied_to_its_encoder() {
        let on_cpu = usable.into_iter().find(|encoder| !encoder.needs_a_card());
        routes.extend(on_cpu.map(PictureRoute::Cpu));
    }
    Ok(routes)
}

/// 两遍编码里的一遍；`log` 是两遍之间传统计数据的文件名前缀。
#[derive(Clone, Copy)]
pub(super) struct EncodingPass<'a> {
    pub number: u8,
    pub log: &'a Path,
}

/// 视频编码参数。指定了码率控制就照它写；没指定时，体积模式用估算码率加上限封顶，
/// 否则用编码器的档位值。
pub(super) fn video_codec_args(
    route: PictureRoute<'_>,
    tuning: &EncodeTuning,
    quality: &QualitySpec,
    rate: Option<ResolvedRate>,
    pass: Option<EncodingPass<'_>>,
) -> Vec<String> {
    let encoder = route.encoder();
    let traits = encoder.traits();
    let mut args = pair("-c:v", traits.name);
    if route
        .on_card()
        .is_some_and(|on_card| on_card.unit == EncodingUnit::LowPower)
    {
        args.extend(pair("-low_power", "1"));
    }
    if let Some(speed) = tuning.speed.or(traits.default_speed) {
        args.extend(pair(traits.speed_flag, speed));
    }

    let words = |words: &[&str]| {
        words
            .iter()
            .map(|&word| word.to_owned())
            .collect::<Vec<_>>()
    };
    let constant = |args: &mut Vec<String>, value: u32| {
        args.extend(words(traits.constant_quality_extra));
        args.extend(pair(traits.preset_flag, value.to_string()));
    };
    let bitrate = |args: &mut Vec<String>, kbps: u64| {
        args.extend(words(traits.bitrate_extra));
        args.extend(pair("-b:v", format!("{kbps}k")));
    };
    let mut max_kbps = tuning.max_rate_kbps.map(|kbps| u64::from(kbps.get()));
    let mut buffer_kbps = tuning.buffer_kbps.map(|kbps| u64::from(kbps.get()));
    match (tuning.rate, rate) {
        (Some(RateControl::ConstantQuality(value)), _) => constant(&mut args, value),
        (Some(RateControl::ConstantQuantizer(value)), _) if traits.constant_quality.is_none() => {
            constant(&mut args, value);
        }
        (Some(RateControl::ConstantQuantizer(value)), _) => {
            args.extend(pair("-qp", value.to_string()));
        }
        (Some(RateControl::AverageKbps(kbps)), _) => bitrate(&mut args, u64::from(kbps.get())),
        (None, Some(ResolvedRate::Video { video_bps, .. })) => {
            let kbps = (video_bps / 1000).max(1);
            bitrate(&mut args, kbps);
            max_kbps = max_kbps.or(Some(kbps * 3 / 2));
            buffer_kbps = buffer_kbps.or(Some(kbps * 2));
        }
        (None, _) => constant(&mut args, preset_value(quality, traits.preset_values)),
    }
    if let Some(kbps) = max_kbps {
        args.extend(pair("-maxrate", format!("{kbps}k")));
    }
    if let Some(kbps) = buffer_kbps {
        args.extend(pair("-bufsize", format!("{kbps}k")));
    }

    if let Some(profile) = tuning.profile {
        args.extend(pair("-profile:v", profile));
    }
    // `-x265-params` 写两次只算后一次，要给它的几项攒在一起写。
    let mut x265_params = Vec::new();
    if let Some(level) = tuning.level {
        if encoder == VideoEncoder::X265 {
            // libx265 不看通用的 -level。
            x265_params.push(format!("level-idc={level}"));
        } else {
            args.extend(pair("-level", level));
        }
    }
    if let Some(EncodingPass { number, log }) = pass {
        let log = log.to_string_lossy();
        match traits.two_pass {
            TwoPassSyntax::PassFlags => {
                args.extend(pair("-pass", number.to_string()));
                args.extend(pair("-passlogfile", log));
            }
            TwoPassSyntax::X265Params => {
                x265_params.push(format!("pass={number}:stats={}", params_value(&log)));
            }
            TwoPassSyntax::Unsupported => unreachable!("界面不给没有两遍的编码器这一项"),
        }
    }
    if !x265_params.is_empty() {
        args.extend(pair("-x265-params", x265_params.join(":")));
    }
    if let Some(tune) = tuning.tune {
        args.extend(pair(traits.tune_flag, tune));
    }
    // 显卡的帧是什么格式，传上去之前就定了（见 `card_upload_filters`）。
    if let (Some(pixel_format), PictureRoute::Cpu(_)) = (tuning.pixel_format, route) {
        args.extend(pair("-pix_fmt", pixel_format));
    }
    for (flag, value) in [
        ("-g", tuning.keyframe_interval),
        ("-bf", tuning.b_frames),
        ("-refs", tuning.reference_frames),
    ] {
        if let Some(value) = value {
            args.extend(pair(flag, value.to_string()));
        }
    }
    args
}

/// 冒号隔开的参数串里的一个值：路径里可能有冒号、引号、反斜杠。
fn params_value(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        if matches!(character, ':' | '\'' | '\\') {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

/// 换算颜色，画面上的标记也跟着改。
fn color_conversion(space: ColorSpace) -> &'static str {
    match space {
        ColorSpace::Bt601 => "zscale=m=smpte170m:p=smpte170m:t=smpte170m",
        ColorSpace::Bt709 => "zscale=m=bt709:p=bt709:t=bt709",
        ColorSpace::Bt2020 => "zscale=m=bt2020nc:p=bt2020:t=bt2020-10",
    }
}

/// crf/q 值越小画质越高,档位顺序 (低, 中, 高) 与取值单调对应。
fn preset_value(quality: &QualitySpec, preset_values: (u32, u32, u32)) -> u32 {
    match quality {
        QualitySpec::Preset(ConversionQualityPreset::Low) => preset_values.0,
        QualitySpec::Preset(ConversionQualityPreset::High) => preset_values.2,
        _ => preset_values.1,
    }
}

/// 输出帧率：高级里手填的优先。
fn frame_rate(request: &ConversionRequest) -> Option<String> {
    request
        .tuning
        .frame_rate
        .clone()
        .or_else(|| request.fps_override.map(|fps| fps.to_string()))
}

/// 帧率和补帧方式里走输出参数的那部分；混合、插帧在滤镜里做。
pub(super) fn frame_rate_args(request: &ConversionRequest) -> Vec<String> {
    let mut args = match request.tuning.frame_handling {
        // 可变帧率、原样时间戳和指定帧率互斥，ffmpeg 会直接拒绝。
        Some(FrameHandling::Variable) => return pair("-fps_mode", "vfr"),
        Some(FrameHandling::Passthrough) => return pair("-fps_mode", "passthrough"),
        Some(FrameHandling::Blend | FrameHandling::Interpolate) => return Vec::new(),
        Some(FrameHandling::Constant) => pair("-fps_mode", "cfr"),
        None => Vec::new(),
    };
    if let Some(rate) = frame_rate(request) {
        args.extend(pair("-r", rate));
    }
    args
}

/// 缩放表达式;宽高取偶数以满足 H.264/VP9 等编码器的偶数尺寸要求。指定宽高时盖过缩放档。
fn scale_expression(request: &ConversionRequest) -> Option<String> {
    if let Some(dimensions) = request.tuning.dimensions {
        return Some(match dimensions {
            Dimensions::Width(width) => format!("scale={width}:-2"),
            Dimensions::Height(height) => format!("scale=-2:{height}"),
            Dimensions::Exact(width, height) => format!("scale={width}:{height}"),
        });
    }
    match request.resize {
        ResizeSpec::Keep => None,
        ResizeSpec::Percent(percent) => Some(format!("scale=trunc(iw*{percent}/100/2)*2:-2")),
        // 框先按原尺寸收小(min),decrease 才不会把小片放大到 N。
        ResizeSpec::LongEdge(long_edge) => Some(format!(
            "scale='min({long_edge},iw)':'min({long_edge},ih)'\
             :force_original_aspect_ratio=decrease:force_divisible_by=2"
        )),
    }
}

fn scaler_name(scaler: Scaler) -> &'static str {
    match scaler {
        Scaler::Neighbor => "neighbor",
        Scaler::Bilinear => "bilinear",
        Scaler::Bicubic => "bicubic",
        Scaler::Area => "area",
        Scaler::Lanczos => "lanczos",
        Scaler::Spline => "spline",
    }
}

/// 画面滤镜链。顺序：先去隔行（要原始的场），裁剪、旋转、翻转在缩放前（长边按转过的画面算），
/// 降噪在缩放前、锐化在缩放后，色调映射和换颜色最后（少算像素）。
fn filter_chain(
    request: &ConversionRequest,
    picture: Option<&PictureFacts>,
    default_scaler: Option<Scaler>,
) -> Vec<String> {
    let tuning = &request.tuning;
    let mut filters = Vec::new();
    // 不知道源是什么颜色就没法换算。
    if tuning.color_space.is_some() || tuning.tone_map.is_some() {
        filters.extend(picture.and_then(|picture| picture.missing_color_tags.clone()));
    }
    if let Some(deinterlace) = tuning.deinterlace {
        filters.push(
            match deinterlace {
                Deinterlace::Yadif => "yadif",
                Deinterlace::Bwdif => "bwdif",
            }
            .to_owned(),
        );
    }
    if let Some(crop) = tuning.crop {
        let mut filter = format!("crop={}:{}", crop.width, crop.height);
        if let Some((x, y)) = crop.offset {
            filter.push_str(&format!(":{x}:{y}"));
        }
        filters.push(filter);
    }
    let rotation = match request.edits.rotation {
        VideoRotation::None => None,
        VideoRotation::Clockwise => Some("transpose=1"),
        VideoRotation::HalfTurn => Some("hflip,vflip"),
        VideoRotation::CounterClockwise => Some("transpose=2"),
    };
    filters.extend(rotation.map(str::to_owned));
    if let Some(flip) = tuning.flip {
        filters.push(
            match flip {
                Flip::Horizontal => "hflip",
                Flip::Vertical => "vflip",
            }
            .to_owned(),
        );
    }
    if let Some(strength) = tuning.denoise {
        filters.push(
            match strength {
                FilterStrength::Light => "hqdn3d=1.5:1.5:6:6",
                FilterStrength::Medium => "hqdn3d=4:3:6:4.5",
                FilterStrength::Strong => "hqdn3d=8:6:12:9",
            }
            .to_owned(),
        );
    }
    if let Some(rate) = frame_rate(request) {
        match tuning.frame_handling {
            Some(FrameHandling::Blend) => filters.push(format!("framerate=fps={rate}")),
            Some(FrameHandling::Interpolate) => {
                filters.push(format!("minterpolate=fps={rate}:mi_mode=mci"));
            }
            Some(
                FrameHandling::Constant | FrameHandling::Variable | FrameHandling::Passthrough,
            )
            | None => {}
        }
    }
    if let Some(mut scale) = scale_expression(request) {
        if let Some(scaler) = tuning.scaler.or(default_scaler) {
            scale.push_str(&format!(":flags={}", scaler_name(scaler)));
        }
        filters.push(scale);
    }
    if let Some(strength) = tuning.sharpen {
        filters.push(
            match strength {
                FilterStrength::Light => "unsharp=5:5:0.5",
                FilterStrength::Medium => "unsharp=5:5:1.0",
                FilterStrength::Strong => "unsharp=5:5:1.5",
            }
            .to_owned(),
        );
    }
    // 能选的几种都是 SDR：HDR 的源不先压一遍，亮的地方全成一片白。
    let is_hdr = picture.is_some_and(|picture| picture.is_hdr);
    let flattens = tuning.color_space.is_some() && is_hdr;
    if let Some(curve) = tuning.tone_map.or(flattens.then_some(ToneMap::Hable)) {
        let curve = match curve {
            ToneMap::Hable => "hable",
            ToneMap::Mobius => "mobius",
            ToneMap::Reinhard => "reinhard",
        };
        let pixel_format = tuning.pixel_format.unwrap_or("yuv420p");
        filters.push(format!(
            "zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,\
             tonemap=tonemap={curve}:desat=0,zscale=t=bt709:m=bt709:r=tv,format={pixel_format}"
        ));
    }
    filters.extend(tuning.color_space.map(color_conversion).map(str::to_owned));
    // 写成输出参数 `-color_range` 的话，ffmpeg 会把换算排在传上显卡之后，显卡的编码器就用不了。
    if let Some(range) = tuning.color_range {
        filters.push(
            match range {
                ColorRange::Limited => "scale=out_range=tv",
                ColorRange::Full => "scale=out_range=pc",
            }
            .to_owned(),
        );
    }
    filters
}

pub(super) fn picture_filter_args(
    request: &ConversionRequest,
    picture: Option<&PictureFacts>,
    route: PictureRoute<'_>,
) -> Vec<String> {
    let mut filters = match route {
        PictureRoute::WithinCard(_) => Vec::new(),
        PictureRoute::ThroughMemory(_) | PictureRoute::Cpu(_) => {
            filter_chain(request, picture, None)
        }
    };
    filters.extend(card_upload_filters(route, &request.tuning));
    filter_args(filters)
}

pub(super) fn image_filter_args(request: &ConversionRequest) -> Vec<String> {
    filter_args(filter_chain(request, None, None))
}

fn filter_args(filters: Vec<String>) -> Vec<String> {
    if filters.is_empty() {
        return Vec::new();
    }
    pair("-vf", filters.join(","))
}

/// 把帧交给显卡的编码器：先换成它收的格式再传上去，已经在卡上的原样放过（卡解不了这种源时 ffmpeg 自己退回
/// CPU 解，来的就是内存里的帧）。
fn card_upload_filters(route: PictureRoute<'_>, tuning: &EncodeTuning) -> Vec<String> {
    let Some(on_card) = route.on_card() else {
        return Vec::new();
    };
    let mut formats = match tuning.pixel_format {
        Some(pixel_format) => vec![pixel_format],
        None => on_card.encoder.traits().pixel_formats.to_vec(),
    };
    if matches!(route, PictureRoute::WithinCard(_)) {
        formats.push(on_card.card.api());
    }
    vec![
        format!("format={}", formats.join("|")),
        "hwupload".to_owned(),
    ]
}

/// 试一种显卡编码器的命令：参数和真转换时出自同一处，编几帧写到标准输出。
pub(in super::super) fn card_probe_args(trial: CardEncoder<'_>) -> Vec<String> {
    let route = PictureRoute::ThroughMemory(trial);
    let tuning = EncodeTuning::default();
    let (width, height) = PROBE_SIZE;
    let mut args = pair("-v", "quiet");
    args.extend(route.decoding_args());
    args.extend(pair("-f", "lavfi"));
    args.extend(pair("-i", format!("testsrc2=s={width}x{height}:d=0.2")));
    args.extend(video_codec_args(
        route,
        &tuning,
        &QualitySpec::Preset(ConversionQualityPreset::Medium),
        None,
        None,
    ));
    args.extend(filter_args(card_upload_filters(route, &tuning)));
    args.extend(pair("-f", "nut"));
    args.push("pipe:1".to_owned());
    args
}

/// GIF 走调色板两段滤镜:fps/缩放 → palettegen → paletteuse。
/// 质量档位映射帧率与调色板色数;用户帧率覆盖优先生效。
pub(super) fn gif_stream_args(
    preset: ConversionQualityPreset,
    request: &ConversionRequest,
) -> Vec<String> {
    let (preset_fps, max_colors) = match preset {
        ConversionQualityPreset::Low => (10u32, 64u32),
        ConversionQualityPreset::Medium => (15, 128),
        ConversionQualityPreset::High => (24, 256),
    };
    let fps = frame_rate(request).unwrap_or_else(|| preset_fps.to_string());
    let mut chain = vec![format!("fps={fps}")];
    chain.extend(filter_chain(request, None, Some(Scaler::Lanczos)));
    let chain = format!(
        "{},split[p][q];[p]palettegen=max_colors={max_colors}[out];[q][out]paletteuse=dither=sierra2_4a",
        chain.join(",")
    );
    vec!["-filter_complex".to_owned(), chain, "-an".to_owned()]
}

fn pair(flag: &str, value: impl Into<String>) -> Vec<String> {
    vec![flag.to_owned(), value.into()]
}

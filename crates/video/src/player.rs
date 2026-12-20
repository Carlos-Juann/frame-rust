//! Hardware-accelerated, efficiency-tuned `libmpv` video wallpaper player.

use std::path::Path;
use std::sync::Arc;

use crate::error::{Result, VideoError};
use crate::mpv_ffi::{MpvHandle, MpvLibrary};
use crate::scaling::VideoScaleMode;

/// Rendering & hardware decoding profile for `libmpv` on Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MpvRenderBackend {
    /// **Recommended (maximum efficiency)**: `vo=gpu-next` + `gpu-api=d3d11` +
    /// `hwdec=d3d11va` + `d3d11va-zero-copy=yes` + `d3d11-flip=yes`.
    /// Decodes on fixed-function Video Decode silicon and samples directly in one GPU pass
    /// with zero CPU readback and zero `wgpu` overhead.
    #[default]
    GpuNextD3d11ZeroCopy,
    /// Same as `GpuNextD3d11ZeroCopy`, with `d3d11va-zero-copy=no` (fallback if a driver
    /// exhibits codec-padding edge artifacts).
    GpuNextD3d11Copy,
    /// Legacy `vo=gpu` + `gpu-api=d3d11` + `hwdec=d3d11va` fallback for older `libmpv` builds.
    GpuD3d11,
    /// Diagnostic software decode fallback (`vo=gpu`, `hwdec=no`).
    SoftwareFallback,
}

impl MpvRenderBackend {
    /// Parses CLI backend selector string.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "gpu-next-zero-copy" | "zero-copy" | "auto" => Some(Self::GpuNextD3d11ZeroCopy),
            "gpu-next-copy" | "copy" => Some(Self::GpuNextD3d11Copy),
            "gpu-d3d11" | "gpu" => Some(Self::GpuD3d11),
            "software" | "sw" => Some(Self::SoftwareFallback),
            _ => None,
        }
    }

    /// Returns the exact `(option, value)` pairs applied before `mpv_initialize`.
    #[must_use]
    pub fn mpv_backend_options(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::GpuNextD3d11ZeroCopy => &[
                ("vo", "gpu-next"),
                ("gpu-api", "d3d11"),
                ("hwdec", "d3d11va"),
                ("d3d11va-zero-copy", "yes"),
                ("d3d11-flip", "yes"),
                ("hwdec-codecs", "all"),
            ],
            Self::GpuNextD3d11Copy => &[
                ("vo", "gpu-next"),
                ("gpu-api", "d3d11"),
                ("hwdec", "d3d11va"),
                ("d3d11va-zero-copy", "no"),
                ("d3d11-flip", "yes"),
                ("hwdec-codecs", "all"),
            ],
            Self::GpuD3d11 => &[
                ("vo", "gpu"),
                ("gpu-api", "d3d11"),
                ("hwdec", "d3d11va"),
                ("d3d11-flip", "yes"),
                ("hwdec-codecs", "all"),
            ],
            Self::SoftwareFallback => &[("vo", "gpu"), ("hwdec", "no")],
        }
    }
}

/// Configuration for creating a [`VideoPlayer`] bound to an embedded monitor `HWND`.
#[derive(Debug, Clone)]
pub struct VideoPlayerConfig {
    /// Hardware decode & D3D11 presentation backend.
    pub backend: MpvRenderBackend,
    /// Video aspect-ratio scaling mode (`fill`, `fit`, `stretch`, `center`).
    pub scale_mode: VideoScaleMode,
    /// Start muted (`true` by default for wallpapers).
    pub muted: bool,
    /// Initial volume (`0.0..=100.0`).
    pub volume: f64,
    /// Playback speed multiplier (`1.0` = normal).
    pub speed: f64,
    /// Loop file seamlessly forever (`true` by default for wallpapers).
    pub loop_file: bool,
    /// Optional explicit D3D11 adapter name (e.g. `"AMD Radeon 780M Graphics"`) to keep
    /// laptop discrete GPUs asleep during video playback.
    pub d3d11_adapter: Option<String>,
    /// Mirror left and right. Needs a software video filter, so decoding switches from
    /// zero-copy D3D11 surfaces to `d3d11va-copy` (a little more CPU/GPU per frame).
    pub flip_x: bool,
    /// Mirror top and bottom (same decoding trade-off as `flip_x`).
    pub flip_y: bool,
    /// Horizontal justification in `-1.0..=1.0` (`-1` left edge, `0` centered, `1` right edge):
    /// where the video sits when it leaves bars (`fit`, `center`) and which side is cropped by
    /// `fill`. Applied after the mirror filter, so it is the final on-screen side.
    pub align_x: f32,
}

/// Formats the `libmpv` `video-align-x` option value for a justification in `-1.0..=1.0`
/// (out-of-range and non-finite values are clamped / treated as centered).
#[must_use]
pub fn mpv_align_x_value(align_x: f32) -> String {
    let v = if align_x.is_finite() {
        align_x.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    format!("{v:.3}")
}

/// Returns the `libmpv` `vf` value that mirrors the picture, or `None` when no flip is wanted.
#[must_use]
pub const fn mpv_flip_filter(flip_x: bool, flip_y: bool) -> Option<&'static str> {
    match (flip_x, flip_y) {
        (false, false) => None,
        (true, false) => Some("lavfi=[hflip]"),
        (false, true) => Some("lavfi=[vflip]"),
        (true, true) => Some("lavfi=[hflip,vflip]"),
    }
}

impl Default for VideoPlayerConfig {
    fn default() -> Self {
        Self {
            backend: MpvRenderBackend::GpuNextD3d11ZeroCopy,
            scale_mode: VideoScaleMode::Fill,
            muted: true,
            volume: 50.0,
            speed: 1.0,
            loop_file: true,
            d3d11_adapter: None,
            flip_x: false,
            flip_y: false,
            align_x: 0.0,
        }
    }
}

/// Live runtime telemetry reported by `libmpv` (used by benchmarks and diagnostics).
#[derive(Debug, Clone, Default)]
pub struct VideoPlaybackStats {
    /// Active hardware decoder reported by mpv (e.g. `"d3d11va"`, `"no"`).
    pub active_hwdec: Option<String>,
    /// Active video output driver (e.g. `"gpu-next"`).
    pub active_vo: Option<String>,
    /// Decoded video width in pixels.
    pub video_width: Option<i64>,
    /// Decoded video height in pixels.
    pub video_height: Option<i64>,
    /// Estimated displayed video frame rate.
    pub estimated_fps: Option<f64>,
    /// Dropped frame count since playback started.
    pub dropped_frames: Option<i64>,
}

/// One hardware-accelerated `libmpv` video player attached to a monitor's embedded `HWND`.
pub struct VideoPlayer {
    handle: MpvHandle,
    paused: bool,
    muted: bool,
    volume: f64,
    scale_mode: VideoScaleMode,
    backend: MpvRenderBackend,
}

impl VideoPlayer {
    /// Creates and initializes a low-overhead `libmpv` instance attached directly to `hwnd`.
    pub fn attach_to_hwnd(
        lib: &Arc<MpvLibrary>,
        hwnd: isize,
        config: VideoPlayerConfig,
    ) -> Result<Self> {
        let handle = lib.create_handle()?;

        // Attach directly to our embedded monitor HWND (`wid`).
        handle.set_option_i64("wid", hwnd as i64)?;

        // Strip all interactive player bloat for minimal RAM, CPU, and startup latency.
        for (opt, val) in [
            ("config", "no"),
            ("load-scripts", "no"),
            ("ytdl", "no"),
            ("osc", "no"),
            ("osd-level", "0"),
            ("input-default-bindings", "no"),
            ("input-vo-keyboard", "no"),
            ("input-cursor", "no"),
            ("cursor-autohide", "no"),
            ("keep-open", "yes"),
            ("image-display-duration", "inf"),
            ("idle", "yes"),
            ("interpolation", "no"),
            // Small demuxer cache keeps local looping wallpaper RAM footprint tiny.
            ("cache", "no"),
            ("demuxer-max-bytes", "8MiB"),
            ("demuxer-max-back-bytes", "2MiB"),
            ("hr-seek", "no"),
            ("sub", "no"),
            ("audio-display", "no"),
            ("deband", "no"),
            // Fast bilinear/spline scaling keeps integrated GPU power near minimum.
            ("scale", "bilinear"),
            ("cscale", "bilinear"),
            ("dscale", "bilinear"),
            ("dither-depth", "no"),
        ] {
            // Non-fatal if an older libmpv ignores a minor tuning option, log at debug.
            if let Err(err) = handle.set_option_string(opt, val) {
                tracing::debug!(option = opt, value = val, error = %err, "optional mpv tuning skipped");
            }
        }

        // Apply selected D3D11 / hardware decoding backend options.
        for &(opt, val) in config.backend.mpv_backend_options() {
            handle.set_option_string(opt, val)?;
        }

        // Mirroring runs a software filter, which cannot read zero-copy D3D11 surfaces: decode
        // with copy-back instead (software fallback already decodes in system memory).
        if let Some(filter) = mpv_flip_filter(config.flip_x, config.flip_y) {
            if config.backend != MpvRenderBackend::SoftwareFallback {
                handle.set_option_string("hwdec", "d3d11va-copy")?;
            }
            handle.set_option_string("vf", filter)?;
        }

        if let Some(ref adapter) = config.d3d11_adapter
            && let Err(err) = handle.set_option_string("d3d11-adapter", adapter)
        {
            tracing::warn!(adapter, error = %err, "failed to pin mpv d3d11-adapter");
        }

        // Seamless infinite loop for wallpaper playback.
        handle.set_option_string("loop-file", if config.loop_file { "inf" } else { "no" })?;

        // Audio defaults.
        if config.muted {
            handle.set_option_string("mute", "yes")?;
            // Skip audio decoding work completely when muted if desired? Keep `mute=yes` so
            // live unmute works instantly without reloading the file.
        } else {
            handle.set_option_string("mute", "no")?;
        }

        // Apply initial scaling mode.
        let scale_opts = config.scale_mode.mpv_properties();
        handle.set_option_string("keepaspect", scale_opts.keepaspect)?;
        handle.set_option_string("panscan", scale_opts.panscan)?;
        handle.set_option_string("video-unscaled", scale_opts.video_unscaled)?;
        if let Err(err) =
            handle.set_option_string("video-align-x", &mpv_align_x_value(config.align_x))
        {
            tracing::debug!(error = %err, "video-align-x not supported by this libmpv; staying centered");
        }

        handle.initialize()?;

        let clamped_vol = config.volume.clamp(0.0, 100.0);
        let _ = handle.set_property_f64("volume", clamped_vol);
        let clamped_speed = config.speed.clamp(0.1, 4.0);
        if (clamped_speed - 1.0).abs() > f64::EPSILON {
            let _ = handle.set_property_f64("speed", clamped_speed);
        }

        Ok(Self {
            handle,
            paused: false,
            muted: config.muted,
            volume: clamped_vol,
            scale_mode: config.scale_mode,
            backend: config.backend,
        })
    }

    /// Loads and starts playing a local video file.
    pub fn load_file(&self, path: &Path) -> Result<()> {
        if !path.exists() {
            return Err(VideoError::MediaFileNotFound(path.to_path_buf()));
        }
        let path_str = path.to_string_lossy();
        self.handle.command(&["loadfile", &path_str, "replace"])
    }

    /// Pauses or resumes video decoding & presentation (no-op if state is unchanged).
    pub fn set_paused(&mut self, paused: bool) -> Result<()> {
        if self.paused == paused {
            return Ok(());
        }
        self.handle.set_property_flag("pause", paused)?;
        self.paused = paused;
        Ok(())
    }

    /// Returns whether playback is currently paused.
    #[must_use]
    pub const fn is_paused(&self) -> bool {
        self.paused
    }

    /// Mutes or unmutes audio output.
    pub fn set_muted(&mut self, muted: bool) -> Result<()> {
        if self.muted == muted {
            return Ok(());
        }
        self.handle.set_property_flag("mute", muted)?;
        self.muted = muted;
        Ok(())
    }

    /// Sets volume in `0.0..=100.0`.
    pub fn set_volume(&mut self, volume: f64) -> Result<()> {
        let clamped = volume.clamp(0.0, 100.0);
        self.handle.set_property_f64("volume", clamped)?;
        self.volume = clamped;
        Ok(())
    }

    /// Updates the live aspect-ratio scaling mode (`fill`, `fit`, `stretch`, `center`).
    pub fn set_scale_mode(&mut self, mode: VideoScaleMode) -> Result<()> {
        if self.scale_mode == mode {
            return Ok(());
        }
        let opts = mode.mpv_properties();
        self.handle
            .set_property_string("keepaspect", opts.keepaspect)?;
        self.handle.set_property_string("panscan", opts.panscan)?;
        self.handle
            .set_property_string("video-unscaled", opts.video_unscaled)?;
        self.scale_mode = mode;
        Ok(())
    }

    /// Drains pending `libmpv` events without blocking. Returns `true` on shutdown.
    pub fn drain_events(&self) -> bool {
        self.handle.drain_events()
    }

    /// Queries live hardware decoding & frame-rate telemetry from `libmpv`.
    #[must_use]
    pub fn query_stats(&self) -> VideoPlaybackStats {
        VideoPlaybackStats {
            active_hwdec: self.handle.get_property_string("hwdec-current"),
            active_vo: self.handle.get_property_string("current-vo"),
            video_width: self.handle.get_property_i64("video-params/w"),
            video_height: self.handle.get_property_i64("video-params/h"),
            estimated_fps: self.handle.get_property_f64("estimated-vf-fps"),
            dropped_frames: self.handle.get_property_i64("vo-drop-frame-count"),
        }
    }

    /// Returns the configured [`MpvRenderBackend`].
    #[must_use]
    pub const fn backend(&self) -> MpvRenderBackend {
        self.backend
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mpv_align_x_value_clamps_and_formats() {
        assert_eq!(mpv_align_x_value(-1.0), "-1.000");
        assert_eq!(mpv_align_x_value(0.0), "0.000");
        assert_eq!(mpv_align_x_value(1.0), "1.000");
        assert_eq!(mpv_align_x_value(7.5), "1.000");
        assert_eq!(mpv_align_x_value(-3.0), "-1.000");
        assert_eq!(mpv_align_x_value(f32::NAN), "0.000");
        assert_eq!(VideoPlayerConfig::default().align_x, 0.0);
    }

    #[test]
    fn mpv_flip_filter_maps_each_mirror_mode() {
        assert_eq!(mpv_flip_filter(false, false), None);
        assert_eq!(mpv_flip_filter(true, false), Some("lavfi=[hflip]"));
        assert_eq!(mpv_flip_filter(false, true), Some("lavfi=[vflip]"));
        assert_eq!(mpv_flip_filter(true, true), Some("lavfi=[hflip,vflip]"));
    }

    #[test]
    fn backend_options_enable_d3d11va_zero_copy_by_default() {
        let opts = MpvRenderBackend::default().mpv_backend_options();
        assert!(opts.contains(&("vo", "gpu-next")));
        assert!(opts.contains(&("gpu-api", "d3d11")));
        assert!(opts.contains(&("hwdec", "d3d11va")));
        assert!(opts.contains(&("d3d11va-zero-copy", "yes")));
    }

    #[test]
    fn backend_parser_accepts_all_documented_variants() {
        assert_eq!(
            MpvRenderBackend::parse("gpu-next-zero-copy"),
            Some(MpvRenderBackend::GpuNextD3d11ZeroCopy)
        );
        assert_eq!(
            MpvRenderBackend::parse("gpu-next-copy"),
            Some(MpvRenderBackend::GpuNextD3d11Copy)
        );
        assert_eq!(
            MpvRenderBackend::parse("gpu-d3d11"),
            Some(MpvRenderBackend::GpuD3d11)
        );
        assert_eq!(
            MpvRenderBackend::parse("software"),
            Some(MpvRenderBackend::SoftwareFallback)
        );
        assert_eq!(MpvRenderBackend::parse("unknown"), None);
    }
}

//! Turns a camera's compressed video into pictures by running `ffmpeg` as a child process.

use std::collections::VecDeque;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{bail, Context};
use homeview_core::models::RgbaFrame;
use homeview_i18n::{tr, trf};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::sync::{mpsc, oneshot, watch};

use crate::eufy_ws::VideoCodec;

/// Chunks waiting to be written to the decoder before new ones are dropped.
const INPUT_QUEUE_CHUNKS: usize = 256;
const STDERR_LINES_KEPT: usize = 10;
const AVAILABILITY_TIMEOUT: Duration = Duration::from_secs(5);

/// Which program decodes the video and what the pictures look like.
#[derive(Debug, Clone)]
pub struct DecoderConfig {
    /// Program to run; "ffmpeg" by default.
    pub program: String,
    /// Output width; frames are scaled and letterboxed to exactly this size.
    pub width: u32,
    /// Output height.
    pub height: u32,
    /// Output frames per second.
    pub fps: u32,
}

impl Default for DecoderConfig {
    fn default() -> Self {
        Self {
            program: "ffmpeg".to_string(),
            width: 640,
            height: 360,
            fps: 10,
        }
    }
}

/// True if the decoder program can be started (`<program> -version` exits successfully).
pub async fn decoder_available(program: &str) -> bool {
    let mut command = Command::new(program);
    command
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    hide_console_window(&mut command);
    matches!(
        tokio::time::timeout(AVAILABILITY_TIMEOUT, command.status()).await,
        Ok(Ok(status)) if status.success()
    )
}

fn input_flags() -> Vec<String> {
    [
        "-hide_banner",
        "-loglevel",
        "error",
        "-fflags",
        "nobuffer",
        "-flags",
        "low_delay",
        "-probesize",
        "32768",
        "-analyzeduration",
        "0",
    ]
    .map(String::from)
    .to_vec()
}

fn output_flags(cfg: &DecoderConfig) -> Vec<String> {
    let (w, h, fps) = (cfg.width, cfg.height, cfg.fps.max(1));
    let filter = format!(
        "fps={fps},scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2"
    );
    vec![
        "-an".to_string(),
        "-vf".to_string(),
        filter,
        "-pix_fmt".to_string(),
        "rgba".to_string(),
        "-f".to_string(),
        "rawvideo".to_string(),
        "pipe:1".to_string(),
    ]
}

/// The exact argument list passed to the program for a stream pushed in through stdin.
pub fn pipe_args(cfg: &DecoderConfig, codec: VideoCodec) -> Vec<String> {
    let format = match codec {
        VideoCodec::H264 => "h264",
        VideoCodec::H265 => "hevc",
    };
    let mut args = input_flags();
    args.extend(["-f", format, "-i", "pipe:0"].map(String::from));
    args.extend(output_flags(cfg));
    args
}

/// The exact argument list passed to the program for a stream it opens itself.
pub fn url_args(cfg: &DecoderConfig, url: &str) -> Vec<String> {
    let mut args = input_flags();
    // ffmpeg rejects `-rtsp_transport` for inputs that are not RTSP.
    let scheme = url.split("://").next().unwrap_or_default();
    if scheme.eq_ignore_ascii_case("rtsp") || scheme.eq_ignore_ascii_case("rtsps") {
        args.extend(["-rtsp_transport", "tcp"].map(String::from));
    }
    args.extend(["-i".to_string(), url.to_string()]);
    args.extend(output_flags(cfg));
    args
}

/// A running decoder and the pictures it produces. Dropping it kills the child process.
pub struct FrameStream {
    /// Decoded pictures, newest last. The channel is small; when the reader falls behind, old frames are dropped.
    pub frames: mpsc::Receiver<RgbaFrame>,
    input: Option<mpsc::Sender<Vec<u8>>>,
    failure: Arc<Mutex<Option<String>>>,
    /// Dropped together with the stream, which tells the supervisor task to kill the child.
    _alive: oneshot::Sender<()>,
}

impl FrameStream {
    /// Feeds raw stream bytes to the decoder. Only meaningful for streams made with `spawn_pipe_decoder`.
    /// Never blocks the caller for long: if the decoder is not keeping up, the chunk is dropped.
    pub fn push(&self, data: Vec<u8>) {
        if let Some(input) = &self.input {
            let _ = input.try_send(data);
        }
    }

    /// Why the decoder stopped, once it has (exit status and the last lines it wrote to stderr).
    pub fn failure(&self) -> Option<String> {
        self.failure
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

/// Decodes a raw H.264/H.265 byte stream pushed in with `FrameStream::push`.
/// Must be called from within a Tokio runtime.
pub fn spawn_pipe_decoder(cfg: DecoderConfig, codec: VideoCodec) -> anyhow::Result<FrameStream> {
    let args = pipe_args(&cfg, codec);
    spawn_decoder(cfg, args, true)
}

/// Decodes a network stream ffmpeg can open itself, e.g. an rtsp:// URL.
/// Must be called from within a Tokio runtime.
pub fn spawn_url_decoder(cfg: DecoderConfig, url: &str) -> anyhow::Result<FrameStream> {
    let args = url_args(&cfg, url);
    spawn_decoder(cfg, args, false)
}

#[cfg(windows)]
fn hide_console_window(command: &mut Command) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_console_window(_command: &mut Command) {}

fn spawn_decoder(
    cfg: DecoderConfig,
    args: Vec<String>,
    piped_input: bool,
) -> anyhow::Result<FrameStream> {
    let frame_len = (cfg.width as usize)
        .checked_mul(cfg.height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .filter(|len| *len > 0)
        .with_context(|| {
            trf!(
                "invalid frame size {width}x{height}",
                width = cfg.width,
                height = cfg.height
            )
        })?;
    if tokio::runtime::Handle::try_current().is_err() {
        bail!(
            "{}",
            tr("a video decoder can only be started from within a Tokio runtime")
        );
    }

    let mut command = Command::new(&cfg.program);
    command
        .args(&args)
        .stdin(if piped_input {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    hide_console_window(&mut command);
    let mut child = command.spawn().with_context(|| {
        trf!(
            "could not start the video decoder `{program}`",
            program = cfg.program
        )
    })?;

    let stdout = child
        .stdout
        .take()
        .context(tr("the decoder has no stdout"))?;
    let stderr = child
        .stderr
        .take()
        .context(tr("the decoder has no stderr"))?;

    let input = match child.stdin.take() {
        Some(stdin) if piped_input => {
            let (tx, rx) = mpsc::channel(INPUT_QUEUE_CHUNKS);
            tokio::spawn(write_input(stdin, rx));
            Some(tx)
        }
        _ => None,
    };

    // One frame waits in the channel; behind it only the newest decoded frame is kept, so a slow
    // reader sees at most one stale picture.
    let (frame_tx, frames) = mpsc::channel(1);
    let (latest_tx, latest_rx) = watch::channel(None);
    tokio::spawn(read_frames(
        stdout, cfg.width, cfg.height, frame_len, latest_tx,
    ));
    tokio::spawn(forward_frames(latest_rx, frame_tx.clone()));

    let failure = Arc::new(Mutex::new(None));
    let (alive, dropped) = oneshot::channel();
    tokio::spawn(supervise(
        child,
        cfg.program,
        stderr,
        dropped,
        failure.clone(),
        frame_tx,
    ));

    Ok(FrameStream {
        frames,
        input,
        failure,
        _alive: alive,
    })
}

async fn write_input(mut stdin: ChildStdin, mut chunks: mpsc::Receiver<Vec<u8>>) {
    while let Some(chunk) = chunks.recv().await {
        if stdin.write_all(&chunk).await.is_err() {
            break;
        }
    }
}

async fn read_frames(
    mut stdout: ChildStdout,
    width: u32,
    height: u32,
    frame_len: usize,
    latest: watch::Sender<Option<RgbaFrame>>,
) {
    loop {
        let mut pixels = vec![0u8; frame_len];
        if stdout.read_exact(&mut pixels).await.is_err() {
            break;
        }
        latest.send_replace(Some(RgbaFrame::new(width, height, pixels)));
    }
}

async fn forward_frames(
    mut latest: watch::Receiver<Option<RgbaFrame>>,
    frames: mpsc::Sender<RgbaFrame>,
) {
    // Reserving room first means the frame is picked only when the reader can take it.
    while let Ok(slot) = frames.reserve().await {
        if latest.changed().await.is_err() {
            break;
        }
        let frame = latest.borrow_and_update().clone();
        if let Some(frame) = frame {
            slot.send(frame);
        }
    }
}

async fn last_stderr_lines(stderr: ChildStderr) -> Vec<String> {
    let mut reader = BufReader::new(stderr);
    let mut lines = VecDeque::with_capacity(STDERR_LINES_KEPT);
    let mut raw = Vec::new();
    loop {
        raw.clear();
        match reader.read_until(b'\n', &mut raw).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let line = String::from_utf8_lossy(&raw).trim().to_string();
        if line.is_empty() {
            continue;
        }
        if lines.len() == STDERR_LINES_KEPT {
            lines.pop_front();
        }
        lines.push_back(line);
    }
    lines.into()
}

/// Waits for the child to exit and records why; kills it when the `FrameStream` is dropped.
async fn supervise(
    mut child: Child,
    program: String,
    stderr: ChildStderr,
    mut dropped: oneshot::Receiver<()>,
    failure: Arc<Mutex<Option<String>>>,
    // Held so `frames` only reports the end of the stream after `failure` is set.
    frames_open: mpsc::Sender<RgbaFrame>,
) {
    let stderr_lines = tokio::spawn(last_stderr_lines(stderr));
    let status = tokio::select! {
        status = child.wait() => status,
        _ = &mut dropped => {
            let _ = child.kill().await;
            return;
        }
    };
    let lines = tokio::select! {
        lines = stderr_lines => lines.unwrap_or_default(),
        _ = &mut dropped => return,
    };

    let mut message = match status {
        Ok(status) => trf!(
            "{program} stopped ({status})",
            program = program,
            status = status
        ),
        Err(err) => trf!("{program} stopped ({err})", program = program, err = err),
    };
    if !lines.is_empty() {
        message.push_str(": ");
        message.push_str(&lines.join("\n"));
    }
    tracing::debug!("{message}");
    *failure
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(message);
    drop(frames_open);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> DecoderConfig {
        DecoderConfig {
            program: "ffmpeg".to_string(),
            width: 320,
            height: 180,
            fps: 5,
        }
    }

    fn value_after<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
        let at = args.iter().position(|arg| arg == flag)?;
        args.get(at + 1).map(String::as_str)
    }

    #[test]
    fn default_config_is_ffmpeg_640x360_at_10_fps() {
        let cfg = DecoderConfig::default();
        assert_eq!(
            (cfg.program.as_str(), cfg.width, cfg.height, cfg.fps),
            ("ffmpeg", 640, 360, 10)
        );
    }

    #[test]
    fn pipe_args_name_the_codec_and_the_pipes() {
        let h264 = pipe_args(&cfg(), VideoCodec::H264);
        assert_eq!(value_after(&h264, "-f"), Some("h264"));
        assert_eq!(value_after(&h264, "-i"), Some("pipe:0"));
        assert_eq!(h264.last().map(String::as_str), Some("pipe:1"));

        let h265 = pipe_args(&cfg(), VideoCodec::H265);
        assert_eq!(value_after(&h265, "-f"), Some("hevc"));
        assert_eq!(
            h265.join(" "),
            "-hide_banner -loglevel error -fflags nobuffer -flags low_delay -probesize 32768 \
             -analyzeduration 0 -f hevc -i pipe:0 -an \
             -vf fps=5,scale=320:180:force_original_aspect_ratio=decrease,pad=320:180:(ow-iw)/2:(oh-ih)/2 \
             -pix_fmt rgba -f rawvideo pipe:1"
        );
    }

    #[test]
    fn url_args_carry_the_url() {
        let url = "rtsp://192.168.1.20/live0";
        let args = url_args(&cfg(), url);
        assert_eq!(value_after(&args, "-i"), Some(url));
        assert_eq!(value_after(&args, "-rtsp_transport"), Some("tcp"));
        assert!(!args.contains(&"pipe:0".to_string()));
        assert_eq!(value_after(&args, "-pix_fmt"), Some("rgba"));
        // Input options must come before the input they apply to.
        let position = |flag: &str| args.iter().position(|arg| arg == flag);
        assert!(position("-rtsp_transport") < position("-i"));
        assert!(position("-i") < position("-vf"));

        let http = url_args(&cfg(), "http://192.168.1.20/stream.m3u8");
        assert!(!http.contains(&"-rtsp_transport".to_string()));
    }

    #[test]
    fn zero_fps_is_raised_to_one() {
        let args = pipe_args(&DecoderConfig { fps: 0, ..cfg() }, VideoCodec::H264);
        assert!(value_after(&args, "-vf").is_some_and(|vf| vf.starts_with("fps=1,")));
    }
}

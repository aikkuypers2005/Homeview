//! Runs the decoder plumbing against `fake_decoder`, a stand-in for ffmpeg built from this crate.

use std::path::PathBuf;
use std::time::Duration;

use homeview_cameras::decode::{
    decoder_available, spawn_pipe_decoder, spawn_url_decoder, DecoderConfig, FrameStream,
};
use homeview_cameras::eufy_ws::VideoCodec;
use homeview_core::models::RgbaFrame;

const WAIT: Duration = Duration::from_secs(5);

fn fake(width: u32, height: u32) -> DecoderConfig {
    DecoderConfig {
        program: env!("CARGO_BIN_EXE_fake_decoder").to_string(),
        width,
        height,
        fps: 10,
    }
}

async fn next_frame(stream: &mut FrameStream) -> RgbaFrame {
    tokio::time::timeout(WAIT, stream.frames.recv())
        .await
        .expect("no frame arrived")
        .expect("the decoder stopped")
}

fn scratch_file(name: &str) -> PathBuf {
    let path =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    path
}

#[tokio::test]
async fn frames_have_the_configured_size_and_the_decoded_content() {
    let mut stream = spawn_pipe_decoder(fake(4, 2), VideoCodec::H264).unwrap();

    stream.push(vec![10, 20, 30, 40]);
    let frame = next_frame(&mut stream).await;
    assert_eq!((frame.width, frame.height), (4, 2));
    assert_eq!(frame.data.len(), 4 * 2 * 4);
    assert_eq!(*frame.data, [10, 20, 30, 40].repeat(8));

    // A chunk may end in the middle of a frame's worth of input.
    stream.push(vec![1, 2]);
    stream.push(vec![3, 4]);
    let frame = next_frame(&mut stream).await;
    assert_eq!(*frame.data, [1, 2, 3, 4].repeat(8));

    assert_eq!(stream.failure(), None);
}

#[tokio::test]
async fn slow_reader_gets_the_newest_frame() {
    let mut stream = spawn_pipe_decoder(fake(2, 2), VideoCodec::H265).unwrap();
    for n in 1..=6u8 {
        stream.push(vec![n; 4]);
    }
    // Let the decoder get through all six while nobody reads.
    tokio::time::sleep(Duration::from_millis(1000)).await;

    // One old frame may still be waiting (whether it is depends on how fast the system
    // passes data along); after it comes the newest, and nothing in between.
    let mut first = next_frame(&mut stream).await;
    if *first.data == [1u8; 4].repeat(4) {
        first = next_frame(&mut stream).await;
    }
    assert_eq!(
        *first.data,
        [6u8; 4].repeat(4),
        "frames in between are dropped"
    );
}

#[tokio::test]
async fn failure_reports_exit_status_and_stderr() {
    let mut stream = spawn_url_decoder(fake(4, 2), "fail://front-door-camera").unwrap();
    assert_eq!(stream.failure(), None);

    let end = tokio::time::timeout(WAIT, stream.frames.recv())
        .await
        .expect("the frame channel must close when the decoder exits");
    assert!(end.is_none());

    let failure = stream.failure().expect("failure is set once frames end");
    assert!(
        failure.contains("fake_decoder: cannot open front-door-camera"),
        "{failure}"
    );
    assert!(failure.contains('3'), "exit code missing: {failure}");
    assert!(
        failure.contains("fake_decoder"),
        "program missing: {failure}"
    );
}

#[tokio::test]
async fn clean_exit_is_reported_too() {
    // The fake reads stdin for any other input; a URL stream has no stdin, so it exits at once.
    let mut stream = spawn_url_decoder(fake(2, 2), "rtsp://127.0.0.1/unused").unwrap();
    let end = tokio::time::timeout(WAIT, stream.frames.recv())
        .await
        .expect("the frame channel must close when the decoder exits");
    assert!(end.is_none());
    assert!(stream.failure().is_some());
    // Pushing into a URL stream, or a stopped one, is harmless.
    stream.push(vec![1, 2, 3, 4]);
}

#[tokio::test]
async fn empty_frame_size_is_refused() {
    assert!(spawn_pipe_decoder(fake(0, 2), VideoCodec::H264).is_err());
}

#[tokio::test]
async fn dropping_the_stream_kills_the_child() {
    let beat_file = scratch_file("beat");
    // The fake appends one byte per beat, so the file length counts its heartbeats.
    let read_beat = || std::fs::metadata(&beat_file).ok().map(|meta| meta.len());
    let url = format!("beat://{}", beat_file.display());
    let mut stream = spawn_url_decoder(fake(2, 2), &url).unwrap();
    assert_eq!(*next_frame(&mut stream).await.data, [1, 2, 3, 4].repeat(4));

    // The child is alive: its counter keeps rising.
    let rising = tokio::time::timeout(WAIT, async {
        loop {
            if let Some(first) = read_beat() {
                tokio::time::sleep(Duration::from_millis(100)).await;
                if read_beat().is_some_and(|later| later > first) {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(rising.is_ok(), "the fake decoder never started counting");
    assert_eq!(stream.failure(), None);

    drop(stream);

    // The child is gone: the counter stops and stays stopped.
    let stopped = tokio::time::timeout(WAIT, async {
        loop {
            let before = read_beat();
            tokio::time::sleep(Duration::from_millis(400)).await;
            if before.is_some() && read_beat() == before {
                break;
            }
        }
    })
    .await;
    if stopped.is_err() {
        let first = read_beat();
        tokio::time::sleep(Duration::from_millis(500)).await;
        let second = read_beat();
        panic!(
            "the child kept running after the stream was dropped: {first:?} beats, then {second:?}"
        );
    }
    let _ = std::fs::remove_file(&beat_file);
}

#[tokio::test]
async fn decoder_available_checks_that_the_program_runs() {
    assert!(decoder_available(env!("CARGO_BIN_EXE_fake_decoder")).await);
    assert!(!decoder_available("homeview-no-such-decoder-program").await);
}

#[tokio::test]
async fn missing_program_is_an_error() {
    let cfg = DecoderConfig {
        program: "homeview-no-such-decoder-program".to_string(),
        ..DecoderConfig::default()
    };
    let error = match spawn_pipe_decoder(cfg, VideoCodec::H264) {
        Ok(_) => panic!("spawning a missing program must fail"),
        Err(error) => error,
    };
    assert!(
        error
            .to_string()
            .contains("homeview-no-such-decoder-program"),
        "{error}"
    );
}

#[test]
fn starting_a_decoder_outside_a_runtime_is_an_error() {
    assert!(spawn_pipe_decoder(fake(2, 2), VideoCodec::H264).is_err());
}

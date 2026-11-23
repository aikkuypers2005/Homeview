//! Stand-in for `ffmpeg`, used only by this crate's tests.
//!
//! It takes the same arguments as the real decoder and reads the frame size from the `scale=W:H`
//! part of the `-vf` filter. What it does depends on the `-i` input:
//! - `fail://<text>`: writes `<text>` to stderr and exits with code 3.
//! - `beat://<path>`: writes one frame, then appends a byte to `<path>` every 20 ms until killed.
//! - anything else (`pipe:0`): for every 4 bytes read from stdin, writes one frame whose pixels
//!   all equal those bytes, and exits successfully when stdin ends.
//!
//! `-version` prints a line and exits successfully.

use std::io::{self, Read, Write};
use std::process::ExitCode;
use std::time::Duration;

fn value_after<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    let at = args.iter().position(|arg| arg == flag)?;
    args.get(at + 1).map(String::as_str)
}

fn frame_size(args: &[String]) -> Option<(usize, usize)> {
    let filter = value_after(args, "-vf")?;
    let scale = filter
        .split(',')
        .find_map(|part| part.strip_prefix("scale="))?;
    let mut numbers = scale.split(':');
    let width = numbers.next()?.parse().ok()?;
    let height = numbers.next()?.parse().ok()?;
    Some((width, height))
}

fn write_frame(out: &mut impl Write, pixel: [u8; 4], pixels: usize) -> io::Result<()> {
    out.write_all(&pixel.repeat(pixels))?;
    out.flush()
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "-version") {
        println!("fake_decoder version 0");
        return ExitCode::SUCCESS;
    }
    let (Some((width, height)), Some(input)) = (frame_size(&args), value_after(&args, "-i")) else {
        eprintln!("fake_decoder: missing -vf scale=W:H or -i");
        return ExitCode::from(2);
    };
    let pixels = width * height;
    let mut stdout = io::stdout().lock();

    if let Some(text) = input.strip_prefix("fail://") {
        eprintln!("fake_decoder: cannot open {text}");
        return ExitCode::from(3);
    }

    if let Some(path) = input.strip_prefix("beat://") {
        if write_frame(&mut stdout, [1, 2, 3, 4], pixels).is_err() {
            return ExitCode::from(4);
        }
        // Appending keeps the file readable at every instant, even if the process is killed mid-write.
        let beats = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path);
        let Ok(mut beats) = beats else {
            eprintln!("fake_decoder: cannot write {path}");
            return ExitCode::from(5);
        };
        loop {
            let _ = beats.write_all(b".");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    let mut stdin = io::stdin().lock();
    let mut pixel = [0u8; 4];
    while stdin.read_exact(&mut pixel).is_ok() {
        if write_frame(&mut stdout, pixel, pixels).is_err() {
            return ExitCode::from(4);
        }
    }
    ExitCode::SUCCESS
}

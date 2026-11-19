use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::sync::mpsc;

use homeview_core::config::ChimeConfig;
use rodio::buffer::SamplesBuffer;
use rodio::{Decoder, OutputStream, Sink};

#[derive(Clone)]
pub struct ChimePlayer {
    tx: mpsc::Sender<ChimeAction>,
}

enum ChimeAction {
    Play,
    Stop,
    SetEnabled(bool),
    SetVolume(f32),
}

impl ChimePlayer {
    pub fn spawn(mut cfg: ChimeConfig) -> Self {
        let (tx, rx) = mpsc::channel::<ChimeAction>();
        let precomputed_pcm = synthesize_homepod_chime_pcm(48_000);

        std::thread::Builder::new()
            .name("homeview-chime-audio".into())
            .spawn(move || {
                let stream_res = OutputStream::try_default();
                let (_stream, handle) = match stream_res {
                    Ok(pair) => pair,
                    Err(err) => {
                        tracing::warn!(
                            "No speaker audio device available for doorbell chime: {err}"
                        );
                        while rx.recv().is_ok() {}
                        return;
                    }
                };

                let mut active_sink: Option<Sink> = None;

                while let Ok(action) = rx.recv() {
                    match action {
                        ChimeAction::Play => {
                            if !cfg.enabled {
                                continue;
                            }
                            if let Some(old) = active_sink.take() {
                                old.stop();
                            }
                            match Sink::try_new(&handle) {
                                Ok(sink) => {
                                    sink.set_volume(cfg.volume.clamp(0.0, 1.5));
                                    let played_custom = if !cfg.custom_wav_path.trim().is_empty() {
                                        try_append_wav(&sink, Path::new(&cfg.custom_wav_path))
                                    } else {
                                        false
                                    };

                                    if !played_custom {
                                        let source =
                                            SamplesBuffer::new(1, 48_000, precomputed_pcm.clone());
                                        sink.append(source);
                                    }
                                    active_sink = Some(sink);
                                }
                                Err(err) => {
                                    tracing::warn!("Failed creating audio sink for chime: {err}");
                                }
                            }
                        }
                        ChimeAction::Stop => {
                            if let Some(sink) = active_sink.take() {
                                sink.stop();
                            }
                        }
                        ChimeAction::SetEnabled(enabled) => {
                            cfg.enabled = enabled;
                            if !enabled {
                                if let Some(sink) = active_sink.take() {
                                    sink.stop();
                                }
                            }
                        }
                        ChimeAction::SetVolume(vol) => {
                            cfg.volume = vol.clamp(0.0, 1.5);
                            if let Some(sink) = active_sink.as_ref() {
                                sink.set_volume(cfg.volume);
                            }
                        }
                    }
                }
            })
            .expect("failed spawning chime audio thread");

        Self { tx }
    }

    pub fn play(&self) {
        let _ = self.tx.send(ChimeAction::Play);
    }

    pub fn stop(&self) {
        let _ = self.tx.send(ChimeAction::Stop);
    }

    pub fn set_enabled(&self, enabled: bool) {
        let _ = self.tx.send(ChimeAction::SetEnabled(enabled));
    }

    pub fn set_volume(&self, volume: f32) {
        let _ = self.tx.send(ChimeAction::SetVolume(volume));
    }
}

fn try_append_wav(sink: &Sink, path: &Path) -> bool {
    let Ok(file) = File::open(path) else {
        tracing::warn!(
            "Custom chime WAV not found at {}, using built-in chime",
            path.display()
        );
        return false;
    };
    match Decoder::new(BufReader::new(file)) {
        Ok(decoder) => {
            sink.append(decoder);
            true
        }
        Err(err) => {
            tracing::warn!("Invalid custom chime WAV {}: {err}", path.display());
            false
        }
    }
}

/// Synthesizes a warm, crystalline two-note harmonic doorbell chime (E5 -> B5/G#5 major sixth/fifth)
/// inspired by modern smart-home speakers, suitable for a Raspberry Pi attached speaker.
pub fn synthesize_homepod_chime_pcm(sample_rate: u32) -> Vec<f32> {
    let duration_secs = 2.1_f32;
    let total_samples = (sample_rate as f32 * duration_secs) as usize;
    let mut out = vec![0.0_f32; total_samples];

    // Note 1 at t = 0.00s (E5: 659.25 Hz)
    add_bell_note(&mut out, sample_rate, 0.0, 659.25, 0.42, 3.8);
    // Note 2 at t = 0.34s (G#5: 830.61 Hz + gentle B5 fifth shimmer)
    add_bell_note(&mut out, sample_rate, 0.34, 830.61, 0.46, 2.9);
    add_bell_note(&mut out, sample_rate, 0.34, 987.77, 0.14, 3.6);

    // Soft limiter to guarantee zero clipping on small Pi speakers
    for s in &mut out {
        *s = (*s).tanh() * 0.85;
    }
    out
}

fn add_bell_note(
    buffer: &mut [f32],
    sample_rate: u32,
    start_sec: f32,
    freq_hz: f32,
    gain: f32,
    decay_rate: f32,
) {
    let start_idx = (start_sec * sample_rate as f32) as usize;
    let tau = std::f32::consts::TAU;

    for (i, sample) in buffer.iter_mut().enumerate().skip(start_idx) {
        let t = (i - start_idx) as f32 / sample_rate as f32;
        // 8ms soft cosine attack prevents speaker pop on Pi 3.5mm/I2S DACs
        let attack = (t / 0.008).min(1.0);
        let env = attack * (-t * decay_rate).exp();

        let fundamental = (tau * freq_hz * t).sin();
        let overtone_2 = 0.32 * (tau * freq_hz * 2.0 * t).sin() * (-t * decay_rate * 1.6).exp();
        let overtone_3 = 0.12 * (tau * freq_hz * 3.0 * t).sin() * (-t * decay_rate * 2.4).exp();

        *sample += gain * env * (fundamental + overtone_2 + overtone_3);
    }
}

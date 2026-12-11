//! Microphone capture with cpal. The cpal stream is not `Send`, so each
//! recording lives on its own thread, which also sends level updates to the
//! overlay.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use tauri::{AppHandle, Emitter};

pub const TARGET_RATE: u32 = 16_000;

pub struct Captured {
    /// Mono samples at `TARGET_RATE`.
    pub samples: Vec<f32>,
}

/// The result of `Captured::speech_check`, with the numbers behind it for the log.
pub struct SpeechCheck {
    pub speech: bool,
    pub speech_seconds: f32, // time above the threshold
    pub noise: f32,          // background noise level (RMS of a 30 ms frame)
    pub threshold: f32,
    pub loudest: f32,        // loudest 30 ms frame
}

impl Captured {
    pub fn seconds(&self) -> f32 {
        self.samples.len() as f32 / TARGET_RATE as f32
    }

    /// A simple voice check: does the recording hold enough loud-enough sound, well
    /// above its own background noise, to be speech? Room noise, breathing and the
    /// click of the shortcut key don't count. Gemini tends to invent a transcript for
    /// silence, so silent recordings are never sent.
    pub fn speech_check(&self) -> SpeechCheck {
        const FRAME: usize = (TARGET_RATE as usize) * 30 / 1000; // 30 ms
        /// Total time above the threshold needed to count as speech.
        const MIN_SPEECH_SECONDS: f32 = 0.3;
        /// Quietest frame level that can be speech, whatever the noise floor.
        const MIN_LEVEL: f32 = 0.006;
        /// Highest threshold, so speech without pauses (where the "noise" is the voice
        /// itself) still passes.
        const MAX_THRESHOLD: f32 = 0.015;

        let levels: Vec<f32> = self
            .samples
            .chunks(FRAME)
            .filter(|c| c.len() == FRAME)
            .map(|c| (c.iter().map(|s| s * s).sum::<f32>() / FRAME as f32).sqrt())
            .collect();
        if levels.is_empty() {
            return SpeechCheck { speech: false, speech_seconds: 0.0, noise: 0.0, threshold: MIN_LEVEL, loudest: 0.0 };
        }
        let mut sorted = levels.clone();
        sorted.sort_by(|a, b| a.total_cmp(b));
        // The quietest tenth of the recording is taken as background noise.
        let noise = sorted[sorted.len() / 10];
        let loudest = sorted[sorted.len() - 1];
        let threshold = (noise * 3.0).clamp(MIN_LEVEL, MAX_THRESHOLD);
        let above = levels.iter().filter(|l| **l > threshold).count();
        let speech_seconds = above as f32 * FRAME as f32 / TARGET_RATE as f32;
        SpeechCheck { speech: speech_seconds >= MIN_SPEECH_SECONDS, speech_seconds, noise, threshold, loudest }
    }
}

pub struct Recorder {
    stop_tx: Sender<()>,
    handle: JoinHandle<Result<Captured, String>>,
}

pub fn list_microphones() -> Vec<String> {
    cpal::default_host()
        .input_devices()
        .map(|devices| devices.filter_map(|d| d.name().ok()).collect())
        .unwrap_or_default()
}

fn pick_device(name: &str) -> Option<cpal::Device> {
    let host = cpal::default_host();
    if !name.is_empty() {
        if let Ok(mut devices) = host.input_devices() {
            if let Some(d) = devices.find(|d| d.name().map(|n| n == name).unwrap_or(false)) {
                return Some(d);
            }
        }
    }
    host.default_input_device()
}

fn build_stream<T: cpal::SizedSample + Send + 'static>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    buffer: Arc<Mutex<Vec<f32>>>,
    level: Arc<AtomicU32>,
    convert: fn(T) -> f32,
) -> Result<cpal::Stream, String> {
    let channels = config.channels.max(1) as usize;
    device
        .build_input_stream(
            config,
            move |data: &[T], _| {
                let mut peak = 0.0f32;
                let mut buf = buffer.lock().unwrap();
                for frame in data.chunks(channels) {
                    let s = frame.iter().map(|s| convert(*s)).sum::<f32>() / frame.len() as f32;
                    peak = peak.max(s.abs());
                    buf.push(s);
                }
                let prev = f32::from_bits(level.load(Ordering::Relaxed));
                if peak > prev {
                    level.store(peak.to_bits(), Ordering::Relaxed);
                }
            },
            |e| eprintln!("Audio stream error: {e}"),
            None,
        )
        .map_err(|e| format!("Could not open the microphone: {e}"))
}

impl Recorder {
    pub fn start(app: AppHandle, microphone: String) -> Result<Self, String> {
        let (stop_tx, stop_rx) = channel::<()>();
        let (ready_tx, ready_rx) = channel::<Result<(), String>>();

        let handle = std::thread::spawn(move || -> Result<Captured, String> {
            let buffer = Arc::new(Mutex::new(Vec::<f32>::new()));
            let level = Arc::new(AtomicU32::new(0));

            let opened = (|| -> Result<(cpal::Stream, u32), String> {
                let device = pick_device(&microphone).ok_or("No microphone found")?;
                let supported = device
                    .default_input_config()
                    .map_err(|e| format!("Could not read the microphone format: {e}"))?;
                let config: cpal::StreamConfig = supported.config();
                let rate = config.sample_rate.0;
                let (b, l) = (buffer.clone(), level.clone());
                let stream = match supported.sample_format() {
                    cpal::SampleFormat::F32 => build_stream::<f32>(&device, &config, b, l, |s| s),
                    cpal::SampleFormat::I16 => {
                        build_stream::<i16>(&device, &config, b, l, |s| s as f32 / 32768.0)
                    }
                    cpal::SampleFormat::U16 => build_stream::<u16>(&device, &config, b, l, |s| {
                        (s as f32 - 32768.0) / 32768.0
                    }),
                    cpal::SampleFormat::I32 => build_stream::<i32>(&device, &config, b, l, |s| {
                        s as f32 / 2_147_483_648.0
                    }),
                    other => Err(format!("Unsupported microphone sample format: {other:?}")),
                }?;
                stream
                    .play()
                    .map_err(|e| format!("Could not start the microphone: {e}"))?;
                Ok((stream, rate))
            })();

            let (stream, rate) = match opened {
                Ok(v) => {
                    let _ = ready_tx.send(Ok(()));
                    v
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e.clone()));
                    return Err(e);
                }
            };

            loop {
                match stop_rx.recv_timeout(Duration::from_millis(40)) {
                    Err(RecvTimeoutError::Timeout) => {
                        let peak = f32::from_bits(level.swap(0, Ordering::Relaxed));
                        let _ = app.emit_to("overlay", "level", peak);
                    }
                    _ => break,
                }
            }
            drop(stream);

            let raw = std::mem::take(&mut *buffer.lock().unwrap());
            Ok(Captured {
                samples: resample(&raw, rate, TARGET_RATE),
            })
        });

        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self { stop_tx, handle }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("The microphone thread stopped unexpectedly".into()),
        }
    }

    pub fn stop(self) -> Result<Captured, String> {
        let _ = self.stop_tx.send(());
        self.handle
            .join()
            .map_err(|_| "The microphone thread crashed".to_string())?
    }
}

fn resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || input.is_empty() {
        return input.to_vec();
    }
    let ratio = from as f64 / to as f64;
    let out_len = (input.len() as f64 / ratio) as usize;
    (0..out_len)
        .map(|i| {
            // Average the source samples that fall into this output sample
            // (a cheap low-pass filter when downsampling).
            let start = i as f64 * ratio;
            let end = ((i + 1) as f64 * ratio).min(input.len() as f64);
            let (a, b) = (start as usize, (end.ceil() as usize).max(start as usize + 1));
            let slice = &input[a..b.min(input.len())];
            slice.iter().sum::<f32>() / slice.len().max(1) as f32
        })
        .collect()
}

/// Encodes mono samples as a 16-bit PCM WAV file.
pub fn to_wav(samples: &[f32], rate: u32) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        let v = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

//! Microphone and speaker. On Linux through ALSA: PipeWire and PulseAudio plug themselves in there.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use cpal::Stream;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
#[cfg(target_os = "linux")]
use cpal::{BufferSize, StreamConfig};
use msgr_core::media::{MAX_SAMPLES, VOICE_FRAME, VOICE_RATE};
use tokio::sync::mpsc;
use zeroize::Zeroizing;

use crate::wave::loudness;

#[cfg(target_os = "linux")]
const CONFIG: StreamConfig =
    StreamConfig { channels: 1, sample_rate: VOICE_RATE, buffer_size: BufferSize::Default };

/// The last twentieth of a second, in samples.
const MOMENT: usize = VOICE_RATE as usize / 20;

/// No device, no access to it or no needed sample rate.
#[derive(Debug)]
pub struct NoAudio;

impl From<cpal::Error> for NoAudio {
    fn from(_: cpal::Error) -> Self {
        Self
    }
}

/// After these the sound goes on by itself.
fn fatal(e: &cpal::Error) -> bool {
    use cpal::ErrorKind::{DeviceChanged, RealtimeDenied, Xrun};
    !matches!(e.kind(), DeviceChanged | RealtimeDenied | Xrun)
}

/// Changes the rate of one channel by a windowed sinc: what the lower rate cannot carry is cut off and does not come back
/// as a whistle.
#[cfg(any(not(target_os = "linux"), test))]
struct Rate {
    /// The last samples that came in, as many as one that goes out needs.
    line: Zeroizing<Vec<f32>>,
    /// How far after the middle of `line` the next one that goes out is, and from one to the next.
    at: f64,
    step: f64,
    /// The highest tone that passes, 1.0 is half of the rate that comes in.
    cut: f64,
}

#[cfg(any(not(target_os = "linux"), test))]
impl Rate {
    /// So many zeros of the sinc on each side.
    const REACH: f64 = 12.0;

    fn new(from: u32, to: u32) -> Self {
        let (from, to) = (f64::from(from.max(1)), f64::from(to.max(1)));
        let cut = (to / from).min(1.0) * 0.9;
        let half = (Self::REACH / cut).ceil() as usize;
        Self { line: vec![0.0; 2 * half + 2].into(), at: 0.0, step: from / to, cut }
    }

    fn push(&mut self, sample: f32) {
        self.line.rotate_left(1);
        if let Some(last) = self.line.last_mut() {
            *last = sample;
        }
        self.at -= 1.0;
    }

    /// `None` until more has come in.
    fn pull(&mut self) -> Option<f32> {
        if self.at >= 1.0 {
            return None;
        }
        let place = (self.line.len() / 2 - 1) as f64 + self.at.max(0.0);
        self.at += self.step;
        let weight = |i: usize| {
            let x = (i as f64 - place) * self.cut;
            if x.abs() >= Self::REACH {
                return 0.0;
            }
            let turn = std::f64::consts::PI * x;
            let sinc = if x.abs() < 1e-9 { 1.0 } else { turn.sin() / turn };
            self.cut * sinc * (0.5 + 0.5 * (turn / Self::REACH).cos())
        };
        Some(self.line.iter().enumerate().map(|(i, s)| f64::from(*s) * weight(i)).sum::<f64>()
            as f32)
    }
}

/// Makes one channel at our rate of what a microphone gives.
#[cfg(any(not(target_os = "linux"), test))]
fn down(rate: &mut Rate, channels: usize, data: &[f32], mut out: impl FnMut(i16)) {
    for frame in data.chunks_exact(channels.max(1)) {
        rate.push(frame.iter().sum::<f32>() / frame.len() as f32);
        while let Some(sample) = rate.pull() {
            out((sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16);
        }
    }
}

/// Gives a speaker our one channel at its own rate and in all of its channels.
#[cfg(any(not(target_os = "linux"), test))]
fn up(rate: &mut Rate, channels: usize, out: &mut [f32], mut next: impl FnMut() -> i16) {
    for frame in out.chunks_mut(channels.max(1)) {
        let sample = loop {
            match rate.pull() {
                Some(sample) => break sample,
                None => rate.push(f32::from(next()) / 32768.0),
            }
        };
        frame.fill(sample);
    }
}

/// What has been recorded so far.
pub type Samples = Arc<Mutex<Zeroizing<Vec<i16>>>>;

pub struct Recorder {
    /// `None` once stopped: the recording waits to be sent or discarded.
    stream: Option<Stream>,
    pub samples: Samples,
    broken: Arc<AtomicBool>,
}

impl Recorder {
    pub fn start() -> Result<Self, NoAudio> {
        let device = cpal::default_host().default_input_device().ok_or(NoAudio)?;
        // Room for the whole recording at once: a growing buffer would leave unwiped copies in memory.
        let samples = Arc::new(Mutex::new(Zeroizing::new(Vec::with_capacity(MAX_SAMPLES))));
        let broken = Arc::new(AtomicBool::new(false));
        let (sink, failed) = (samples.clone(), broken.clone());
        let trouble = move |e| _ = failed.fetch_or(fatal(&e), Ordering::Relaxed);
        #[cfg(target_os = "linux")]
        let stream = device.build_input_stream(
            CONFIG,
            move |data: &[i16], _| {
                if let Ok(mut s) = sink.lock() {
                    let room = MAX_SAMPLES.saturating_sub(s.len());
                    s.extend(data.iter().take(room));
                }
            },
            trouble,
            None,
        )?;
        // The others give a microphone and a speaker only as they are.
        // shortcut: 32-bit floats only, both systems mix in them; add the rest when a device refuses.
        #[cfg(not(target_os = "linux"))]
        let stream = {
            let own = device.default_input_config()?.config();
            let (mut rate, channels) =
                (Rate::new(own.sample_rate, VOICE_RATE), usize::from(own.channels));
            let hear = move |data: &[f32], _: &_| {
                if let Ok(mut s) = sink.lock() {
                    down(&mut rate, channels, data, |sample| {
                        if s.len() < MAX_SAMPLES {
                            s.push(sample);
                        }
                    });
                }
            };
            device.build_input_stream(own, hear, trouble, None)?
        };
        stream.play()?;
        Ok(Self { stream: Some(stream), samples, broken })
    }

    /// `true` if the microphone has just stopped by itself. What it has heard stays.
    pub fn failed(&mut self) -> bool {
        self.broken.load(Ordering::Relaxed) && self.stop()
    }

    /// `false` if it was stopped already.
    pub fn stop(&mut self) -> bool {
        self.stream.take().is_some()
    }

    /// Whether it still listens. Stopped or full, it only waits for the person.
    pub fn live(&self) -> bool {
        self.stream.is_some() && !self.full()
    }

    fn len(&self) -> usize {
        self.samples.lock().map_or(0, |s| s.len())
    }

    pub fn ms(&self) -> u32 {
        u32::try_from(self.len() / (VOICE_RATE as usize / 1000)).unwrap_or(u32::MAX)
    }

    pub fn full(&self) -> bool {
        self.len() >= MAX_SAMPLES
    }

    /// What has been recorded, to be looked at.
    pub fn look<T>(&self, look: impl FnOnce(&[i16]) -> T) -> T {
        look(&self.samples.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// How loud it is now.
    pub fn level(&self) -> f32 {
        self.look(|all| loudness(all.get(all.len().saturating_sub(MOMENT)..).unwrap_or_default()))
    }

    /// Shorter than three frames: an accidental press.
    pub fn short(&self) -> bool {
        self.len() < 3 * VOICE_FRAME
    }
}

/// Sounds for as long as it exists.
pub struct Player {
    _stream: Stream,
    voice: Arc<OnceLock<Zeroizing<Vec<i16>>>>,
    /// The next sample of it to sound.
    at: Arc<AtomicUsize>,
    /// The sound will not go on.
    pub broken: Arc<AtomicBool>,
}

impl Player {
    /// Silent until it is given a voice: then it is known already that there is something to sound with. The second value
    /// tells that the voice has ended or cannot go on.
    pub fn start() -> Result<(Self, mpsc::Receiver<()>), NoAudio> {
        let device = cpal::default_host().default_output_device().ok_or(NoAudio)?;
        let voice = Arc::new(OnceLock::<Zeroizing<Vec<i16>>>::new());
        let (done, finished) = mpsc::channel(1);
        let broken = Arc::new(AtomicBool::new(false));
        let at = Arc::new(AtomicUsize::new(0));
        let (failed, ended, source, place) =
            (broken.clone(), done.clone(), voice.clone(), at.clone());
        let mut next = move || {
            let Some(samples) = source.get() else { return 0 };
            let at = place.fetch_add(1, Ordering::Relaxed);
            // A third of a second of silence: otherwise the device closes before the end has been heard.
            if at >= samples.len() + VOICE_RATE as usize / 3 {
                let _ = done.try_send(());
            }
            samples.get(at).copied().unwrap_or(0)
        };
        let trouble = move |e| {
            if fatal(&e) {
                failed.store(true, Ordering::Relaxed);
                let _ = ended.try_send(());
            }
        };
        #[cfg(target_os = "linux")]
        let stream = device.build_output_stream(
            CONFIG,
            move |out: &mut [i16], _| out.fill_with(&mut next),
            trouble,
            None,
        )?;
        #[cfg(not(target_os = "linux"))]
        let stream = {
            let own = device.default_output_config()?.config();
            let (mut rate, channels) =
                (Rate::new(VOICE_RATE, own.sample_rate), usize::from(own.channels));
            let sound = move |out: &mut [f32], _: &_| up(&mut rate, channels, out, &mut next);
            device.build_output_stream(own, sound, trouble, None)?
        };
        stream.play()?;
        Ok((Self { _stream: stream, voice, at, broken }, finished))
    }

    /// Once for a player. It sounds from there at once, and not from the beginning first.
    pub fn say(&self, samples: Zeroizing<Vec<i16>>, from: f64) {
        self.at.store(place(samples.len(), from), Ordering::Relaxed);
        let _ = self.voice.set(samples);
    }

    fn len(&self) -> usize {
        self.voice.get().map_or(0, |samples| samples.len())
    }

    /// How much of it has sounded, from 0 to 1.
    pub fn heard(&self) -> f64 {
        (self.at.load(Ordering::Relaxed) as f64 / self.len().max(1) as f64).min(1.0)
    }

    pub fn go_to(&self, part: f64) {
        self.at.store(place(self.len(), part), Ordering::Relaxed);
    }
}

fn place(len: usize, part: f64) -> usize {
    (len as f64 * part.clamp(0.0, 1.0)) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tone of so many hertz and half of the full strength, a second of it.
    fn tone(hertz: f32, rate: u32) -> Vec<f32> {
        let at = |i| i as f32 / rate as f32 * hertz * std::f32::consts::TAU;
        (0..rate).map(|i| at(i).sin() / 2.0).collect()
    }

    fn heard(hertz: f32, channels: usize, rate: u32) -> Vec<i16> {
        // Every channel has a part of its own, and only their mean is the tone.
        let part = |c: usize| if c % 2 == 0 { 0.25 } else { -0.25 };
        let odd = if channels % 2 == 1 { 0.25 / channels as f32 } else { 0.0 };
        let all: Vec<f32> = tone(hertz, rate)
            .into_iter()
            .flat_map(|s| (0..channels).map(move |c| s + part(c) - odd))
            .collect();
        let (mut ours, mut got) = (Rate::new(rate, VOICE_RATE), Vec::new());
        // In uneven pieces, as devices do.
        all.chunks(channels * 441)
            .for_each(|piece| down(&mut ours, channels, piece, |s| got.push(s)));
        got
    }

    /// The strength of one tone in a sound, 1.0 is the full one.
    fn strength(sound: &[i16], hertz: f32) -> f32 {
        let turn = |i: usize| i as f32 / VOICE_RATE as f32 * hertz * std::f32::consts::TAU;
        let sum = |wave: fn(f32) -> f32| {
            sound.iter().enumerate().map(|(i, s)| f32::from(*s) * wave(turn(i))).sum::<f32>()
        };
        sum(f32::sin).hypot(sum(f32::cos)) * 2.0 / sound.len() as f32 / f32::from(i16::MAX)
    }

    #[test]
    fn any_microphone_becomes_ours() {
        for (channels, rate) in
            [(2, 48_000), (1, 44_100), (1, 16_000), (6, 96_000), (1, 8_000), (1, 24_000)]
        {
            let got = heard(200.0, channels, rate);
            assert!(got.len().abs_diff(VOICE_RATE as usize) <= 2, "{rate}: {}", got.len());
            let kept = strength(&got, 200.0);
            assert!((0.49..0.51).contains(&kept), "{rate}: {kept}");
        }
        // What fits stays, what does not fit is not heard at another height.
        let fits = heard(6000.0, 1, 24_000);
        assert!(strength(&fits, 6000.0) > 0.45 && strength(&fits, 2000.0) < 0.001);
        for (hertz, rate, false_one) in [(12_000.0, 48_000, 4000.0), (9000.0, 44_100, 7000.0)] {
            assert!(strength(&heard(hertz, 2, rate), false_one) < 0.005, "{hertz}");
        }
        // Louder than possible does not turn over.
        let mut got = Vec::new();
        down(&mut Rate::new(16_000, VOICE_RATE), 1, &[3.0; 200], |s| got.push(s));
        assert_eq!(got.last(), Some(&i16::MAX));
    }

    #[test]
    fn any_speaker_gets_all_of_the_voice() {
        for (channels, rate) in [(2, 48_000), (1, 44_100), (8, 192_000), (2, 16_000)] {
            let voice: Vec<i16> =
                tone(300.0, VOICE_RATE).iter().map(|s| (s * 32767.0) as i16).collect();
            let (mut theirs, mut voice) = (Rate::new(VOICE_RATE, rate), voice.into_iter());
            let mut out = vec![0.0; rate as usize * channels];
            for piece in out.chunks_mut(channels * 512) {
                up(&mut theirs, channels, piece, || voice.next().unwrap_or(0));
            }
            assert!(out.chunks(channels).all(|frame| frame.iter().all(|s| *s == frame[0])));
            let one: Vec<f32> = out.iter().step_by(channels).copied().collect();
            let loudest = one.iter().fold(0.0_f32, |most, s| most.max(s.abs()));
            assert!((0.49..0.51).contains(&loudest), "{rate}: {loudest}");
            let turns = one.windows(2).filter(|w| w[0] < 0.25 && w[1] >= 0.25).count();
            assert!(turns.abs_diff(300) <= 1 && voice.len() < 32, "{rate}: {turns}");
        }
    }
}

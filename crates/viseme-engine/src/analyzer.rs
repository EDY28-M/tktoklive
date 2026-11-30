//! Offline (per-utterance) speech -> ARKit lip-sync analyzer.
//!
//! Deepgram returns the whole utterance before playback starts, so the analysis may look ahead:
//! lips lead the audio by `lead_frames`, and lip closures are detected as energy dips that have
//! speech on both sides.
//!
//! Per 60 FPS frame (30 ms Hann window):
//! * loudness, normalised to the utterance's own 95th percentile (TTS levels vary by voice),
//! * first-difference energy ratio, a cheap spectral-tilt measure (sibilants and fricatives are high),
//! * F1/F2 from an LPC envelope (order 14 on a 2x decimated signal), soft-classified against
//!   Spanish vowel prototypes /a e i o u/.
//!
//! Each class has an ARKit target pose; targets are blended by class probability, shifted earlier
//! by the lip lead, then smoothed per channel with separate attack and release times.

use serde::de::Deserializer;
use serde::ser::{SerializeMap, SerializeStruct, Serializer};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::f32::consts::PI;

/// ARKit blendshapes this analyzer drives, in channel order.
pub const CHANNELS: [&str; 19] = [
    "jawOpen",
    "mouthClose",
    "mouthFunnel",
    "mouthPucker",
    "mouthPressLeft",
    "mouthPressRight",
    "mouthStretchLeft",
    "mouthStretchRight",
    "mouthSmileLeft",
    "mouthSmileRight",
    "mouthLowerDownLeft",
    "mouthLowerDownRight",
    "mouthUpperUpLeft",
    "mouthUpperUpRight",
    "mouthRollLower",
    "mouthRollUpper",
    "browInnerUp",
    "browOuterUpLeft",
    "browOuterUpRight",
];
pub const CHANNEL_COUNT: usize = CHANNELS.len();

const JAW: usize = 0;
const FUNNEL: usize = 2;
const PUCKER: usize = 3;
const PRESS_L: usize = 4;
const PRESS_R: usize = 5;
const STRETCH_L: usize = 6;
const STRETCH_R: usize = 7;
const SMILE_L: usize = 8;
const SMILE_R: usize = 9;
const LOWER_L: usize = 10;
const LOWER_R: usize = 11;
const UPPER_L: usize = 12;
const UPPER_R: usize = 13;
const ROLL_LO: usize = 14;
const ROLL_UP: usize = 15;
const BROW_IN: usize = 16;
const BROW_OUT_L: usize = 17;
const BROW_OUT_R: usize = 18;

/// One 60 FPS frame of ARKit weights. Serialised sparsely as `{"t": ms, "w": {"jawOpen": 0.42, ...}}`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArkitFrame {
    pub t_ms: u32,
    pub weights: [f32; CHANNEL_COUNT],
}

impl ArkitFrame {
    pub fn get(&self, name: &str) -> f32 {
        CHANNELS
            .iter()
            .position(|c| *c == name)
            .map_or(0.0, |i| self.weights[i])
    }
}

struct SparseWeights<'a>(&'a [f32; CHANNEL_COUNT]);

impl Serialize for SparseWeights<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(None)?;
        for (name, &v) in CHANNELS.iter().zip(self.0.iter()) {
            if v >= 0.005 {
                map.serialize_entry(name, &((v * 1000.0).round() / 1000.0))?;
            }
        }
        map.end()
    }
}

impl Serialize for ArkitFrame {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut st = s.serialize_struct("ArkitFrame", 2)?;
        st.serialize_field("t", &self.t_ms)?;
        st.serialize_field("w", &SparseWeights(&self.weights))?;
        st.end()
    }
}

impl<'de> Deserialize<'de> for ArkitFrame {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Raw {
            t: u32,
            #[serde(default)]
            w: BTreeMap<String, f32>,
        }
        let raw = Raw::deserialize(d)?;
        let mut weights = [0.0; CHANNEL_COUNT];
        for (name, v) in raw.w {
            if let Some(i) = CHANNELS.iter().position(|c| *c == name) {
                weights[i] = v.clamp(0.0, 1.0);
            }
        }
        Ok(Self {
            t_ms: raw.t,
            weights,
        })
    }
}

/// Spanish vowel classes plus the consonant gestures the face can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    A,
    E,
    I,
    O,
    U,
    Fricative,
    Closure,
}

/// Formant prototypes (F1, F2 in Hz) for a female Spanish voice.
const VOWELS: [(Class, f32, f32); 5] = [
    (Class::A, 800.0, 1400.0),
    (Class::E, 480.0, 2100.0),
    (Class::I, 320.0, 2650.0),
    (Class::O, 500.0, 950.0),
    (Class::U, 350.0, 800.0),
];

/// Target pose per class at full loudness: (channel, weight). Left/right pairs are symmetric.
fn pose(class: Class) -> &'static [(usize, f32)] {
    match class {
        Class::A => &[
            (JAW, 0.62),
            (LOWER_L, 0.30),
            (LOWER_R, 0.30),
            (UPPER_L, 0.10),
            (UPPER_R, 0.10),
        ],
        Class::E => &[
            (JAW, 0.34),
            (STRETCH_L, 0.35),
            (STRETCH_R, 0.35),
            (SMILE_L, 0.12),
            (SMILE_R, 0.12),
            (LOWER_L, 0.20),
            (LOWER_R, 0.20),
            (UPPER_L, 0.15),
            (UPPER_R, 0.15),
        ],
        Class::I => &[
            (JAW, 0.16),
            (STRETCH_L, 0.55),
            (STRETCH_R, 0.55),
            (SMILE_L, 0.25),
            (SMILE_R, 0.25),
            (UPPER_L, 0.10),
            (UPPER_R, 0.10),
        ],
        Class::O => &[(JAW, 0.40), (FUNNEL, 0.55), (PUCKER, 0.25)],
        Class::U => &[(JAW, 0.14), (PUCKER, 0.70), (FUNNEL, 0.35)],
        Class::Fricative => &[
            (JAW, 0.10),
            (STRETCH_L, 0.25),
            (STRETCH_R, 0.25),
            (UPPER_L, 0.22),
            (UPPER_R, 0.22),
            (ROLL_LO, 0.25),
        ],
        Class::Closure => &[
            (PRESS_L, 0.55),
            (PRESS_R, 0.55),
            (ROLL_LO, 0.10),
            (ROLL_UP, 0.10),
        ],
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Features {
    db: f32,
    hf_ratio: f32,
    f1: Option<f32>,
    f2: Option<f32>,
}

/// Converts a whole utterance of mono 16-bit PCM into 60 FPS ARKit frames.
#[derive(Debug, Clone)]
pub struct SpeechVisemeAnalyzer {
    sample_rate: u32,
    fps: u32,
    /// Frames by which the lips lead the audio (2 frames = 33 ms).
    pub lead_frames: usize,
}

impl SpeechVisemeAnalyzer {
    pub const fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate,
            fps: 60,
            lead_frames: 2,
        }
    }

    /// Little-endian `linear16` bytes, as Deepgram returns them.
    pub fn analyze_pcm_bytes(&self, pcm_le_bytes: &[u8], base_smile: f32) -> Vec<ArkitFrame> {
        let samples: Vec<i16> = pcm_le_bytes
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect();
        self.analyze(&samples, base_smile)
    }

    pub fn analyze(&self, samples: &[i16], base_smile: f32) -> Vec<ArkitFrame> {
        let sr = self.sample_rate.max(8_000) as usize;
        let hop = (sr / self.fps as usize).max(1);
        let n = samples.len().div_ceil(hop);
        if n == 0 {
            return Vec::new();
        }
        let x: Vec<f32> = samples.iter().map(|&s| s as f32 / 32768.0).collect();
        let win_len = (sr * 30 / 1000).max(hop);
        let hann: Vec<f32> = (0..win_len)
            .map(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / (win_len - 1) as f32).cos())
            .collect();

        let feats: Vec<Features> = (0..n)
            .map(|i| {
                let center = i * hop + hop / 2;
                let start = center
                    .saturating_sub(win_len / 2)
                    .min(x.len().saturating_sub(1));
                let end = (start + win_len).min(x.len());
                frame_features(&x[start..end], &hann, sr as f32)
            })
            .collect();

        let loud = normalised_loudness(&feats);
        let closure = closure_strength(&loud, &feats);
        let brows = brow_emphasis(&loud);

        // Per-frame target poses.
        let mut targets = vec![[0.0_f32; CHANNEL_COUNT]; n];
        for i in 0..n {
            let l = loud[i];
            let t = &mut targets[i];
            if l > 0.06 {
                let fric = smoothstep(0.30, 0.55, feats[i].hf_ratio);
                let probs = vowel_probabilities(feats[i].f1, feats[i].f2);
                let open = 0.35 + 0.65 * l;
                for (k, (class, _, _)) in VOWELS.iter().enumerate() {
                    add_pose(t, *class, probs[k] * open * (1.0 - fric));
                }
                add_pose(t, Class::Fricative, fric * (0.5 + 0.5 * l));
                let round = (t[PUCKER] + t[FUNNEL]).min(1.0);
                t[SMILE_L] += base_smile * 0.5 * (1.0 - round);
                t[SMILE_R] += base_smile * 0.5 * (1.0 - round);
            }
            let c = closure[i];
            if c > 0.0 {
                for v in t.iter_mut() {
                    *v *= 1.0 - c;
                }
                add_pose(t, Class::Closure, c);
            }
            t[BROW_IN] += brows[i] * 0.22;
            t[BROW_OUT_L] += brows[i] * 0.16;
            t[BROW_OUT_R] += brows[i] * 0.16;
        }

        // Lips lead the audio, then per-channel attack/release smoothing.
        let dt = 1.0 / self.fps as f32;
        let mut state = [0.0_f32; CHANNEL_COUNT];
        let mut frames = Vec::with_capacity(n);
        for i in 0..n {
            let src = (i + self.lead_frames).min(n - 1);
            let target = targets[src];
            // lips seal fast on /p b m/: everything that has to drop for the closure drops quickly
            let sealing = closure[src] > 0.3;
            for c in 0..CHANNEL_COUNT {
                let rising = target[c] > state[c];
                let tau = match (c, rising) {
                    (_, false) if sealing && c < BROW_IN => 0.018,
                    (PRESS_L | PRESS_R, true) => 0.015,
                    (BROW_IN | BROW_OUT_L | BROW_OUT_R, true) => 0.06,
                    (BROW_IN | BROW_OUT_L | BROW_OUT_R, false) => 0.25,
                    (_, true) => 0.028,
                    (_, false) => 0.055,
                };
                state[c] += (target[c] - state[c]) * (1.0 - (-dt / tau).exp());
            }
            let mut weights = [0.0; CHANNEL_COUNT];
            for c in 0..CHANNEL_COUNT {
                weights[c] = state[c].clamp(0.0, 1.0);
            }
            frames.push(ArkitFrame {
                t_ms: (i as u64 * 1000 / self.fps as u64) as u32,
                weights,
            });
        }
        frames
    }
}

fn add_pose(t: &mut [f32; CHANNEL_COUNT], class: Class, w: f32) {
    if w <= 0.0 {
        return;
    }
    for &(c, v) in pose(class) {
        t[c] += v * w;
    }
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn frame_features(seg: &[f32], hann: &[f32], sr: f32) -> Features {
    if seg.len() < 32 {
        return Features {
            db: -120.0,
            ..Default::default()
        };
    }
    let energy: f32 = seg.iter().map(|v| v * v).sum::<f32>();
    let ms = energy / seg.len() as f32;
    let db = 10.0 * (ms + 1e-12).log10();
    let diff: f32 = seg.windows(2).map(|w| (w[1] - w[0]) * (w[1] - w[0])).sum();
    let hf_ratio = if energy > 1e-9 {
        (diff / (4.0 * energy)).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let (mut f1, mut f2) = (None, None);
    if db > -60.0 {
        // pre-emphasis + window, then 2x decimation by pair averaging (formants of interest < 3.5 kHz)
        let mut prev = 0.0;
        let windowed: Vec<f32> = seg
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let e = v - 0.97 * prev;
                prev = v;
                e * hann.get(i).copied().unwrap_or(0.0)
            })
            .collect();
        let dec: Vec<f32> = windowed
            .chunks_exact(2)
            .map(|p| 0.5 * (p[0] + p[1]))
            .collect();
        let fs = sr / 2.0;
        if let Some(a) = lpc(&dec, 14) {
            let (p1, p2) = formants(&a, fs);
            f1 = p1;
            f2 = p2;
        }
    }
    Features {
        db,
        hf_ratio,
        f1,
        f2,
    }
}

/// Autocorrelation LPC via Levinson-Durbin. Returns `a[0..=order]` with `a[0] = 1`.
fn lpc(x: &[f32], order: usize) -> Option<Vec<f32>> {
    if x.len() <= order {
        return None;
    }
    let mut r = vec![0.0_f64; order + 1];
    for (k, rk) in r.iter_mut().enumerate() {
        *rk = x[k..]
            .iter()
            .zip(x)
            .map(|(a, b)| *a as f64 * *b as f64)
            .sum();
    }
    if r[0] <= 1e-12 {
        return None;
    }
    r[0] *= 1.0001; // white-noise correction keeps the recursion stable
                    // Gaussian lag window (~40 Hz at 12 kHz): smooths the envelope so it follows formants, not F0 harmonics
    for (k, rk) in r.iter_mut().enumerate().skip(1) {
        let w = 2.0 * std::f64::consts::PI * 40.0 / 12_000.0 * k as f64;
        *rk *= (-0.5 * w * w).exp();
    }
    let mut a = vec![0.0_f64; order + 1];
    a[0] = 1.0;
    let mut err = r[0];
    for i in 1..=order {
        let mut acc = r[i];
        for j in 1..i {
            acc += a[j] * r[i - j];
        }
        let k = -acc / err;
        let prev = a.clone();
        for j in 1..i {
            a[j] = prev[j] + k * prev[i - j];
        }
        a[i] = k;
        err *= 1.0 - k * k;
        if err <= 0.0 {
            return None;
        }
    }
    Some(a.into_iter().map(|v| v as f32).collect())
}

/// First two envelope peaks of `1/|A(e^jw)|` in the vowel formant ranges.
fn formants(a: &[f32], fs: f32) -> (Option<f32>, Option<f32>) {
    let freqs: Vec<f32> = (0..)
        .map(|k| 200.0 + 20.0 * k as f32)
        .take_while(|f| *f <= 3600.0 && *f < fs / 2.0)
        .collect();
    let mag: Vec<f32> = freqs
        .iter()
        .map(|&f| {
            let w = 2.0 * PI * f / fs;
            let (mut re, mut im) = (0.0_f32, 0.0_f32);
            for (k, &ak) in a.iter().enumerate() {
                re += ak * (w * k as f32).cos();
                im -= ak * (w * k as f32).sin();
            }
            1.0 / (re * re + im * im).sqrt().max(1e-9)
        })
        .collect();
    let peaks: Vec<(f32, f32)> = (1..mag.len().saturating_sub(1))
        .filter(|&i| mag[i] > mag[i - 1] && mag[i] >= mag[i + 1])
        .map(|i| (freqs[i], mag[i]))
        .collect();
    // strongest peak per range: with a high F0 the envelope also shows weak harmonic ripples
    let strongest = |lo: f32, hi: f32| {
        peaks
            .iter()
            .filter(|(f, _)| (lo..=hi).contains(f))
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
            .map(|p| p.0)
    };
    // F1 = the lowest peak in its range that is at least a third of the strongest one there
    let f1 = strongest(250.0, 1100.0).and_then(|top| {
        let top_mag = peaks.iter().find(|p| p.0 == top).map_or(0.0, |p| p.1);
        peaks
            .iter()
            .find(|(f, m)| (250.0..=1100.0).contains(f) && *m >= top_mag / 3.0)
            .map(|p| p.0)
    });
    let f2 = f1.and_then(|p1| strongest((p1 + 300.0).max(700.0), 3300.0));
    (f1, f2)
}

/// Soft vowel classification in log-formant space; a neutral mid vowel when formants are missing.
fn vowel_probabilities(f1: Option<f32>, f2: Option<f32>) -> [f32; 5] {
    let (Some(f1), Some(f2)) = (f1, f2) else {
        return [0.35, 0.35, 0.0, 0.30, 0.0];
    };
    let mut p = [0.0_f32; 5];
    for (k, (_, v1, v2)) in VOWELS.iter().enumerate() {
        let d1 = (f1.ln() - v1.ln()) / 0.22;
        let d2 = (f2.ln() - v2.ln()) / 0.18;
        p[k] = (-0.5 * (d1 * d1 + d2 * d2)).exp();
    }
    let s: f32 = p.iter().sum();
    if s < 1e-6 {
        return [0.35, 0.35, 0.0, 0.30, 0.0];
    }
    p.map(|v| v / s)
}

/// 0..1 loudness relative to the utterance's own level (95th percentile of frame dB).
fn normalised_loudness(feats: &[Features]) -> Vec<f32> {
    let mut dbs: Vec<f32> = feats.iter().map(|f| f.db).collect();
    dbs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let p95 = dbs[((dbs.len() - 1) as f32 * 0.95) as usize];
    if p95 < -55.0 {
        return vec![0.0; feats.len()];
    }
    let floor = p95 - 32.0;
    feats
        .iter()
        .map(|f| ((f.db - floor) / 27.0).clamp(0.0, 1.0))
        .collect()
}

/// Lip closure for /p b m/: a short energy dip with speech on both sides (needs look-ahead).
/// A noisy, high-frequency release right after the dip (/t/, /s/) weakens it.
fn closure_strength(loud: &[f32], feats: &[Features]) -> Vec<f32> {
    let n = loud.len();
    let span = 10; // 167 ms each side; longer pauses are pauses, not stops
    let mut out = vec![0.0; n];
    for i in 0..n {
        if loud[i] >= 0.30 {
            continue;
        }
        let left = loud[i.saturating_sub(span)..i]
            .iter()
            .copied()
            .fold(0.0_f32, f32::max);
        let right = loud[(i + 1).min(n)..(i + 1 + span).min(n)]
            .iter()
            .copied()
            .fold(0.0_f32, f32::max);
        if left < 0.45 || right < 0.45 {
            continue;
        }
        let mut c = ((0.30 - loud[i]) / 0.30).clamp(0.0, 1.0);
        if let Some(rel) = (i + 1..(i + 1 + span).min(n)).find(|&j| loud[j] >= 0.30) {
            if feats[rel].hf_ratio > 0.35 {
                c *= 0.4;
            }
        }
        out[i] = c;
    }
    out
}

/// Brow raises on stressed peaks: local loudness maxima well above the utterance mean, >= 600 ms apart.
fn brow_emphasis(loud: &[f32]) -> Vec<f32> {
    let n = loud.len();
    let smooth: Vec<f32> = (0..n)
        .map(|i| {
            let a = i.saturating_sub(5);
            let b = (i + 6).min(n);
            loud[a..b].iter().sum::<f32>() / (b - a) as f32
        })
        .collect();
    let voiced: Vec<f32> = smooth.iter().copied().filter(|v| *v > 0.1).collect();
    let mean = if voiced.is_empty() {
        1.0
    } else {
        voiced.iter().sum::<f32>() / voiced.len() as f32
    };
    let mut out = vec![0.0_f32; n];
    let mut last_peak: Option<usize> = None;
    for i in 0..n {
        let a = i.saturating_sub(15);
        let b = (i + 16).min(n);
        let is_max = smooth[a..b].iter().all(|v| *v <= smooth[i]);
        if !is_max || smooth[i] < 0.6 || smooth[i] < mean + 0.12 {
            continue;
        }
        if last_peak.is_some_and(|p| i - p < 36) {
            continue;
        }
        last_peak = Some(i);
        for (k, slot) in out
            .iter_mut()
            .enumerate()
            .skip(i.saturating_sub(5))
            .take(24)
        {
            let d = k as f32 - i as f32;
            let w = if d < 0.0 {
                1.0 + d / 5.0
            } else {
                (1.0 - d / 18.0).max(0.0)
            };
            *slot = slot.max(w.clamp(0.0, 1.0));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: u32 = 24_000;

    /// Glottal pulse train through three cascaded formant resonators.
    fn synth_vowel(f1: f32, f2: f32, ms: usize) -> Vec<f32> {
        let n = SR as usize * ms / 1000;
        let period = (SR as f32 / 210.0) as usize;
        let mut x: Vec<f32> = (0..n)
            .map(|i| if i % period == 0 { 1.0 } else { 0.0 })
            .collect();
        for (f, bw) in [(f1, 80.0), (f2, 100.0), (2900.0, 150.0)] {
            let r = (-PI * bw / SR as f32).exp();
            let th = 2.0 * PI * f / SR as f32;
            let (b1, b2) = (2.0 * r * th.cos(), -r * r);
            let (mut y1, mut y2) = (0.0, 0.0);
            for v in x.iter_mut() {
                let y = *v + b1 * y1 + b2 * y2;
                y2 = y1;
                y1 = y;
                *v = y;
            }
        }
        let peak = x.iter().fold(0.0_f32, |m, v| m.max(v.abs())).max(1e-9);
        x.iter().map(|v| v / peak * 0.5).collect()
    }

    fn pcm(x: &[f32]) -> Vec<i16> {
        x.iter().map(|v| (v * 32767.0) as i16).collect()
    }

    fn mean_weight(frames: &[ArkitFrame], name: &str, range: std::ops::Range<usize>) -> f32 {
        let len = range.len() as f32;
        frames[range].iter().map(|f| f.get(name)).sum::<f32>() / len
    }

    #[test]
    fn one_second_is_sixty_frames() {
        let a = SpeechVisemeAnalyzer::new(SR);
        let frames = a.analyze(&pcm(&synth_vowel(800.0, 1400.0, 1000)), 0.0);
        assert_eq!(frames.len(), 60);
        assert_eq!(frames[59].t_ms, 983);
    }

    #[test]
    fn silence_keeps_the_face_still() {
        let a = SpeechVisemeAnalyzer::new(SR);
        let frames = a.analyze(&vec![0_i16; 24_000], 0.3);
        assert!(frames.iter().all(|f| f.weights.iter().all(|w| *w < 0.01)));
    }

    #[test]
    fn vowels_map_to_distinct_mouth_shapes() {
        let a = SpeechVisemeAnalyzer::new(SR);
        let run = |f1, f2| a.analyze(&pcm(&synth_vowel(f1, f2, 500)), 0.0);
        let (va, vi, vu, vo) = (
            run(800.0, 1400.0),
            run(320.0, 2650.0),
            run(350.0, 800.0),
            run(500.0, 950.0),
        );
        let m = |f: &[ArkitFrame], n| mean_weight(f, n, 10..25);
        assert!(
            m(&va, "jawOpen") > m(&vi, "jawOpen") + 0.15,
            "a opens wider than i"
        );
        assert!(
            m(&va, "jawOpen") > m(&vu, "jawOpen") + 0.15,
            "a opens wider than u"
        );
        assert!(
            m(&vu, "mouthPucker") > 0.3,
            "u puckers: {}",
            m(&vu, "mouthPucker")
        );
        assert!(m(&vu, "mouthPucker") > m(&va, "mouthPucker") + 0.2);
        assert!(
            m(&vi, "mouthStretchLeft") > m(&va, "mouthStretchLeft") + 0.2,
            "i stretches"
        );
        assert!(
            m(&vo, "mouthFunnel") > m(&vi, "mouthFunnel") + 0.2,
            "o funnels"
        );
    }

    #[test]
    fn short_gap_between_vowels_closes_the_lips() {
        let a = SpeechVisemeAnalyzer::new(SR);
        let mut x = synth_vowel(800.0, 1400.0, 300);
        x.extend(std::iter::repeat_n(0.0, SR as usize * 80 / 1000));
        x.extend(synth_vowel(800.0, 1400.0, 300));
        let frames = a.analyze(&pcm(&x), 0.0);
        // gap spans frames 18..22; with a 2-frame lead the closed lips show around frame 18
        let press = (15..21)
            .map(|i| frames[i].get("mouthPressLeft"))
            .fold(0.0_f32, f32::max);
        let jaw_min = (15..21)
            .map(|i| frames[i].get("jawOpen"))
            .fold(1.0_f32, f32::min);
        assert!(press > 0.25, "press {press}");
        assert!(jaw_min < 0.2, "jaw {jaw_min}");
    }

    #[test]
    fn frames_serialise_sparsely_and_round_trip() {
        let mut weights = [0.0; CHANNEL_COUNT];
        weights[JAW] = 0.5;
        weights[PUCKER] = 0.001;
        let f = ArkitFrame { t_ms: 16, weights };
        let json = serde_json::to_string(&f).unwrap();
        assert_eq!(json, r#"{"t":16,"w":{"jawOpen":0.5}}"#);
        let back: ArkitFrame = serde_json::from_str(&json).unwrap();
        assert_eq!(back.get("jawOpen"), 0.5);
        assert_eq!(back.get("mouthPucker"), 0.0);
    }
}

//! Dev tool: run the lip-sync analyzer on a 16-bit mono WAV and write the frames as JSON.
//!   cargo run -p viseme-engine --example analyze_wav -- in.wav out.json [base_smile]
use viseme_engine::SpeechVisemeAnalyzer;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: analyze_wav <in.wav> <out.json> [base_smile]");
        std::process::exit(2);
    }
    let bytes = std::fs::read(&args[1]).expect("read wav");
    let (sample_rate, pcm) = parse_wav(&bytes).expect("16-bit mono PCM WAV expected");
    let smile: f32 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(0.0);
    let frames = SpeechVisemeAnalyzer::new(sample_rate).analyze_pcm_bytes(pcm, smile);
    std::fs::write(&args[2], serde_json::to_vec(&frames).unwrap()).expect("write json");
    eprintln!(
        "{} frames at 60 fps from {} Hz audio",
        frames.len(),
        sample_rate
    );
}

/// Minimal RIFF reader: returns (sample_rate, data bytes) for PCM 16-bit mono.
fn parse_wav(b: &[u8]) -> Option<(u32, &[u8])> {
    if b.len() < 12 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return None;
    }
    let (mut pos, mut rate, mut ok_fmt) = (12, 0, false);
    while pos + 8 <= b.len() {
        let id = &b[pos..pos + 4];
        let len = u32::from_le_bytes(b[pos + 4..pos + 8].try_into().ok()?) as usize;
        let body = b.get(pos + 8..(pos + 8 + len).min(b.len()))?;
        if id == b"fmt " && body.len() >= 16 {
            let format = u16::from_le_bytes([body[0], body[1]]);
            let channels = u16::from_le_bytes([body[2], body[3]]);
            rate = u32::from_le_bytes(body[4..8].try_into().ok()?);
            let bits = u16::from_le_bytes([body[14], body[15]]);
            ok_fmt = format == 1 && channels == 1 && bits == 16;
        } else if id == b"data" {
            return ok_fmt.then_some((rate, body));
        }
        pos += 8 + len + (len & 1);
    }
    None
}

use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use std::path::Path;

pub const MAX_SECONDS: u32 = 60;

/// Decoded sound kept as i16 (half the RAM of f32), mono or stereo interleaved.
pub struct Clip {
    pub data: Vec<i16>,
    pub channels: usize,
    pub rate: u32,
    pub truncated: bool,
}

impl Clip {
    pub fn frames(&self) -> usize {
        self.data.len() / self.channels
    }
}

pub fn decode(path: &Path) -> Result<Clip, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mut format = symphonia::default::get_probe()
        .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
        .map_err(|_| "format".to_string())?;
    let track = format.default_track(TrackType::Audio).ok_or("no_audio")?;
    let track_id = track.id;
    let params = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or("no_audio")?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(|_| "codec".to_string())?;

    let mut out: Vec<i16> = Vec::new();
    let mut scratch: Vec<f32> = Vec::new();
    let mut channels = 0usize;
    let mut rate = 0u32;
    let mut truncated = false;

    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(Error::IoError(_)) => break,
            Err(e) => return Err(e.to_string()),
        };
        if packet.track_id != track_id {
            continue;
        }
        let buf = match decoder.decode(&packet) {
            Ok(b) => b,
            Err(Error::DecodeError(_)) => continue,
            Err(_) => break,
        };
        let src_ch = buf.spec().channels().count().max(1);
        if channels == 0 {
            channels = src_ch.min(2);
            rate = buf.spec().rate();
            out.reserve((rate * MAX_SECONDS) as usize * channels);
        }
        scratch.resize(buf.samples_interleaved(), 0.0);
        buf.copy_to_slice_interleaved(&mut scratch);
        let limit = (rate * MAX_SECONDS) as usize * channels;
        for frame in scratch.chunks(src_ch) {
            for c in 0..channels {
                out.push((frame[c.min(src_ch - 1)].clamp(-1.0, 1.0) * 32767.0) as i16);
            }
        }
        if out.len() >= limit {
            out.truncate(limit);
            truncated = true;
            break;
        }
    }
    if out.is_empty() {
        return Err("no_audio".into());
    }
    out.shrink_to_fit();
    Ok(Clip { data: out, channels, rate, truncated })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(seconds: u32, rate: u32) -> Vec<u8> {
        let n = seconds * rate;
        let mut b = Vec::with_capacity(44 + n as usize * 2);
        for (tag, v) in [(b"RIFF", 36 + n * 2)] {
            b.extend_from_slice(tag);
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes()); // PCM
        b.extend_from_slice(&1u16.to_le_bytes()); // mono
        b.extend_from_slice(&rate.to_le_bytes());
        b.extend_from_slice(&(rate * 2).to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&(n * 2).to_le_bytes());
        b.resize(44 + n as usize * 2, 0);
        b
    }

    #[test]
    fn long_files_stop_at_one_minute() {
        let dir = std::env::temp_dir();
        let long = dir.join("vsd-test-long.wav");
        std::fs::write(&long, wav(75, 8000)).unwrap();
        let c = decode(&long).unwrap();
        assert!(c.truncated);
        assert_eq!(c.frames(), (MAX_SECONDS * 8000) as usize);

        let short = dir.join("vsd-test-short.wav");
        std::fs::write(&short, wav(2, 8000)).unwrap();
        let c = decode(&short).unwrap();
        assert!(!c.truncated);
        assert_eq!((c.channels, c.rate), (1, 8000));
    }
}

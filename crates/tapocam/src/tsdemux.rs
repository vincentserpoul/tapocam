//! Minimal MPEG-TS demuxer for the camera's recordings: HEVC (0x24) or
//! H.264 (0x1b) video and Tapo's private G.711 A-law audio (0x90).

use std::collections::HashMap;

use crate::media::Codec;

const PACKET: usize = 188;

#[derive(Debug, PartialEq, Eq)]
pub struct Es {
    pub codec: Codec,
    /// 90 kHz presentation time.
    pub pts: u64,
    /// Annex B for video, raw A-law for audio.
    pub data: Vec<u8>,
}

#[derive(Debug, Default)]
struct Pes {
    codec: Option<Codec>,
    buf: Vec<u8>,
}

#[derive(Debug, Default)]
pub struct Demuxer {
    rest: Vec<u8>,
    pmt_pid: Option<u16>,
    streams: HashMap<u16, Pes>,
}

fn pts(h: &[u8]) -> Option<u64> {
    let b = |i: usize| h.get(i).copied().map(u64::from);
    Some(((b(0)? >> 1) & 7) << 30 | b(1)? << 22 | (b(2)? >> 1) << 15 | b(3)? << 7 | b(4)? >> 1)
}

/// Splits a complete PES packet into its PTS and payload.
fn parse_pes(codec: Codec, pes: &[u8]) -> Option<Es> {
    if pes.get(..3)? != [0, 0, 1] {
        return None;
    }
    let flags = *pes.get(7)?;
    let header_len = usize::from(*pes.get(8)?);
    let pts = if flags & 0x80 != 0 {
        pts(pes.get(9..14)?)?
    } else {
        0
    };
    let data = pes.get(9_usize.checked_add(header_len)?..)?.to_vec();
    Some(Es { codec, pts, data })
}

impl Demuxer {
    /// Feeds bytes; returns every elementary-stream unit completed so far.
    pub fn push(&mut self, data: &[u8]) -> Vec<Es> {
        self.rest.extend_from_slice(data);
        let mut out = Vec::new();
        let mut i = 0_usize;
        while let Some(pkt) = self.rest.get(i..i.saturating_add(PACKET)) {
            if pkt.first() == Some(&0x47) {
                let pkt = pkt.to_vec();
                self.packet(&pkt, &mut out);
                i = i.saturating_add(PACKET);
            } else {
                i = i.saturating_add(1); // resync
            }
        }
        self.rest.drain(..i.min(self.rest.len()));
        out
    }

    /// Emits what is buffered (call at end of stream).
    pub fn flush(&mut self) -> Vec<Es> {
        self.streams
            .values_mut()
            .filter_map(|p| {
                p.codec
                    .and_then(|c| parse_pes(c, &std::mem::take(&mut p.buf)))
            })
            .collect()
    }

    fn packet(&mut self, p: &[u8], out: &mut Vec<Es>) {
        let (Some(&b1), Some(&b2), Some(&b3)) = (p.get(1), p.get(2), p.get(3)) else {
            return;
        };
        let pid = u16::from(b1 & 0x1f) << 8 | u16::from(b2);
        let pusi = b1 & 0x40 != 0;
        let afc = (b3 >> 4) & 3;
        if afc & 1 == 0 {
            return;
        }
        let start = if afc & 2 != 0 {
            5_usize.saturating_add(usize::from(*p.get(4).unwrap_or(&0)))
        } else {
            4
        };
        let Some(payload) = p.get(start..) else {
            return;
        };
        if pid == 0 && pusi {
            self.pat(payload);
        } else if Some(pid) == self.pmt_pid && pusi {
            self.pmt(payload);
        } else if let Some(s) = self.streams.get_mut(&pid) {
            if pusi && !s.buf.is_empty() {
                if let Some(es) = s.codec.and_then(|c| parse_pes(c, &s.buf)) {
                    out.push(es);
                }
                s.buf.clear();
            }
            if pusi || !s.buf.is_empty() {
                s.buf.extend_from_slice(payload);
            }
        }
    }

    /// Skips the pointer field of a PSI section.
    fn section(payload: &[u8]) -> Option<&[u8]> {
        payload.get(usize::from(*payload.first()?).checked_add(1)?..)
    }

    fn pat(&mut self, payload: &[u8]) {
        let Some(t) = Self::section(payload) else {
            return;
        };
        // First program entry after the 8-byte header.
        if let (Some(&hi), Some(&lo)) = (t.get(10), t.get(11)) {
            self.pmt_pid = Some(u16::from(hi & 0x1f) << 8 | u16::from(lo));
        }
    }

    fn pmt(&mut self, payload: &[u8]) {
        let Some(t) = Self::section(payload) else {
            return;
        };
        let len = |i: usize| {
            let (hi, lo) = (t.get(i)?, t.get(i.saturating_add(1))?);
            Some(usize::from(hi & 0x0f) << 8 | usize::from(*lo))
        };
        let (Some(section_len), Some(info_len)) = (len(1), len(10)) else {
            return;
        };
        let end = section_len.saturating_add(3).saturating_sub(4).min(t.len());
        let mut j = 12_usize.saturating_add(info_len);
        while j.saturating_add(5) <= end {
            let (Some(&st), Some(&hi), Some(&lo)) = (t.get(j), t.get(j + 1), t.get(j + 2)) else {
                break;
            };
            let pid = u16::from(hi & 0x1f) << 8 | u16::from(lo);
            let codec = match st {
                0x24 => Some(Codec::H265),
                0x1b => Some(Codec::H264),
                0x90 => Some(Codec::Pcma),
                _ => None,
            };
            self.streams.entry(pid).or_default().codec = codec;
            j = j
                .saturating_add(5)
                .saturating_add(len(j + 3).unwrap_or_default());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(pid: u16, pusi: bool, payload: &[u8]) -> Vec<u8> {
        let mut p = vec![
            0x47,
            (if pusi { 0x40 } else { 0 }) | u8::try_from(pid >> 8).unwrap(),
            u8::try_from(pid & 0xff).unwrap(),
            0x10,
        ];
        p.extend_from_slice(payload);
        p.resize(188, 0xff);
        p
    }

    #[test]
    fn demuxes_pes_with_pts() {
        let pat = [0, 0, 0xb0, 13, 0, 1, 0xc1, 0, 0, 0, 1, 0xe0, 18, 0, 0, 0, 0];
        let pmt = [
            0, 2, 0xb0, 18, 0, 1, 0xc1, 0, 0, 0xe0, 68, 0xf0, 0, 0x24, 0xe0, 68, 0xf0, 0, 0, 0, 0,
            0,
        ];
        // PES: PTS = 90000 (1 s).
        let pes_head = [
            0, 0, 1, 0xe0, 0, 0, 0x80, 0x80, 5, 0x21, 0x00, 0x05, 0xbf, 0x21,
        ];
        let mut first = pes_head.to_vec();
        first.extend_from_slice(&[0, 0, 0, 1, 0x26]);
        let mut d = Demuxer::default();
        let mut stream = ts(0, true, &pat);
        stream.extend(ts(18, true, &pmt));
        stream.extend(ts(68, true, &first));
        stream.extend(ts(68, true, &pes_head)); // next PES completes the first
        let out = d.push(&stream);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].codec, Codec::H265);
        assert_eq!(out[0].pts, 90_000);
        assert!(out[0].data.starts_with(&[0, 0, 0, 1, 0x26]));
    }
}

#[cfg(test)]
mod sample {
    use super::*;

    /// Runs on a real recording when `TAPOCAM_TS_SAMPLE` points at one.
    #[test]
    fn real_recording() {
        let Ok(path) = std::env::var("TAPOCAM_TS_SAMPLE") else {
            return;
        };
        let data = std::fs::read(path).unwrap();
        let mut d = Demuxer::default();
        let mut es: Vec<Es> = data.chunks(4096).flat_map(|c| d.push(c)).collect();
        es.extend(d.flush());
        let video: Vec<&Es> = es.iter().filter(|e| e.codec == Codec::H265).collect();
        let audio = es.iter().filter(|e| e.codec == Codec::Pcma).count();
        let keys = video
            .iter()
            .filter(|e| crate::playback::tests::key(&e.data))
            .count();
        let span = video.last().unwrap().pts - video.first().unwrap().pts;
        println!(
            "video {} audio {audio} keyframes {keys} span {} s",
            video.len(),
            span / 90_000
        );
        assert!(video.windows(2).all(|w| w[1].pts >= w[0].pts));
    }
}

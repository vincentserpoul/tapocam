//! Wraps G.711 A-law frames into the MPEG-TS the camera's speaker accepts:
//! one program, Tapo's private audio stream type 0x90, PCR on the audio PID.

const PMT_PID: u16 = 0x1000;
const AUDIO_PID: u16 = 0x0101;
const PACKET: usize = 188;

/// MPEG-2 CRC-32 (poly 0x04C11DB7, no reflection), as PSI sections need.
pub fn crc32_mpeg(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffff_u32;
    for &b in data {
        crc ^= u32::from(b) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 != 0 {
                (crc << 1) ^ 0x04c1_1db7
            } else {
                crc << 1
            };
        }
    }
    crc
}

#[derive(Debug, Default)]
pub struct TsMux {
    cc: [u8; 3],
    /// Samples sent so far (8 kHz).
    samples: u64,
}

const fn pid_bytes(pid: u16) -> [u8; 2] {
    pid.to_be_bytes()
}

impl TsMux {
    fn psi(&mut self, which: usize, pid: u16, section: &[u8], out: &mut Vec<u8>) {
        let mut sec = section.to_vec();
        sec.extend_from_slice(&crc32_mpeg(section).to_be_bytes());
        let [hi, lo] = pid_bytes(pid);
        let cc = self.next_cc(which);
        let mut p = vec![0x47, 0x40 | hi, lo, 0x10 | cc, 0];
        p.extend_from_slice(&sec);
        p.resize(PACKET, 0xff);
        out.extend_from_slice(&p);
    }

    fn next_cc(&mut self, which: usize) -> u8 {
        let Some(c) = self.cc.get_mut(which) else {
            return 0;
        };
        let v = *c;
        *c = (v + 1) & 0x0f;
        v
    }

    /// One TS burst (PAT, PMT, then the PES) for a chunk of A-law samples.
    pub fn mux(&mut self, alaw: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(PACKET * 4);
        let [ph, pl] = pid_bytes(PMT_PID);
        let pat = [
            0x00,
            0xb0,
            13,
            0x00,
            0x01,
            0xc1,
            0x00,
            0x00,
            0x00,
            0x01,
            0xe0 | ph,
            pl,
        ];
        self.psi(0, 0, &pat, &mut out);
        let [ah, al] = pid_bytes(AUDIO_PID);
        let pmt = [
            0x02,
            0xb0,
            18,
            0x00,
            0x01,
            0xc1,
            0x00,
            0x00,
            0xe0 | ah,
            al,
            0xf0,
            0x00,
            0x90,
            0xe0 | ah,
            al,
            0xf0,
            0x00,
        ];
        self.psi(1, PMT_PID, &pmt, &mut out);

        let pts = self.samples.saturating_mul(45) / 4; // 90 kHz from 8 kHz
        self.samples = self.samples.saturating_add(alaw.len() as u64);
        let mut pes = vec![0, 0, 1, 0xc0];
        let pes_len = u16::try_from(alaw.len().saturating_add(8)).unwrap_or(u16::MAX);
        pes.extend_from_slice(&pes_len.to_be_bytes());
        pes.extend_from_slice(&[0x80, 0x80, 5]);
        pes.extend_from_slice(&encode_pts(pts));
        pes.extend_from_slice(alaw);

        let mut first = true;
        for chunk in pes_chunks(&pes) {
            let cc = self.next_cc(2);
            let mut p = vec![0x47, if first { 0x40 } else { 0 } | ah, al];
            // Adaptation field: PCR on the first packet, stuffing on the last.
            let pcr_len = if first { 8 } else { 0 };
            let room = PACKET - 4 - chunk.len();
            if room == 0 && pcr_len == 0 {
                p.push(0x10 | cc);
            } else {
                p.push(0x30 | cc);
                let af_len = room.saturating_sub(1);
                p.push(u8::try_from(af_len).unwrap_or(0));
                if af_len > 0 {
                    p.push(if first { 0x10 } else { 0 });
                    if first {
                        p.extend_from_slice(&encode_pcr(pts));
                    }
                    p.resize(5 + af_len, 0xff);
                }
            }
            p.extend_from_slice(chunk);
            out.extend_from_slice(&p);
            first = false;
        }
        out
    }
}

/// Splits a PES so the first packet leaves room for an 8-byte PCR field.
fn pes_chunks(pes: &[u8]) -> Vec<&[u8]> {
    let mut v = Vec::new();
    let first = pes.len().min(PACKET - 4 - 8);
    let (head, mut rest) = pes.split_at(first);
    v.push(head);
    while !rest.is_empty() {
        let (a, b) = rest.split_at(rest.len().min(PACKET - 4));
        v.push(a);
        rest = b;
    }
    v
}

fn encode_pts(pts: u64) -> [u8; 5] {
    let b = |shift: u32, mask: u64| u8::try_from((pts >> shift) & mask).unwrap_or(0);
    [
        0x21 | (b(29, 0x0e)),
        b(22, 0xff),
        b(14, 0xfe) | 1,
        b(7, 0xff),
        (b(0, 0x7f) << 1) | 1,
    ]
}

fn encode_pcr(base: u64) -> [u8; 6] {
    let b = |shift: u32| u8::try_from((base >> shift) & 0xff).unwrap_or(0);
    [
        b(25),
        b(17),
        b(9),
        b(1),
        (u8::try_from(base & 1).unwrap_or(0) << 7) | 0x7e,
        0,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::Codec;
    use crate::tsdemux::Demuxer;

    #[test]
    fn crc_known_value() {
        // PAT of a typical single-program stream (CRC from ffmpeg output).
        assert_eq!(crc32_mpeg(b"123456789"), 0x0376_e6e7);
    }

    #[test]
    fn roundtrips_through_demuxer() {
        let mut m = TsMux::default();
        let mut d = Demuxer::default();
        let mut ts = m.mux(&[0xd5; 160]);
        ts.extend(m.mux(&[0x55; 160]));
        assert_eq!(ts.len() % 188, 0);
        let mut es = d.push(&ts);
        es.extend(d.flush());
        assert_eq!(es.len(), 2);
        assert_eq!(es[0].codec, Codec::Pcma);
        assert_eq!(es[0].data, vec![0xd5; 160]);
        assert_eq!(es[1].pts, 1800); // 160 samples = 20 ms
    }
}

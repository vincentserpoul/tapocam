//! Converts retina's length-prefixed (AVCC/HVCC) frames into the Annex B
//! byte stream str0m's packetizers expect, and extracts parameter sets
//! (SPS/PPS, plus VPS for H.265) so every keyframe can be decoded on its own.

const START: [u8; 4] = [0, 0, 0, 1];

fn be16(b: &[u8], i: usize) -> Option<usize> {
    Some(usize::from(u16::from_be_bytes([
        *b.get(i)?,
        *b.get(i.checked_add(1)?)?,
    ])))
}

/// Appends each 4-byte-length-prefixed NAL unit of `data` to `out` with a start code.
pub fn avcc_to_annexb(data: &[u8], out: &mut Vec<u8>) -> Option<()> {
    let mut i = 0_usize;
    while i < data.len() {
        let len = u32::from_be_bytes(data.get(i..i.checked_add(4)?)?.try_into().ok()?);
        let start = i.checked_add(4)?;
        let end = start.checked_add(usize::try_from(len).ok()?)?;
        out.extend_from_slice(&START);
        out.extend_from_slice(data.get(start..end)?);
        i = end;
    }
    Some(())
}

/// Reads `count` (u16 length, bytes) NAL units starting at `i`.
fn read_nalus(b: &[u8], mut i: usize, count: usize, out: &mut Vec<u8>) -> Option<usize> {
    for _ in 0..count {
        let len = be16(b, i)?;
        let start = i.checked_add(2)?;
        let end = start.checked_add(len)?;
        out.extend_from_slice(&START);
        out.extend_from_slice(b.get(start..end)?);
        i = end;
    }
    Some(i)
}

/// Parameter sets of an `AVCDecoderConfigurationRecord`, in Annex B.
pub fn avcc_params(b: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let sps = usize::from(*b.get(5)? & 0x1f);
    let i = read_nalus(b, 6, sps, &mut out)?;
    let pps = usize::from(*b.get(i)?);
    read_nalus(b, i.checked_add(1)?, pps, &mut out)?;
    Some(out)
}

/// Parameter sets of an `HEVCDecoderConfigurationRecord`, in Annex B.
pub fn hvcc_params(b: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let arrays = usize::from(*b.get(22)?);
    let mut i = 23_usize;
    for _ in 0..arrays {
        let count = be16(b, i.checked_add(1)?)?;
        i = read_nalus(b, i.checked_add(3)?, count, &mut out)?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_length_prefixed() {
        let mut out = Vec::new();
        avcc_to_annexb(&[0, 0, 0, 2, 0x65, 0xaa, 0, 0, 0, 1, 0x41], &mut out).unwrap();
        assert_eq!(out, [0, 0, 0, 1, 0x65, 0xaa, 0, 0, 0, 1, 0x41]);
        assert!(avcc_to_annexb(&[0, 0, 0, 9, 1], &mut Vec::new()).is_none());
    }

    #[test]
    fn avcc_record() {
        let rec = [
            1, 0x64, 0, 0x1f, 0xff, 0xe1, 0, 2, 0x67, 0x64, 1, 0, 1, 0x68,
        ];
        assert_eq!(
            avcc_params(&rec).unwrap(),
            [0, 0, 0, 1, 0x67, 0x64, 0, 0, 0, 1, 0x68]
        );
    }

    #[test]
    fn hvcc_record() {
        let mut rec = vec![0_u8; 22];
        rec.extend([2, 0x20, 0, 1, 0, 1, 0x40, 0x21, 0, 1, 0, 2, 0x42, 0x01]);
        assert_eq!(
            hvcc_params(&rec).unwrap(),
            [0, 0, 0, 1, 0x40, 0, 0, 0, 1, 0x42, 0x01]
        );
    }
}

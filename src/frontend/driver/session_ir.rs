//! Private, process-local storage for verified LLVM text. Keep a small module
//! directly. For a large one, try literal runs and backward copies within the
//! same byte stream. A miss or allocation failure always allows a fresh build.
use sha2::{Digest, Sha256};
use std::borrow::Cow;

#[derive(Debug)]
pub(super) enum ModuleText {
    Plain(String),
    Packed {
        data: Vec<u8>,
        length: usize,
        digest: [u8; 32],
    },
}

impl ModuleText {
    pub(super) fn capacity(&self) -> usize {
        match self {
            Self::Plain(text) => text.capacity(),
            Self::Packed { data, .. } => data.capacity(),
        }
    }

    pub(super) fn pack(text: &str, limit: usize) -> Option<Self> {
        let data = encode(text.as_bytes(), limit)?;
        Some(Self::Packed {
            data,
            length: text.len(),
            digest: Sha256::digest(text).into(),
        })
    }

    pub(super) fn read(&self) -> Option<Cow<'_, str>> {
        match self {
            Self::Plain(text) => Some(Cow::Borrowed(text)),
            Self::Packed {
                data,
                length,
                digest,
            } => {
                let bytes = decode(data, *length)?;
                // Only return the exact LLVM bytes produced by the verifier.
                let actual: [u8; 32] = Sha256::digest(&bytes).into();
                if &actual != digest {
                    return None;
                }
                Some(Cow::Owned(String::from_utf8(bytes).ok()?))
            }
        }
    }
}

const TABLE: usize = 1 << 16;
const MIN: usize = 4;
const RUN: usize = 128;

fn encode(input: &[u8], limit: usize) -> Option<Vec<u8>> {
    // One fixed-size scratch table per encoding. No chains, rehashes, or
    // unbounded searches. Each match is confirmed against the actual bytes.
    if input.len() > u32::MAX as usize || input.len() > limit.saturating_mul(44) {
        return None;
    }
    let mut previous = Vec::new();
    previous.try_reserve_exact(TABLE).ok()?;
    previous.resize(TABLE, u32::MAX);
    let mut data = Vec::new();
    data.try_reserve_exact(limit).ok()?;
    if data.capacity() > limit {
        return None;
    }

    let mut at = 0;
    let mut start = 0;
    while input.len() - at >= MIN {
        let key = u32::from_le_bytes(input[at..at + MIN].try_into().ok()?);
        let slot = (key.wrapping_mul(0x9e37_79b1) >> 16) as usize;
        let old = std::mem::replace(&mut previous[slot], at as u32) as usize;
        let distance = at.saturating_sub(old);
        if !(MIN..=u16::MAX as usize).contains(&distance)
            || input[old..old + MIN] != input[at..at + MIN]
        {
            at += 1;
            continue;
        }
        // Keep copies non-overlapping so decoding needs only one range check.
        let end = distance.min(MIN + RUN - 1).min(input.len() - at);
        let mut length = MIN;
        while length < end && input[old + length] == input[at + length] {
            length += 1;
        }
        literals(&mut data, &input[start..at], limit)?;
        if limit - data.len() < 3 {
            return None;
        }
        data.push(0x80 | (length - MIN) as u8);
        data.extend_from_slice(&(distance as u16).to_le_bytes());
        at += length;
        start = at;
    }
    literals(&mut data, &input[start..], limit)?;
    Some(data)
}

fn literals(data: &mut Vec<u8>, bytes: &[u8], limit: usize) -> Option<()> {
    for chunk in bytes.chunks(RUN) {
        if limit - data.len() <= chunk.len() {
            return None;
        }
        data.push((chunk.len() - 1) as u8);
        data.extend_from_slice(chunk);
    }
    Some(())
}

fn decode(mut input: &[u8], length: usize) -> Option<Vec<u8>> {
    let mut output = Vec::new();
    output.try_reserve_exact(length).ok()?;
    while let Some((&tag, rest)) = input.split_first() {
        if tag < 0x80 {
            let count = tag as usize + 1;
            if count > length - output.len() {
                return None;
            }
            output.extend_from_slice(rest.get(..count)?);
            input = &rest[count..];
        } else {
            let distance = u16::from_le_bytes(rest.get(..2)?.try_into().ok()?) as usize;
            let count = MIN + (tag & 0x7f) as usize;
            let source = output.len().checked_sub(distance)?;
            if count > distance || count > length - output.len() {
                return None;
            }
            output.extend_from_within(source..source + count);
            input = &rest[2..];
        }
    }
    (output.len() == length).then_some(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_modules_round_trip_with_exact_byte_budgets() {
        let text = "  %14 = load i32, ptr %address, !dbg !1024\n; 費率 🦀\n".repeat(2_000);
        let encoded = encode(text.as_bytes(), text.len()).unwrap();
        let exact = encoded.len();
        assert!(exact < text.len() / 4);
        assert!(ModuleText::pack(&text, exact - 1).is_none());
        let stored = ModuleText::pack(&text, exact).unwrap();
        assert_eq!(stored.capacity(), exact);
        assert_eq!(stored.read().unwrap(), text);
        let plain = ModuleText::Plain(text);
        assert!(matches!(plain.read(), Some(Cow::Borrowed(_))));
    }

    #[test]
    fn packed_module_corruption_and_unavailable_storage_are_cache_misses() {
        let mut ir = ModuleText::pack("fn main()\nfn main()\n", 32).unwrap();
        let ModuleText::Packed { data, .. } = &mut ir else {
            unreachable!()
        };
        // Preserve UTF-8 and the stream structure but replace a byte.
        data[1] ^= 1;
        assert!(ir.read().is_none());
        assert!(decode(&[0, b'a', 0x80, 1, 0], 5).is_none());
        assert!(decode(&[0x80, 0, 0], 4).is_none());
        assert!(decode(&[0xff, 0], 100).is_none());
        assert!(decode(&[0xff, 4, 0], 100).is_none());
        assert!(decode(&[0, b'x'], 0).is_none());
        assert!(decode(&[127, b'x'], 128).is_none());
        assert!(decode(&[], 1).is_none());
        assert!(decode(&[], usize::MAX).is_none());
        assert!(encode(b"abcd", 0).is_none());
        assert!(encode(b"abcd", usize::MAX).is_none());
    }

    #[test]
    fn literal_boundaries_and_distant_matches_round_trip() {
        let mut seed = 9u32;
        let input: Vec<_> = (0..70_000)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 24) as u8
            })
            .collect();
        for n in [
            0, 1, 2, 3, 4, 5, 127, 128, 129, 130, 131, 132, 255, 256, 65_535, 65_536, 70_000,
        ] {
            let mut data = input[..n].to_vec();
            data.extend_from_slice(&input[..n.min(512)]);
            let packed = encode(&data, data.len() * 2).unwrap();
            assert_eq!(decode(&packed, data.len()).unwrap(), data);
            if !data.is_empty() {
                assert!(encode(&data, packed.len() - 1).is_none());
                assert!(decode(&packed, data.len() - 1).is_none());
                assert!(decode(&packed, data.len() + 1).is_none());
            }
        }
    }
}

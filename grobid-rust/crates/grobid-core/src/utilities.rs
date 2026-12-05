//! Remaining `org.grobid.core.utilities` helpers that do not belong to the
//! unicode/text modules.

/// `org.grobid.core.utilities.SHA1`.
pub fn sha1_hex(input: &[u8]) -> String {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let bit_len = (input.len() as u64) * 8;
    let mut message = input.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in message.chunks(64) {
        let mut w = [0u32; 80];
        for index in 0..16 {
            w[index] = u32::from_be_bytes([
                chunk[index * 4],
                chunk[index * 4 + 1],
                chunk[index * 4 + 2],
                chunk[index * 4 + 3],
            ]);
        }
        for index in 16..80 {
            w[index] = (w[index - 3] ^ w[index - 8] ^ w[index - 14] ^ w[index - 16])
                .rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (index, value) in w.iter().enumerate() {
            let (f, k) = match index {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*value);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    h.iter().map(|value| format!("{value:08x}")).collect()
}

/// `TextUtilities.getLevenshteinDistance`.
pub fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    let mut current = vec![0usize; b.len() + 1];
    for i in 0..a.len() {
        current[0] = i + 1;
        for j in 0..b.len() {
            let cost = usize::from(a[i] != b[j]);
            current[j + 1] = (previous[j + 1] + 1)
                .min(current[j] + 1)
                .min(previous[j] + cost);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[b.len()]
}

/// `TextUtilities.capitalizeFully`.
pub fn capitalize_fully(input: &str, delimiters: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut previous_delimiter = true;
    for ch in input.chars() {
        if previous_delimiter {
            for upper in ch.to_uppercase() {
                output.push(upper);
            }
        } else {
            for lower in ch.to_lowercase() {
                output.push(lower);
            }
        }
        previous_delimiter = delimiters.contains(ch);
    }
    output
}

/// `TextUtilities.isAnyNotLetter`: true when the string contains a character
/// outside `[A-Za-z]` and outside `normalized`.
pub fn is_any_not_letter(input: &str) -> bool {
    input
        .chars()
        .any(|ch| !ch.is_alphabetic() && !ch.is_whitespace() && ch != '-')
}

/// `org.grobid.core.utilities.KeyGen.getKey` — ten characters from the
/// Java `goodChar` alphabet.
pub fn get_key() -> String {
    const GOOD_CHARS: &[u8] =
        b"abcdefghjkmnpqrstuvwxyzABCDEFGHJKMNPQRSTUVWXYZ23456789";
    let mut seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0x9E37_79B9_7F4A_7C15);
    let mut key = String::with_capacity(10);
    for _ in 0..10 {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        key.push(GOOD_CHARS[(seed >> 33) as usize % GOOD_CHARS.len()] as char);
    }
    key
}

/// `org.grobid.core.utilities.OffsetPosition`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OffsetPosition {
    pub start: i32,
    pub end: i32,
}

impl OffsetPosition {
    pub fn new(start: i32, end: i32) -> Self {
        Self { start, end }
    }
}

/// `org.grobid.core.utilities.Pair`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pair<A, B> {
    pub left: A,
    pub right: B,
}

/// `org.grobid.core.utilities.Triple`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Triple<A, B, C> {
    pub left: A,
    pub middle: B,
    pub right: C,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_matches_reference_vectors() {
        assert_eq!(sha1_hex(b""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(sha1_hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
    }

    #[test]
    fn capitalize_fully_lowercases_the_tail() {
        assert_eq!(capitalize_fully("hELLO wORLD", " "), "Hello World");
    }

    #[test]
    fn levenshtein_distance_is_symmetric() {
        assert_eq!(levenshtein("kitten", "sitting"), 3);
        assert_eq!(levenshtein("sitting", "kitten"), 3);
    }

    #[test]
    fn generated_keys_use_the_java_alphabet() {
        let key = get_key();
        assert_eq!(key.len(), 10);
        assert!(key.chars().all(|ch| ch.is_ascii_alphanumeric()));
        assert!(!key.contains(['i', 'l', 'o', '0', '1']));
    }
}

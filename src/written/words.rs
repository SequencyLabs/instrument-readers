//! Multi-pattern search over byte encodings of the chemist roster.
use std::{cell::OnceCell, collections::VecDeque};

/// Words in Python alternation order (longest Unicode name first), with their ASCII boundary rule.
pub type Pattern = (Vec<u8>, bool);

pub struct Words {
    patterns: Vec<Pattern>,
    empty: Option<usize>,
    classes: [usize; 256],
    width: usize,
    prefixes: Option<Prefixes>,
    next: Vec<u32>,
    outputs: Vec<Vec<usize>>,
}

/// Each triple identifies the offsets where a binary-eligible word can start before it.
/// Testing the last triple of a group checks every possible start in that group with one lookup.
struct Prefixes {
    offsets: Vec<u8>,
    stride: usize,
    longest: usize,
}

fn prefix(a: u8, b: u8, c: u8) -> usize {
    ((usize::from(a) * 251) ^ (usize::from(b) * 31) ^ usize::from(c)) & 65535
}

fn byte_cases(b: u8, ascii: bool) -> [u8; 2] {
    if ascii {
        [b.to_ascii_lowercase(), b.to_ascii_uppercase()]
    } else {
        [b, b]
    }
}

impl Prefixes {
    fn binary(patterns: &[Pattern]) -> Option<Self> {
        let eligible = || {
            patterns.iter().filter(|(word, ascii)| {
                !word.is_empty() && (!ascii || word.len() >= super::BINARY_MIN)
            })
        };
        let shortest = eligible().map(|(w, _)| w.len()).min().unwrap_or(3);
        let stride = shortest.checked_sub(2)?.min(8);
        if stride == 0 {
            return None;
        }
        let mut offsets = vec![0u8; 65536];
        let mut longest = 0;
        for (word, ascii) in eligible() {
            longest = longest.max(word.len());
            for (shift, triple) in word.windows(3).take(stride).enumerate() {
                for x in byte_cases(triple[0], *ascii) {
                    for y in byte_cases(triple[1], *ascii) {
                        for z in byte_cases(triple[2], *ascii) {
                            offsets[prefix(x, y, z)] |= 1 << shift;
                        }
                    }
                }
            }
        }
        Some(Self {
            offsets,
            stride,
            longest,
        })
    }
}

impl Words {
    /// Aho–Corasick transitions share one column for all bytes absent from the roster.
    pub fn new(patterns: Vec<Pattern>) -> Self {
        let mut classes = [0; 256];
        let mut width = 1;
        for (word, _) in &patterns {
            for b in word {
                let class = &mut classes[usize::from(b.to_ascii_lowercase())];
                if *class == 0 {
                    *class = width;
                    width += 1;
                }
            }
        }
        for b in b'A'..=b'Z' {
            classes[usize::from(b)] = classes[usize::from(b.to_ascii_lowercase())];
        }
        let mut next = vec![0; width];
        let mut outputs = vec![vec![]];
        for (id, (word, _)) in patterns.iter().enumerate() {
            if word.is_empty() {
                continue;
            }
            let mut state = 0;
            for b in word.iter().rev() {
                let edge = state * width + classes[usize::from(*b)];
                if next[edge] == 0 {
                    next[edge] = outputs.len() as u32;
                    next.resize(next.len() + width, 0);
                    outputs.push(vec![]);
                }
                state = next[edge] as usize;
            }
            outputs[state].push(id);
        }
        let mut queue: VecDeque<_> = next[..width].iter().copied().filter(|&s| s != 0).collect();
        let mut fail = vec![0; outputs.len()];
        while let Some(state) = queue.pop_front() {
            let s = state as usize;
            for col in 1..width {
                let edge = s * width + col;
                let fallback = next[fail[s] * width + col];
                if next[edge] == 0 {
                    next[edge] = fallback;
                } else {
                    let child = next[edge] as usize;
                    fail[child] = fallback as usize;
                    if !outputs[fallback as usize].is_empty() {
                        let suffix = outputs[fallback as usize].clone();
                        outputs[child].extend(suffix);
                    }
                    queue.push_back(next[edge]);
                }
            }
        }
        for ids in &mut outputs {
            ids.sort_unstable();
        }
        Self {
            empty: patterns.iter().position(|(w, _)| w.is_empty()),
            prefixes: Prefixes::binary(&patterns),
            patterns,
            classes,
            width,
            next,
            outputs,
        }
    }

    /// Match the original regex's leftmost, longest eligible alternative, on the bytes before this pass.
    /// Searching backwards puts all alternatives at the same start in one state. The forward pass skips overlaps.
    pub(super) fn ranges(
        &self,
        data: &[u8],
        original: &[u8],
        encoding: &str,
        binary: bool,
    ) -> Vec<(usize, usize)> {
        if self.patterns.is_empty() {
            return Vec::new();
        }
        let mut state = 0;
        let mut matches = Vec::new();
        let held = OnceCell::new();
        let empty = !binary && self.empty.is_some();
        if empty && boundary(data, data.len(), data.len(), encoding) {
            matches.push((data.len(), data.len()));
        }
        let mut visit = |start: usize, state: usize| {
            let best = self.outputs[state].iter().find_map(|&id| {
                let (word, ascii) = &self.patterns[id];
                let end = start + word.len();
                if *ascii {
                    if binary && word.len() < super::BINARY_MIN
                        || !boundary(data, start, end, encoding)
                    {
                        return None;
                    }
                } else if data[start..end] != **word {
                    return None;
                }
                if !std::ptr::eq(data.as_ptr(), original.as_ptr())
                    && !original[start..end].eq_ignore_ascii_case(word)
                    && !held.get_or_init(|| self.held(original))[id]
                {
                    return None;
                }
                Some(end)
            });
            if let Some(end) = best {
                matches.push((start, end));
            } else if empty && boundary(data, start, start, encoding) {
                matches.push((start, start));
            }
        };
        if let Some(prefixes) = self
            .prefixes
            .as_ref()
            .filter(|_| binary && data.len() >= 128)
        {
            let mut cursor = data.len();
            let mut end = data.len() - 2;
            while end > 0 {
                let at = end - 1;
                let mut possible = prefixes.offsets[prefix(data[at], data[at + 1], data[at + 2])];
                while possible != 0 {
                    let shift = possible.trailing_zeros() as usize;
                    let Some(start) = at.checked_sub(shift) else {
                        break;
                    };
                    if cursor - start > prefixes.longest {
                        cursor = start + prefixes.longest;
                        state = 0;
                    }
                    for &b in data[start..cursor].iter().rev() {
                        state = self.advance(state, b);
                    }
                    cursor = start;
                    visit(start, state);
                    possible &= possible - 1;
                }
                end = end.saturating_sub(prefixes.stride);
            }
        } else {
            for (start, &byte) in data.iter().enumerate().rev() {
                state = self.advance(state, byte);
                visit(start, state);
            }
        }
        matches.reverse();
        let mut cursor = 0;
        matches.retain(|&(a, b)| {
            if a < cursor {
                return false;
            }
            cursor = b;
            true
        });
        matches
    }

    #[inline]
    fn advance(&self, state: usize, byte: u8) -> usize {
        self.next[state * self.width + self.classes[usize::from(byte)]] as usize
    }

    /// A preceding pass can create Xs. Only names present in the original under ASCII byte folding may match.
    fn held(&self, original: &[u8]) -> Vec<bool> {
        let mut held = vec![false; self.patterns.len()];
        let mut state = 0;
        for &byte in original.iter().rev() {
            state = self.advance(state, byte);
            for &id in &self.outputs[state] {
                held[id] = true;
            }
        }
        held
    }
}

fn boundary(data: &[u8], start: usize, end: usize, encoding: &str) -> bool {
    let (width, letter) = match encoding {
        "utf-16-le" => (2, 0),
        "utf-16-be" => (2, 1),
        _ => (1, 0),
    };
    let alnum = |s: &[u8]| s[letter].is_ascii_alphanumeric() && (width == 1 || s[1 - letter] == 0);
    !start
        .checked_sub(width)
        .is_some_and(|s| alnum(&data[s..start]))
        && !data.get(end..end + width).is_some_and(alnum)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_filter_agrees_with_the_full_scan_across_gaps_and_overlaps() {
        let mut words = Words::new(vec![
            (b"bravo alpha".to_vec(), true),
            (b"bravo!".to_vec(), true),
            (b"alpha!".to_vec(), true),
            (b"xab".to_vec(), false),
            (b"".to_vec(), true),
        ]);
        let mut data = [0; 512];
        for (at, text) in [
            (0, &b"BRAVO ALPHA"[..]),
            (73, b"xab"),
            (77, b"xAb"),
            (173, b"bravo!!!"),
            (250, b"bravo alpha!"),
            (509, b"xab"),
        ] {
            data[at..at + text.len()].copy_from_slice(text);
        }
        let result = words.ranges(&data, &data, "utf-8", true);
        words.prefixes = None;
        assert!(!result.is_empty());
        assert_eq!(result, words.ranges(&data, &data, "utf-8", true));
    }

    #[test]
    fn grouped_prefixes_find_words_at_every_alignment_and_at_the_edges() {
        for length in 3..=12 {
            let word: Vec<u8> = (0..length).map(|i| b'a' + i).collect();
            let patterns = vec![
                (word.clone(), false),
                (b"alpha BRAVO charlie".to_vec(), true),
            ];
            let grouped = Words::new(patterns.clone());
            let mut full = Words::new(patterns);
            full.prefixes = None;
            for offset in 0..16 {
                let mut data = vec![0; 128 + offset];
                data[..word.len()].copy_from_slice(&word);
                data[32 + offset..32 + offset + word.len()].copy_from_slice(&word);
                data.extend(&word);
                data.extend(b" Alpha bravo Charlie ");
                assert_eq!(
                    grouped.ranges(&data, &data, "utf-8", true),
                    full.ranges(&data, &data, "utf-8", true)
                );
            }
        }
    }

    #[test]
    fn an_invalid_longer_word_can_expose_a_shorter_one_at_the_same_start() {
        let names = Words::new(vec![(b"Li Wu".to_vec(), true), (b"Li".to_vec(), true)]);
        let data = b"Li Wushu, LI WU";
        assert_eq!(names.ranges(data, data, "utf-8", false), [(0, 2), (10, 15)]);
    }

    #[test]
    fn a_mask_can_only_introduce_a_match_for_a_word_the_file_originally_held() {
        let names = Words::new(vec![(b"xx".to_vec(), true)]);
        assert!(names.ranges(b"XX!", b"Li!", "utf-8", false).is_empty());
        assert_eq!(names.ranges(b"XX axx", b"Li axx", "utf-8", false), [(0, 2)]);
    }

    #[test]
    fn non_ascii_words_match_exact_bytes_and_ignore_latin_boundaries() {
        let names = Words::new(vec![(b" NoN".to_vec(), false)]);
        let data = b" NON  NoN1";
        assert_eq!(names.ranges(data, data, "utf-16-le", true), [(5, 9)]);
    }
}

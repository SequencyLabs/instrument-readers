//! Multi-pattern search over byte encodings of the chemist roster.
use std::{cell::OnceCell, collections::VecDeque};

/// Words in Python alternation order (longest Unicode name first), with their ASCII boundary rule.
pub type Pattern = (Vec<u8>, bool);

pub struct Words {
    patterns: Vec<Pattern>,
    empty: Option<usize>,
    classes: [usize; 256],
    width: usize,
    next: Vec<u32>,
    outputs: Vec<Vec<usize>>,
}

/// The fewest characters a run of text in a binary file needs, in UTF-8, for a name in it to count: a binary file's
/// numbers spell a few letters and separators often, as UTF-8, and a short name with them. In UTF-16 a run needs
/// `RUN_MIN_UTF16`, since its every other byte is a NUL, which numbers spell far less often. A name of `ALONE` letters
/// or more counts in any run, since numbers spell one about once in 10^11 bytes.
pub const RUN_MIN: usize = 8;
pub const RUN_MIN_UTF16: usize = 4;
pub const ALONE: usize = 5;

/// A run of text in a binary file (`runs`): its bytes, and how many characters it holds.
pub struct Run {
    pub start: usize,
    pub end: usize,
    pub chars: usize,
}

/// Whether ASCII byte `b` is text a name can sit in: a letter, a digit, a space, or a separator of a path or a field.
fn text(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b" _-.,:/\\()@'".contains(&b)
}

/// Whether each word of `ascii`, its ASCII letters and digits between other characters, is shaped as a word a person
/// or a program writes: in lowercase, capitalized or in uppercase, with digits after it, or a number with up to three
/// letters after it. A binary file's numbers spell words of mixed case, such as `VukhZT`.
fn shaped(ascii: &[u8]) -> bool {
    ascii
        .split(|b| !b.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .all(|w| {
            let digits = w.iter().position(u8::is_ascii_digit).unwrap_or(w.len());
            let (letters, tail) = w.split_at(digits);
            let lower = |s: &[u8]| s.iter().all(u8::is_ascii_lowercase);
            let upper = |s: &[u8]| s.iter().all(u8::is_ascii_uppercase);
            if letters.is_empty() {
                let n = tail.iter().take_while(|b| b.is_ascii_digit()).count();
                return tail[n..].len() <= 3 && tail[n..].iter().all(u8::is_ascii_alphabetic);
            }
            tail.iter().all(u8::is_ascii_digit)
                && (lower(letters)
                    || upper(letters)
                    || upper(&letters[..1]) && lower(&letters[1..]))
        })
}

/// Each stretch of `chars`, a run of text's characters with where each starts and ends in its file, between the
/// words not shaped as a word (`shaped`), as a run of its own, and each such word as a run of its own. A binary file's
/// numbers spell such a word, so it does not lengthen the run around it for a short name, but it may still be a name
/// written in camel case, such as `ZhangSan`, or sit beside one, as `MassHunter` sits in a path.
fn stretches(chars: &[(u8, usize, usize)], out: &mut Vec<Run>) {
    let mut push = |part: &[(u8, usize, usize)]| {
        if let ([first, ..], [.., last]) = (part, part)
            && part.len() >= 2
        {
            out.push(Run {
                start: first.1,
                end: last.2,
                chars: part.len(),
            });
        }
    };
    let (mut from, mut at) = (0, 0);
    while at < chars.len() {
        if !chars[at].0.is_ascii_alphanumeric() {
            at += 1;
            continue;
        }
        let end = chars[at..]
            .iter()
            .position(|c| !c.0.is_ascii_alphanumeric())
            .map_or(chars.len(), |n| at + n);
        if !shaped(&chars[at..end].iter().map(|c| c.0).collect::<Vec<_>>()) {
            push(&chars[from..at]);
            push(&chars[at..end]);
            from = end;
        }
        at = end;
    }
    push(&chars[from..]);
}

/// Each run of text of `data`, a binary file, as `encoding` writes it: the stretches of letters of any script, digits,
/// spaces and separators (`text`) between words not shaped as a word (`stretches`), by byte range. A UTF-16 run may
/// start at either byte.
#[must_use]
pub fn runs(data: &[u8], encoding: &str) -> Vec<Run> {
    let mut out = Vec::new();
    let mut push = |chars: &mut Vec<(u8, usize, usize)>| {
        stretches(chars, &mut out);
        chars.clear();
    };
    let letter = |c: u32| c >= 0x80 && char::from_u32(c).is_some_and(char::is_alphabetic);
    let mut chars = Vec::new();
    if let "utf-16-le" | "utf-16-be" = encoding {
        for align in 0..2 {
            let mut at = align;
            while at + 1 < data.len() {
                let pair = [data[at], data[at + 1]];
                let unit = u32::from(if encoding == "utf-16-le" {
                    u16::from_le_bytes(pair)
                } else {
                    u16::from_be_bytes(pair)
                });
                if unit < 0x80 && text(unit as u8) || letter(unit) {
                    chars.push((if unit < 0x80 { unit as u8 } else { b' ' }, at, at + 2));
                } else {
                    push(&mut chars);
                }
                at += 2;
            }
            push(&mut chars);
        }
        return out;
    }
    let mut at = 0;
    while at < data.len() {
        let b = data[at];
        let width = if b < 0x80 {
            usize::from(text(b))
        } else if encoding == "gbk" {
            let trail = data
                .get(at + 1)
                .is_some_and(|t| (0x40..=0xfe).contains(t) && *t != 0x7f);
            if (0x81..=0xfe).contains(&b) && trail {
                2
            } else {
                0
            }
        } else {
            let n = match b {
                0xc2..=0xdf => 2,
                0xe0..=0xef => 3,
                0xf0..=0xf4 => 4,
                _ => 0,
            };
            data.get(at..at + n)
                .and_then(|s| std::str::from_utf8(s).ok())
                .and_then(|s| s.chars().next())
                .filter(|&c| letter(u32::from(c)))
                .map_or(0, |_| n)
        };
        if width == 0 {
            push(&mut chars);
            at += 1;
        } else {
            chars.push((if width == 1 { b } else { b' ' }, at, at + width));
            at += width;
        }
    }
    push(&mut chars);
    out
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
            patterns,
            classes,
            width,
            next,
            outputs,
        }
    }

    /// Each word of `data`, the bytes of a file after a pass that masked it, matched on the bytes before that pass
    /// (`original`): of a text file, anywhere, as a whole word; of a binary file, as a whole word inside a run of text
    /// (`runs`), so no word is too short to look for and none is looked for in a binary file's numbers.
    pub(super) fn ranges(
        &self,
        data: &[u8],
        original: &[u8],
        encoding: &str,
        binary: bool,
    ) -> Vec<(usize, usize)> {
        if !binary {
            return self.text_ranges(data, original, encoding, self.empty.is_some());
        }
        let (width, least) = if encoding.starts_with("utf-16") {
            (2, RUN_MIN_UTF16)
        } else {
            (1, RUN_MIN)
        };
        runs(data, encoding)
            .into_iter()
            .flat_map(|r| {
                self.text_ranges(
                    &data[r.start..r.end],
                    &original[r.start..r.end],
                    encoding,
                    false,
                )
                .into_iter()
                .filter(move |&(s, e)| {
                    s % width == 0 && (r.chars >= least || (e - s) / width >= ALONE)
                })
                .map(move |(s, e)| (r.start + s, r.start + e))
            })
            .collect()
    }

    /// Match the original regex's leftmost, longest eligible alternative, on the bytes before this pass.
    /// Searching backwards puts all alternatives at the same start in one state. The forward pass skips overlaps.
    fn text_ranges(
        &self,
        data: &[u8],
        original: &[u8],
        encoding: &str,
        empty: bool,
    ) -> Vec<(usize, usize)> {
        if self.patterns.is_empty() {
            return Vec::new();
        }
        let mut state = 0;
        let mut matches = Vec::new();
        let held = OnceCell::new();
        if empty && boundary(data, data.len(), data.len(), encoding) {
            matches.push((data.len(), data.len()));
        }
        for (start, &byte) in data.iter().enumerate().rev() {
            state = self.advance(state, byte);
            let best = self.outputs[state].iter().find_map(|&id| {
                let (word, ascii) = &self.patterns[id];
                let end = start + word.len();
                if *ascii {
                    if !boundary(data, start, end, encoding) {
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
    fn a_binary_file_is_searched_for_every_word_inside_its_runs_of_text_alone() {
        let words = Words::new(vec![(b"Li".to_vec(), true), (b"Wang".to_vec(), true)]);
        let mut data = vec![0u8; 64];
        data[4..6].copy_from_slice(b"Li");
        data[10..21].copy_from_slice(b"D:\\Li\\data1");
        data[30..33].copy_from_slice(b"Wa ");
        assert_eq!(words.ranges(&data, &data, "utf-8", true), [(13, 15)]);
    }

    #[test]
    fn a_utf_16_run_is_found_at_either_byte() {
        let words = Words::new(vec![(
            "Wang".encode_utf16().flat_map(u16::to_le_bytes).collect(),
            true,
        )]);
        for at in [7, 8] {
            let mut data = vec![0xffu8; 64];
            let text: Vec<u8> = "C:\\Wang\\x"
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect();
            data[at..at + text.len()].copy_from_slice(&text);
            assert_eq!(
                words.ranges(&data, &data, "utf-16-le", true),
                [(at + 6, at + 14)]
            );
        }
    }

    #[test]
    fn a_short_name_counts_only_in_a_long_run_of_shaped_words_and_a_long_one_anywhere() {
        let words = Words::new(vec![(b"Li".to_vec(), true), (b"Zhang".to_vec(), true)]);
        let found = |text: &[u8]| {
            let data = [&b"\0\x01"[..], text, b"\0\x01"].concat();
            words
                .ranges(&data, &data, "utf-8", true)
                .into_iter()
                .map(|(a, b)| (a - 2, b - 2))
                .collect::<Vec<_>>()
        };
        assert!(found(b"x Li").is_empty());
        assert_eq!(found(b"D:\\Data\\Li"), [(8, 10)]);
        assert!(found(b"VukhZT\\Li\\Dat").is_empty());
        assert_eq!(found(b"VukhZT\\LI\\Data"), [(7, 9)]);
        assert_eq!(found(b"Zhang"), [(0, 5)]);
    }

    /// A word not shaped as one, such as a vendor's `MassHunter` or `MeOH`, ends a run where it sits, so a name
    /// beside it is still found, and is a run of its own, so a name written in camel case is found too.
    #[test]
    fn a_word_of_mixed_case_breaks_a_run_rather_than_dropping_it() {
        let words = Words::new(vec![(b"Zhangsan".to_vec(), true)]);
        for (text, at) in [
            (&b"C:\\MassHunter\\Data\\Zhangsan\\x.d"[..], 19),
            (b"Sample in MeOH by Zhangsan", 18),
            (b"C:\\Users\\ZhangSan\\x.d", 9),
            (b"C:\\Users\\zhangSan\\x.d", 9),
            (b"ZhangSan", 0),
        ] {
            let data = [&b"\0"[..], text, b"\0"].concat();
            assert_eq!(
                words.ranges(&data, &data, "utf-8", true),
                [(at + 1, at + 9)]
            );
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
        assert_eq!(names.ranges(data, data, "utf-16-le", false), [(5, 9)]);
    }
}

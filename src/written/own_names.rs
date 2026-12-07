//! The names a release gives an instrument's files in place of the lab's, which no lab text, such as a sample, method
//! or chemist's name, or a catalog number, is in.
//!
//! Each format's `Layout` (in the registry) lists only the path parts the format itself requires, such as Bruker's
//! acqus and pdata/1/ or Waters' _FUNC001.DAT, and every other part of a path, a file or a folder, takes our own name:
//! what it is, by its extension (`Layout::labels`), numbered in the order of the lab's names when a folder holds more
//! than one, with its extension when the format names it (`Layout::extension`), or when its reader would read it as
//! another kind without it (`layout`). Parts that share a stem in a folder, as an OpenLab injection's .rx and .dx do,
//! or a UV set's files, share the new stem too. An artifact no reader knows keeps no part. The cleaner names each file
//! (`own_paths`), writes each name one file gives another to match (`renamed`), and stores the name with its clean
//! copy, which a release ships it under. No file is ever another kind under its new name than under the lab's: one
//! would be cleaned as one kind and read as another, so `own_paths` refuses the artifact (`Unnamed`), as it does one
//! whose two files would take one name. A release checks every path it ships holds no catalog number and no known
//! name (`named`).
use super::{Words, format_named, format_of, pattern, registry::REPORTS};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub const KIND_CHANGED: &str = "a file would be another kind under the name a release gives it";
pub const SHARED: &str = "two files would take one name a release gives them";

/// An artifact whose files `own_paths` cannot name: the cause the cleaner records (`KIND_CHANGED` or `SHARED`) and
/// the paths that would.
#[derive(Debug, PartialEq, Eq)]
pub struct Unnamed {
    pub cause: &'static str,
    pub paths: Vec<String>,
}

/// Where one of a format's files names another, by the lab's name, which `renamed` rewrites to its own: in each file
/// whose name `holder` matches, group 2 of each match of `pattern`. `stem` is the extension the name may leave out, as
/// an OpenLab RawDataFileName names its .dx; `path`, that the name is the last part of a path.
pub struct Reference {
    pub holder: &'static Regex,
    pub pattern: &'static regex::bytes::Regex,
    pub stem: &'static str,
    pub path: bool,
}

/// A format's paths: `kept`, each part the format requires, as the instrument wrote it; `labels`, what a file or a
/// folder of an extension is, which names it; `suffixes`, each other extension its files have, which a part keeps
/// too; and each `Reference` one of its files holds to another. A part of any other extension takes none, so no text
/// after a dot the lab typed is kept. A folder of digits alone keeps its number only where the instrument numbers it:
/// in a folder `numbered_in` matches, or holding a file `numbered_for` matches, as Bruker numbers its processing
/// folders in pdata/ and each experiment's folder, which holds its acqus. Each pattern matches a whole part, in any
/// case.
#[derive(Clone, Default)]
pub struct Layout {
    pub kept: Option<&'static Regex>,
    pub labels: &'static [(&'static str, &'static str)],
    pub suffixes: &'static [&'static str],
    pub references: &'static [Reference],
    pub numbered_in: Option<&'static Regex>,
    pub numbered_for: Option<&'static Regex>,
    /// Extensions `layout` adds, which a reader reads a file by.
    pub(in crate::written) needed: BTreeSet<String>,
}

/// The layout of an artifact no reader knows, such as an experiment's photos, which keeps none of its names, and only
/// the extensions of a photo or a document.
pub fn unknown() -> Layout {
    Layout {
        suffixes: &[".jpg", ".jpeg", ".png", ".pdf", ".docx"],
        ..Layout::default()
    }
}

fn full(re: Option<&Regex>, text: &str) -> bool {
    re.is_some_and(|r| {
        r.find(text)
            .is_some_and(|m| m.start() == 0 && m.end() == text.len())
    })
}

impl Layout {
    fn kept(&self, part: &str) -> bool {
        full(self.kept, part)
    }

    /// Whether folder `part` of `parent`, which holds `held`, keeps its number.
    fn numbered<'a>(
        &self,
        parent: &[String],
        part: &str,
        held: impl IntoIterator<Item = &'a String>,
    ) -> bool {
        !part.is_empty()
            && part.bytes().all(|b| b.is_ascii_digit())
            && (parent.last().is_some_and(|p| full(self.numbered_in, p))
                || held.into_iter().any(|h| full(self.numbered_for, h)))
    }

    fn labelled(&self, suffix: &str) -> Option<&'static str> {
        let lower = suffix.to_lowercase();
        self.labels
            .iter()
            .find(|(s, _)| *s == lower)
            .map(|&(_, l)| l)
    }

    fn label(&self, suffix: &str, folder: bool) -> &'static str {
        self.labelled(suffix).unwrap_or(
            if pattern!(Regex, &format!("(?i){REPORTS}")).is_match(suffix) {
                "report"
            } else if folder {
                "folder"
            } else {
                "file"
            },
        )
    }

    /// The extension `part` keeps: its own when the format names it, as the lab cased it, else none.
    fn extension<'a>(&self, part: &'a str) -> &'a str {
        let suffix = match part.rfind('.') {
            Some(dot) if dot > 0 => &part[dot..],
            _ => "",
        };
        let lower = suffix.to_lowercase();
        if self.labelled(suffix).is_some()
            || self.suffixes.contains(&lower.as_str())
            || self.needed.contains(&lower)
        {
            suffix
        } else {
            ""
        }
    }

    /// A part's stem and the extension it keeps (`extension`), which is empty when it keeps none.
    fn split<'a>(&self, part: &'a str) -> (&'a str, &'a str) {
        let suffix = self.extension(part);
        (&part[..part.len() - suffix.len()], suffix)
    }
}

/// A path's parts, as Python's PurePosixPath gives them: no empty part and no `.`.
fn parts(path: &str) -> Vec<String> {
    let mut out = Vec::new();
    if path.starts_with('/') {
        out.push("/".to_owned());
    }
    out.extend(
        path.split('/')
            .filter(|p| !p.is_empty() && *p != ".")
            .map(str::to_owned),
    );
    out
}

/// The last part of a path, or "".
fn name(path: &str) -> &str {
    path.rsplit('/')
        .find(|p| !p.is_empty() && *p != ".")
        .unwrap_or("")
}

/// A name's extension, as Python's PurePosixPath.suffix gives it.
fn suffix(name: &str) -> &str {
    match name.rfind('.') {
        Some(dot) if dot > 0 && dot < name.len() - 1 => &name[dot..],
        _ => "",
    }
}

fn kind(format: &str, path: &str) -> Option<&'static str> {
    format_named(format)
        .ok()
        .and_then(|f| f.kind(&path.to_lowercase()))
}

/// The layout of an artifact of `paths`, with each extension of one of them its reader reads it by: one whose file,
/// named `file` without it, it would read as another kind.
pub fn layout(paths: &[&str]) -> Layout {
    let markers: Vec<_> = paths.iter().map(|&p| (p, None)).collect();
    let Some(found) = format_of(&markers) else {
        return unknown();
    };
    let mut base = found.layout.clone();
    let needed: BTreeSet<String> = paths
        .iter()
        .filter_map(|&path| {
            let p = parts(path);
            let parent = p[..p.len().saturating_sub(1)].join("/");
            let at = |n: &str| {
                if parent.is_empty() {
                    n.to_owned()
                } else {
                    format!("{parent}/{n}")
                }
            };
            let file = p.last().map_or("", String::as_str);
            let ext = suffix(file);
            let k = kind(found.name, path);
            if ext.is_empty()
                || !base.extension(file).is_empty()
                || kind(found.name, &at("file")) == k
            {
                return None;
            }
            (kind(found.name, &at(&format!("file{ext}"))) == k).then(|| ext.to_lowercase())
        })
        .collect();
    base.needed.extend(needed);
    base
}

/// Each path a release can ship of an artifact's paths, by the lab's, under our own names (`Layout`): of a format,
/// each file its reader parses or each signal it draws, and of no format, each. Folders are named before what they
/// hold, each folder's parts together, so all of an artifact's paths always give each the same name, whichever of its
/// files a caller holds: the cleaner all of them, and a release each an analysis cites.
pub fn own_paths(paths: &[&str]) -> Result<Vec<(String, String)>, Unnamed> {
    let mut paths: Vec<&str> = paths
        .iter()
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let markers: Vec<_> = paths.iter().map(|&p| (p, None)).collect();
    let format = format_of(&markers).map(|f| f.name);
    if format.is_some() {
        let kinds = super::kinds(&paths);
        paths = paths
            .into_iter()
            .zip(kinds)
            .filter(|(_, k)| matches!(*k, Some(super::PARSED | super::SIGNAL)))
            .map(|(p, _)| p)
            .collect();
    }
    let found = layout(&paths);
    own_paths_by(&paths, format, &found)
}

/// `own_paths` of the paths a release can ship, of `format`, by its layout `found`.
fn own_paths_by(
    paths: &[&str],
    format: Option<&str>,
    found: &Layout,
) -> Result<Vec<(String, String)>, Unnamed> {
    let mut children: BTreeMap<Vec<String>, Vec<(String, bool)>> = BTreeMap::new();
    for p in paths {
        let parts = parts(p);
        for (i, part) in parts.iter().enumerate() {
            let folder = i + 1 < parts.len();
            let held = children.entry(parts[..i].to_vec()).or_default();
            match held.iter_mut().find(|(q, _)| q == part) {
                Some(entry) => entry.1 |= folder,
                None => held.push((part.clone(), folder)),
            }
        }
    }
    let named: HashMap<Vec<String>, HashMap<String, String>> = children
        .iter()
        .map(|(parent, held)| (parent.clone(), folder(parent, held, found, &children)))
        .collect();
    let own: Vec<(String, String)> = paths
        .iter()
        .map(|&p| {
            let parts = parts(p);
            let new = parts
                .iter()
                .enumerate()
                .map(|(i, part)| named[&parts[..i]][part].as_str())
                .collect::<Vec<_>>()
                .join("/");
            (p.to_owned(), new)
        })
        .collect();
    if let Some(format) = format {
        let changed: Vec<String> = own
            .iter()
            .filter(|(lab, new)| kind(format, lab) != kind(format, new))
            .map(|(lab, _)| lab.clone())
            .collect();
        if !changed.is_empty() {
            return Err(Unnamed {
                cause: KIND_CHANGED,
                paths: changed,
            });
        }
    }
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for (_, new) in &own {
        *counts.entry(new).or_default() += 1;
    }
    let shared: Vec<String> = own
        .iter()
        .filter(|(_, new)| counts[new.as_str()] > 1)
        .map(|(lab, _)| lab.clone())
        .collect();
    if !shared.is_empty() {
        return Err(Unnamed {
            cause: SHARED,
            paths: shared,
        });
    }
    Ok(own)
}

/// The name of each part of folder `parent`, each a folder or not: its own if the format requires it, else what it
/// is, numbered in the order of the lab's stems among those of its kind, with its extension.
fn folder(
    parent: &[String],
    held: &[(String, bool)],
    found: &Layout,
    children: &BTreeMap<Vec<String>, Vec<(String, bool)>>,
) -> HashMap<String, String> {
    let inside = |part: &str| {
        let mut path = parent.to_vec();
        path.push(part.to_owned());
        children
            .get(&path)
            .map(|c| c.iter().map(|(p, _)| p).collect::<Vec<_>>())
            .unwrap_or_default()
    };
    let mut names: HashMap<String, String> = held
        .iter()
        .filter(|(part, folder)| {
            found.kept(part) || *folder && found.numbered(parent, part, inside(part))
        })
        .map(|(part, _)| (part.clone(), part.clone()))
        .collect();
    let mut stems: BTreeMap<(String, bool), Vec<String>> = BTreeMap::new();
    for (part, folder) in held {
        if !names.contains_key(part) {
            stems
                .entry((found.split(part).0.to_owned(), *folder))
                .or_default()
                .push(part.clone());
        }
    }
    let label = |stem: &(String, bool)| {
        let mut parts = stems[stem].clone();
        parts.sort();
        let labels: Vec<_> = parts
            .iter()
            .map(|p| found.label(found.split(p).1, stem.1))
            .collect();
        labels
            .iter()
            .copied()
            .find(|&l| l != "report")
            .unwrap_or(labels[0])
    };
    let mut by_label: Vec<(&'static str, Vec<&(String, bool)>)> = Vec::new();
    for stem in stems.keys() {
        let l = label(stem);
        match by_label.iter_mut().find(|(k, _)| *k == l) {
            Some((_, group)) => group.push(stem),
            None => by_label.push((l, vec![stem])),
        }
    }
    for (kind, group) in &by_label {
        for (n, stem) in group.iter().enumerate() {
            for part in &stems[*stem] {
                let base = if group.len() == 1 {
                    (*kind).to_owned()
                } else {
                    format!("{kind}_{:02}", n + 1)
                };
                names.insert(part.clone(), base + found.split(part).1);
            }
        }
    }
    names
}

/// Where `renamed` wrote a name in place of another in a file: at byte `at` of the lab's file, `old` bytes became
/// `new` bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edit {
    pub at: usize,
    pub old: usize,
    pub new: usize,
}

/// A file `renamed` gives: its own name, its bytes, changed or not, and where it changed.
pub struct Renamed<'a> {
    pub path: String,
    pub data: std::borrow::Cow<'a, [u8]>,
    pub edits: Vec<Edit>,
}

fn unescape(text: &str) -> String {
    crate::html::unescape(text).into_owned()
}

/// `text` as Python's html.escape writes it with `quote`: each &, <, >, " and '.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            c => out.push(c),
        }
    }
    out
}

/// The path from the file `holder` to the file `value` in it names, as a release ships them both (`named`, by the
/// lab's path), with the separator `value` uses: of a relative path of a `Reference` to a path, or of a bare name
/// beside `holder`, so a name two result sets of an artifact share names the one in its own. None for a path from a
/// drive or the root, or one that names no file there.
fn relative(
    holder: &str,
    value: &[u8],
    r: &Reference,
    named: &HashMap<&str, &str>,
) -> Option<String> {
    let value = unescape(&String::from_utf8_lossy(value));
    let separator = if value.contains('\\') { '\\' } else { '/' };
    let bare = !value.is_empty() && !value.contains(['\\', '/', ':']);
    let stem_only = bare && !r.stem.is_empty() && !value.to_lowercase().ends_with(r.stem);
    let parts = relative_parts(&value)
        .filter(|_| r.path)
        .or_else(|| bare.then(|| vec![value.as_str()]))?;
    let mut lab: Vec<&str> = holder.split('/').collect();
    lab.pop();
    for part in parts {
        match part {
            "." => {}
            ".." => {
                lab.pop()?;
            }
            p => lab.push(p),
        }
    }
    let lab = lab.join("/");
    let own = named.get(lab.as_str()).or_else(|| {
        stem_only
            .then(|| named.get((lab + r.stem).as_str()))
            .flatten()
    })?;
    let own = if stem_only {
        own.strip_suffix(r.stem).unwrap_or(own)
    } else {
        own
    };
    let from: Vec<&str> = named.get(holder)?.split('/').collect();
    let to: Vec<&str> = own.split('/').collect();
    let shared = from[..from.len() - 1]
        .iter()
        .zip(&to)
        .take_while(|(a, b)| a == b)
        .count();
    let up = std::iter::repeat_n("..", from.len() - 1 - shared);
    Some(
        up.chain(to[shared..].iter().copied())
            .collect::<Vec<_>>()
            .join(&separator.to_string()),
    )
}

/// The parts of `value` when it is a relative path with a folder, such as `Methods\R.rdl`: None for a bare name, or
/// a path from a drive or the root.
fn relative_parts(value: &str) -> Option<Vec<&str>> {
    let parts: Vec<&str> = value.split(['\\', '/']).collect();
    (parts.len() > 1 && !parts[0].is_empty() && !parts[0].ends_with(':')).then_some(parts)
}

/// The lab's name of the file `value` names, by the path of a relative one with a folder that names no file the
/// artifact holds (`relative` gives one it holds), so it takes an unshipped name of its own; with its `stem`
/// extension, when it leaves it out.
fn target(value: &[u8], r: &Reference, own: &HashMap<String, String>) -> String {
    let mut name = unescape(&String::from_utf8_lossy(value));
    if r.path && relative_parts(&name).is_some() {
        return name.replace('\\', "/");
    }
    if r.path {
        name = name
            .replace('\\', "/")
            .rsplit('/')
            .next()
            .unwrap_or("")
            .to_owned();
    }
    if !r.stem.is_empty() && !own.contains_key(&name) && !name.to_lowercase().ends_with(r.stem) {
        name + r.stem
    } else {
        name
    }
}

/// An artifact's files under their own names (`names`, `own_paths`), with each name one of them gives another
/// (`Layout::references`) rewritten to that file's own: a file the artifact does not hold takes one too, unshipped_01
/// and so on, numbered by the lab's stems, in order, so an absent injection's .rx and .dx share one, unless the format
/// requires its name. And where each file changed, so an offset in it reads back in the lab's file. A name changes a
/// file's length, which only the files that hold references allow. The first of two files of one name in `names`
/// gives the name others name it by.
pub fn renamed<'a>(files: &[(&str, &'a [u8])], names: &[(String, String)]) -> Vec<Renamed<'a>> {
    let lab: Vec<&str> = names.iter().map(|(l, _)| l.as_str()).collect();
    let found = layout(&lab);
    let mut own: HashMap<String, String> = HashMap::new();
    for (l, new) in names {
        own.entry(name(l).to_owned())
            .or_insert_with(|| name(new).to_owned());
    }
    let named: HashMap<&str, &str> = names
        .iter()
        .map(|(l, n)| (l.as_str(), n.as_str()))
        .collect();
    let holders: Vec<Vec<&Reference>> = files
        .iter()
        .map(|(p, _)| {
            found
                .references
                .iter()
                .filter(|r| full(Some(r.holder), name(p)))
                .collect()
        })
        .collect();
    let mut absent = BTreeSet::new();
    for ((holder, data), refs) in files.iter().zip(&holders) {
        for r in refs {
            for m in r.pattern.captures_iter(data) {
                if relative(holder, &m[2], r, &named).is_some() {
                    continue;
                }
                let t = target(&m[2], r, &own);
                if !own.contains_key(&t) && !found.kept(&t) {
                    absent.insert(t);
                }
            }
        }
    }
    let stems: BTreeSet<&str> = absent.iter().map(|t| found.split(t).0).collect();
    let number: HashMap<&str, usize> = stems
        .into_iter()
        .enumerate()
        .map(|(n, s)| (s, n + 1))
        .collect();
    let unshipped: HashMap<&String, String> = absent
        .iter()
        .map(|t| {
            let (stem, ext) = found.split(t);
            (t, format!("unshipped_{:02}{ext}", number[stem]))
        })
        .collect();
    files
        .iter()
        .zip(&holders)
        .map(|(&(path, data), refs)| {
            let path_new = named.get(path).map_or(path, |n| n).to_owned();
            if refs.is_empty() {
                return Renamed {
                    path: path_new,
                    data: std::borrow::Cow::Borrowed(data),
                    edits: Vec::new(),
                };
            }
            let mut spans: Vec<(usize, usize, Vec<u8>)> = refs
                .iter()
                .flat_map(|r| {
                    r.pattern.captures_iter(data).map(|m| {
                        let g = m.get(2).map_or(0..0, |g| g.range());
                        if let Some(new) = relative(path, &data[g.clone()], r, &named) {
                            return (g.start, g.end, escape(&new).into_bytes());
                        }
                        let t = target(&data[g.clone()], r, &own);
                        let new = own
                            .get(&t)
                            .or_else(|| unshipped.get(&t))
                            .cloned()
                            .unwrap_or(t);
                        let bare = !r.stem.is_empty()
                            && !unescape(&String::from_utf8_lossy(&data[g.clone()]))
                                .to_lowercase()
                                .ends_with(r.stem);
                        let new = if bare {
                            new.strip_suffix(r.stem).unwrap_or(&new).to_owned()
                        } else {
                            new
                        };
                        (g.start, g.end, escape(&new).into_bytes())
                    })
                })
                .collect();
            spans.sort();
            let mut out = Vec::with_capacity(data.len());
            let (mut at, mut edits) = (0, Vec::new());
            for (start, end, new) in spans {
                out.extend_from_slice(&data[at..start]);
                out.extend_from_slice(&new);
                if end - start != new.len() {
                    edits.push(Edit {
                        at: start,
                        old: end - start,
                        new: new.len(),
                    });
                }
                at = end;
            }
            out.extend_from_slice(&data[at..]);
            Renamed {
                path: path_new,
                data: std::borrow::Cow::Owned(out),
                edits,
            }
        })
        .collect()
}

/// Each of `paths` a release would ship that holds a catalog number's shape, as the lab types one, known or not
/// (TBP-260160, TBP 260160, TRBP-260104), or one of `words` (`Words`, as a text file matches it): a known catalog
/// number or a chemist's name. A word of digits alone is not looked for, since our own names number files.
#[must_use]
pub fn named(paths: &[&str], words: &Words) -> Vec<String> {
    let mut found: Vec<String> = paths
        .iter()
        .filter(|p| {
            catalog(p)
                || words
                    .ranges(p.as_bytes(), p.as_bytes(), "utf-8", false)
                    .iter()
                    .any(|&(a, b)| !p.as_bytes()[a..b].iter().all(u8::is_ascii_digit))
        })
        .map(|p| (*p).to_owned())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    found.sort();
    found
}

/// Whether `text` holds a catalog number's shape: T and two or three capitals, then six digits, with at most a dash
/// and spaces between, after no letter or digit and before no digit.
fn catalog(text: &str) -> bool {
    let shape = pattern!(Regex, r"T[A-Z]{2,3}[ \t]*[-_－–—]?[ \t]*[0-9]{6}");
    let mut at = 0;
    while let Some(m) = shape.find_at(text, at) {
        let before = text[..m.start()].chars().next_back();
        let after = text[m.end()..].chars().next();
        if !before.is_some_and(|c| c.is_ascii_alphanumeric())
            && !after.is_some_and(|c| c.is_ascii_digit())
        {
            return true;
        }
        at = m.start() + 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_catalog_number_counts_only_with_its_boundaries() {
        assert!(catalog("x/TBP-260160/y") && catalog("TBP 260160") && catalog("TRBP-260104"));
        assert!(!catalog("XTBP-260160") && !catalog("TBP-2601601"));
    }

    #[test]
    fn a_path_python_names_names_the_same_parts() {
        assert_eq!(parts("a//b/./c"), ["a", "b", "c"]);
        assert_eq!(suffix("a.b.c"), ".c");
        assert_eq!(suffix(".hidden"), "");
        assert_eq!(escape("a&b'c\""), "a&amp;b&#x27;c&quot;");
    }

    /// A name a format keeps can be one our own names give another file, so the artifact is refused rather than
    /// one file shipped over another.
    #[test]
    fn an_artifact_whose_two_files_would_take_one_name_is_refused() {
        let mut found = layout(&["S-1.spa"]);
        found.kept = Some(Box::leak(Box::new(Regex::new("^spectrum.spa$").unwrap())));
        let refused =
            own_paths_by(&["S-1.spa", "spectrum.spa"], Some("omnic"), &found).unwrap_err();
        assert_eq!(
            (refused.cause, refused.paths),
            (
                SHARED,
                vec!["S-1.spa".to_owned(), "spectrum.spa".to_owned()]
            )
        );
    }
}

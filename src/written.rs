mod archive;
mod clean;
mod lcd;
/// Readings that show whether masking changed the data.
pub mod measure;
pub(crate) mod mnova_document;
mod patterns;
mod registry;

pub use crate::document::Encoding;
use crate::span::MaskedField;
use crate::{ole, openlab, thermo, waters};
pub(crate) use archive::compressed;
pub use archive::{pack, unpack};
pub use clean::{CleanFile, Found, clean};
use patterns::{ANDI, CHROMELEON, PERSONAL};
use regex::bytes::Regex;
pub use registry::{Content, Format, REPORTS, Role, contents, format_of, roles};
use registry::{place, reader};

/// Why [`clean`] does not give a masked copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
#[non_exhaustive]
pub enum Refusal {
    /// No reader knows the files.
    #[error("no reader knows its files")]
    NoReader,
    /// A reader gave a value at a wrong position.
    #[error("its reader gave a value where it does not sit")]
    Unplaced,
    /// A reader found values that it could not mask.
    #[error("its reader found values it could not mask")]
    Unmasked,
    /// A compressed file is damaged.
    #[error("a compressed file it holds is damaged, so no reader can decompress it")]
    Damaged,
    /// A reader cannot read the files.
    #[error("its reader cannot read it")]
    Unreadable,
    /// A reader cannot read a file after masking.
    #[error("its reader cannot read a file of the lab's that masking changed")]
    Unmeasured,
    /// A masked file does not fit its stream in a MestReNova document.
    #[error("a masked file no longer fits its stream in a MestReNova document")]
    TooTight,
    /// OpenLab methods refer to each other, so their MD5 sums do not settle.
    #[error("its OpenLab methods list each other, so no MD5 they give settles")]
    Unsettled,
    /// A masked member does not fit its slot in an OpenLab zip file.
    #[error("a masked member no longer fits its slot in an OpenLab zip")]
    NoSlot,
}

/// Error from the [`written`](self) functions.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// Masking is refused.
    #[error("{0}")]
    Refused(#[from] Refusal),
    /// A reader failed.
    #[error("{0}")]
    Instrument(#[from] crate::Error),
    /// An archive member is missing. It holds the member path.
    #[error("missing archive member: {0}")]
    MissingMember(String),
    /// No format has this name.
    #[error("unknown instrument format {0}")]
    UnknownFormat(String),
}

impl Error {
    fn refusal(&self) -> Refusal {
        match self {
            Self::Refused(refusal) => *refusal,
            Self::Instrument(crate::Error::Invalid {
                format: crate::VendorFormat::MestReNova,
                kind: crate::Kind::Corrupt,
                ..
            }) => Refusal::Damaged,
            _ => Refusal::Unreadable,
        }
    }
}

pub(crate) const fn mask_unit(encoding: Encoding) -> Option<[u8; 2]> {
    match encoding {
        Encoding::Utf16Le => Some([b'X', 0]),
        Encoding::Utf16Be => Some([0, b'X']),
        _ => None,
    }
}

/// A person field in a file.
#[derive(Debug)]
pub struct Located<'a> {
    /// Bytes just before the value. Empty when [`at`](Self::at) is set.
    pub before: &'a [u8],
    /// The value.
    pub value: &'a [u8],
    /// Bytes just after the value. Empty when [`at`](Self::at) is set.
    pub after: &'a [u8],
    /// Byte offset of the value. `None` when [`before`](Self::before) and [`after`](Self::after) locate it.
    pub at: Option<usize>,
    /// Text encoding of the value.
    pub encoding: Encoding,
}

impl<'a> Located<'a> {
    pub(crate) fn placed(data: &'a [u8], start: usize, end: usize, encoding: Encoding) -> Self {
        Self {
            before: &[],
            value: &data[start..end],
            after: &[],
            at: Some(start),
            encoding,
        }
    }

    fn masked(data: &'a [u8], field: MaskedField) -> Self {
        Self::placed(data, field.start, field.end, field.encoding)
    }

    fn unplaced(before: &'a [u8], value: &'a [u8], after: &'a [u8]) -> Self {
        Self {
            before,
            value,
            after,
            at: None,
            encoding: Encoding::Bytes,
        }
    }

    pub(super) fn starts(&self, data: &[u8]) -> Vec<usize> {
        if let Some(at) = self.at {
            return vec![at];
        }
        let needle = [self.before, self.value, self.after].concat();
        let finder = memchr::memmem::Finder::new(&needle);
        let mut out = Vec::new();
        let mut pos = 0;
        while let Some(at) = finder.find(&data[pos..]) {
            out.push(pos + at + self.before.len());
            pos += at + 1;
        }
        out
    }
}

fn personal_re() -> &'static Regex {
    pattern!(Regex, PERSONAL)
}

fn chromeleon(data: &[u8]) -> Vec<Located<'_>> {
    pattern!(Regex, CHROMELEON)
        .captures_iter(data)
        .map(|m| m.extract())
        .filter(|(_, [before, _, _])| personal_re().is_match(before))
        .map(|(_, [before, value, after])| Located::unplaced(before, value, after))
        .collect()
}

fn masked_fields(data: &[u8], fields: Vec<MaskedField>) -> Vec<Located<'_>> {
    fields
        .into_iter()
        .map(|f| Located::masked(data, f))
        .collect()
}

fn masshunter(
    data: &[u8],
    parse: fn(&[u8]) -> crate::Result<crate::masshunter::ParsedFile>,
) -> Result<Vec<Located<'_>>, Error> {
    Ok(masked_fields(data, parse(data)?.mask_spans))
}

fn andi(data: &[u8]) -> Result<Vec<Located<'_>>, Error> {
    let walk = crate::netcdf::Walk::new(data)?;
    let attrs: Vec<_> = walk
        .globals
        .iter()
        .chain(walk.vars.iter().flat_map(|v| &v.attrs))
        .filter(|a| a.nc_type == crate::netcdf::NcType::Char)
        .collect();
    Ok(ANDI
        .iter()
        .flat_map(|&name| attrs.iter().filter(move |a| a.name == name))
        .map(|a| {
            let end = a.value.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
            Located {
                before: &data[a.span.start..a.at],
                after: &a.value[end..],
                ..Located::placed(data, a.at, a.at + end, Encoding::Bytes)
            }
        })
        .collect())
}

fn bruker<'a>(path: &str, data: &'a [u8]) -> Result<Vec<Located<'a>>, Error> {
    let check_path = match place(path) {
        None => path,
        Some(_) => path
            .split_once('!')
            .and_then(|(_, rest)| rest.split_once('/'))
            .map_or(path, |(_, inner)| inner),
    };
    if matches!(
        Format::Bruker.role(&check_path.to_lowercase()),
        Some(Role::Signal | Role::Report)
    ) {
        return Ok(vec![]);
    }
    let parsed = crate::bruker::parse_file(path, data)?;
    let fields = crate::bruker::select_fields_to_mask(&parsed);
    let eol = |b: &u8| matches!(b, b'\n' | b'\r');
    Ok(fields
        .iter()
        .enumerate()
        .map(|(idx, f)| {
            let prev_end = idx.checked_sub(1).map_or(0, |i| fields[i].end.min(f.start));
            let next_start = fields
                .get(idx + 1)
                .map_or(data.len(), |n| n.start.max(f.end));
            let before = data[prev_end..f.start]
                .iter()
                .rposition(eol)
                .map_or(prev_end, |i| prev_end + i + 1);
            let line = &data[f.end..next_start];
            let mut after = line.iter().position(eol).unwrap_or(line.len());
            after += usize::from(line[after..].starts_with(b"\r"));
            after += usize::from(line[after..].starts_with(b"\n"));
            Located {
                before: &data[before..f.start],
                after: &data[f.end..f.end + after],
                ..Located::placed(data, f.start, f.end, Encoding::Bytes)
            }
        })
        .collect())
}

fn thermo<'a>(path: &str, data: &'a [u8]) -> Result<Vec<Located<'a>>, Error> {
    let doc = if path.ends_with(".sld") {
        thermo::ParsedThermo::Sld(Box::new(thermo::parse_sld_document(data)?))
    } else if path.ends_with(".raw") {
        thermo::ParsedThermo::Raw(Box::new(thermo::parse_raw_document(data)?))
    } else {
        thermo::parse_document(data)?
    };
    Ok(masked_fields(
        data,
        thermo::select_fields_to_mask(data, &doc),
    ))
}

fn uv<'a>(path: &str, data: &'a [u8]) -> Result<Vec<Located<'a>>, Error> {
    if ![".spe", ".sp2", ".sp3", ".sp4"]
        .iter()
        .any(|s| path.ends_with(s))
    {
        return Ok(Vec::new());
    }
    let doc = crate::uvspe::parse_document(data)?;
    Ok(masked_fields(
        data,
        crate::uvspe::select_fields_to_mask(&doc),
    ))
}

fn openlab_xml(data: &[u8]) -> bool {
    pattern!(Regex, r"(?-u)\A(?:(?:\xef\xbb\xbf)?[ \t\r\n]*<|(?:\xff\xfe)?(?:[ \t\r\n]\x00)*<\x00|(?:\xfe\xff)?(?:\x00[ \t\r\n])*\x00<)")
        .is_match(data)
}

fn chemstation_login<'a>(name: &str, data: &'a [u8]) -> Result<Vec<Located<'a>>, Error> {
    let (span, login) =
        crate::chemstation::login_179(data).map_err(|e| e.in_file(name.to_owned()))?;
    Ok(if openlab::login(&login) {
        vec![Located::placed(
            data,
            span.start,
            span.end,
            Encoding::Utf16Le,
        )]
    } else {
        Vec::new()
    })
}

fn openlab<'a>(name: &str, data: &'a [u8]) -> Result<Vec<Located<'a>>, Error> {
    if openlab_unread(name) {
        Ok(vec![])
    } else if name.ends_with(".ch") {
        chemstation_login(name, data)
    } else if openlab_xml(data) {
        openlab::written_values(data)
    } else {
        Ok(Vec::new())
    }
}

fn waters_written<'a>(name: &str, data: &'a [u8]) -> Result<Vec<Located<'a>>, Error> {
    if !name.ends_with("_header.txt") && !name.ends_with("_extern.inf") {
        return Ok(Vec::new());
    }
    let parsed = waters::parse_file(name, data)?;
    Ok(masked_fields(data, waters::select_fields_to_mask(&parsed)))
}

fn openlab_unread(name: &str) -> bool {
    name.ends_with(".chk") || Format::OpenLab.zipped().is_some_and(|z| z.is_match(name))
}

/// Finds the person fields of one file.
///
/// # Errors
///
/// Returns [`Error`] when the reader of `format` cannot read `data`.
pub fn read<'a>(format: Format, path: &str, data: &'a [u8]) -> Result<Vec<Located<'a>>, Error> {
    let name = path.to_lowercase();
    let mut out = match format {
        Format::Andi if name.ends_with(".cdf") => andi(data)?,
        Format::Shimadzu if name.ends_with(".lcd") => lcd::read(data)?,
        Format::Bruker => bruker(&name, data)?,
        Format::Waters => waters_written(&name, data)?,
        Format::MassHunter if name.ends_with(".xml") => {
            masshunter(data, crate::masshunter::parse_xml_file)?
        }
        Format::MassHunter if name.ends_with("qualresult.bin") => {
            masshunter(data, crate::masshunter::parse_qual_result)?
        }
        Format::Chromeleon if name.ends_with("header.xml") || name.ends_with(".cmd") => {
            chromeleon(data)
        }
        Format::Thermo if name.ends_with(".raw") || name.ends_with(".sld") => thermo(&name, data)?,
        Format::Chromeleon if data.starts_with(thermo::MAGIC) => thermo(&name, data)?,
        Format::Uv => uv(&name, data)?,
        Format::OpenLab => openlab(&name, data)?,
        Format::Mnova if place(path).is_some() => bruker(&name, data)?,
        Format::Mnova if name.ends_with(".mnova") => mnova_document::read(data)?,
        _ => Vec::new(),
    };
    out.retain(|v| v.value.iter().any(|b| !b" \0".contains(b)));
    Ok(out)
}

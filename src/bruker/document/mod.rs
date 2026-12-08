//! The full Bruker TopSpin NMR measurement of one experiment directory, decoded into one typed document on the shared
//! contract of [`crate::document`].
//!
//! [`read_document`] reads every file of the folder. It decodes the acquired `fid` or `ser`, every processed spectrum
//! under every `pdata/<procno>` (`1r`, `1i`, `2rr`, `2ri`, `2ir`, `2ii`, and the 3D `3rrr` to `3iii`), and the
//! acquisition and processing parameters the measurement needs, from `acqus`, `acqu2s`, `acqu3s`, `procs`, `proc2s`
//! and `proc3s`, read through the byte-complete parser in `jcamp.rs` ([`super::params`]). Every other file, and every
//! file it refuses, is a [`DroppedFile`] covering the whole file, with why. One refused file does not lose the rest.
//! [`ALLOWED_DROPPED`] names each file the reader may drop, with its reason; any other dropped file fails coverage
//! ([`BrukerDocument::uncovered`]). A file is named by its position in the list the reader was given
//! ([`FileIndex`]), never by its path, which can be lab text.
//!
//! Every byte of a file the document holds is a field, a text slot or a dropped region ([`Document`]):
//!
//! - a number the instrument measured or set is a [`Scalar`] of its quantity, with its unit and [`Domain`], and its bytes are
//!   [`FieldKind::Number`]. A number spelled other than the one way `params::spelled_number` accepts refuses its file, so no
//!   flip of one of its bytes reads as the same value, and a scalar outside its domain refuses its file;
//! - a value from a sourced closed table of `constants.rs` ([`Named::Constant`]), a flag, and `AQ_mod` are constants;
//! - lab text is a [`TextSlot`], whose bytes are in the [`ReviewTexts`] beside the document: a string outside its
//!   table, the name of a key `jcamp.rs` does not know, an identifier written as a number (`HOLDER`, `EXPNO`), a `$$`
//!   login or path, and the `title` file;
//! - the points of `fid`, `ser` and each processed spectrum are measured values;
//! - everything else is structure a writer recomputes: `##` framing, keys, `=`, `<` and `>`, whitespace, `(0..N)`
//!   counts, `##END=`, `$$ hash MD5` checksum lines, the counts and storage codes that size the points (`TD`, `SI`,
//!   `BYTORDA`, `DTYPA`, `BYTORDP`, `DTYPP`) when a signal file the document holds checks them, and the zeros
//!   padding each acquired row. A row whose padding is not all zero refuses the `fid` or `ser`.
//!
//! The document keeps the samples as stored, beside the factor that scales them to the vendor's intensity, `2^NC`
//! (acquired) or `2^NC_proc` (processed), which [`Storage::factor`] gives. The reader refuses a point that the scaling
//! does not keep exactly, or that is not a finite number, so each scaled value maps back to its stored bits. It does not shift the FID by its digital filter's group delay (`GRPDLY`), apodize, or phase it: the group
//! delay is a number in the document for whoever does.
//!
//! [`Document::measurements`] builds the neutral NMR measurement: a [`doc::NmrExperiment`] for a 1D experiment, its
//! FID, complex or real, and each 1D processed spectrum; a [`doc::NmrNd`] for a 2D experiment, its `ser` and each
//! processed spectrum with two axes. [`Document::withheld`] names each FID or spectrum the document
//! holds that no measurement does, with why, from the gaps in `gaps.rs`.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::Path;

use super::constants::{
    AU_PROGRAMS, DECOUPLING_PROGRAMS, JCAMP_HEADERS, NUCLEI, PARAMETER_SETS,
    PROCESSING_AU_PROGRAMS, PULSE_PROGRAMS, SCALING_REGION_FILES, SHAPES, SOLVENTS, sourced,
};
use super::params::{Item, Params, Raw, Value as Raw0, grammar_value};
use super::types::StringRole;
use super::{ByteOrder, PdataType, decode_samples};
use crate::document::{
    self as doc, AllowedDrop, AllowedWithheldMeasurement, Counts, Decoded, Document, Domain,
    Dropped, Encoding, Entry, Field, FieldKind, FileIndex, Grammar, Measurement, Nucleus,
    PulseProgram, Quantity, Region, ReviewTexts, Scalar, Solvent, Text, Unit, WithheldMeasurement,
};
use crate::error::{InstrumentError, Result};

mod dropped;
mod gaps;
mod getters;
mod layout;
mod model;
mod neutral;
mod number;
mod signal;

pub use dropped::*;
pub use gaps::*;
use getters::*;
use layout::*;
pub use model::*;
pub use number::*;
use signal::*;

/// The full measurement of one Bruker TopSpin experiment directory.
///
/// `PartialEq` compares what the document holds: the acquisition, the signal, the processings and each parameter
/// file's parameters, numbers and points by their bits. It ignores where values lie, every text slot (a slot equals
/// no slot, and a slot among a parameter's values equals `<>`), how each `pdata` folder is numbered (only their
/// order), how a processed spectrum is tiled, and the files the document drops.
#[derive(Debug, Clone)]
pub struct BrukerDocument {
    /// From `acqus` and its indirect dimensions, when the experiment holds an `acqus` the reader reads.
    pub acquisition: Option<Acquisition>,
    /// The acquired `fid` or `ser`, when the experiment holds one the reader reads.
    pub fid: Option<Fid>,
    /// Every `pdata/<procno>` with a `procs` the reader reads, in procno order.
    pub processings: Vec<Processing>,
    /// Every parameter file read.
    pub parameter_files: Vec<ParameterFile>,
    /// Every other file of the folder, whole, with why, in the order the reader was given them.
    pub dropped_files: Vec<DroppedFile>,
    fields: Vec<Field>,
    texts: Vec<Text>,
    dropped: Vec<Dropped>,
}

impl PartialEq for BrukerDocument {
    fn eq(&self, other: &Self) -> bool {
        let (a, b) = (self.compared(), other.compared());
        a.acquisition == b.acquisition
            && a.fid == b.fid
            && a.processings == b.processings
            && a.parameter_files == b.parameter_files
    }
}

/// What a text slot or a vendor name holds for comparison: a constant, or nothing, since a slot's text is the lab's and
/// a slot a writer blanks may read back as no slot at all.
fn compared_named(n: &mut Option<Named>) {
    if matches!(n, Some(Named::Text(_))) {
        *n = None;
    }
}

impl BrukerDocument {
    /// A copy that holds only what [`PartialEq`] compares: no text slot, a `Named` text as no value, an empty string
    /// in place of a slot among a parameter's values, each `pdata` folder numbered by its rank from 1, and each
    /// processing axis untiled, so a tiled and an untiled spectrum with the same points compare equal.
    fn compared(&self) -> Self {
        let mut doc = self.clone();
        let mut procnos: Vec<u32> = doc.processings.iter().map(|p| p.procno).collect();
        procnos.extend(doc.parameter_files.iter().filter_map(|f| f.procno));
        procnos.sort_unstable();
        procnos.dedup();
        let rank = |procno: u32| {
            procnos
                .iter()
                .position(|&p| p == procno)
                .and_then(|i| u32::try_from(i + 1).ok())
                .unwrap_or(procno)
        };
        if let Some(a) = doc.acquisition.as_mut() {
            a.instrument = None;
            a.data_path = None;
            compared_named(&mut a.pulse_program);
            compared_named(&mut a.solvent);
            for axis in &mut a.axes {
                compared_named(&mut axis.nucleus);
            }
        }
        for p in &mut doc.processings {
            p.procno = rank(p.procno);
            p.title = None;
            for axis in &mut p.axes {
                axis.submatrix = axis.si;
                compared_named(&mut axis.nucleus);
            }
        }
        doc.processings.sort_by_key(|p| p.procno);
        for f in &mut doc.parameter_files {
            f.procno = f.procno.map(rank);
            for parameter in &mut f.parameters {
                for value in &mut parameter.values {
                    if matches!(value, ParameterValue::Named(Named::Text(_))) {
                        *value = ParameterValue::Empty;
                    }
                }
            }
        }
        doc.parameter_files.sort_by_key(|f| (f.procno, f.name));
        doc
    }
}

impl BrukerDocument {
    /// The processing in the `pdata` folder numbered `procno`.
    #[must_use]
    pub fn processing(&self, procno: u32) -> Option<&Processing> {
        self.processings.iter().find(|p| p.procno == procno)
    }

    /// The parameter file `name` (`acqus`, `procs`) of `procno`, or of the acquisition for `None`.
    #[must_use]
    pub fn parameter_file(&self, name: &str, procno: Option<u32>) -> Option<&ParameterFile> {
        self.parameter_files
            .iter()
            .find(|f| f.name == name && f.procno == procno)
    }

    /// The files that fail coverage: each the reader refused, and each it did not decode that [`ALLOWED_DROPPED`] does
    /// not name.
    #[must_use]
    pub fn uncovered(&self) -> Vec<&DroppedFile> {
        self.dropped_files
            .iter()
            .filter(|f| f.allowed.is_none())
            .collect()
    }

    /// Why the file at position `file` of the list the reader was given is not in the document, when it is not.
    #[must_use]
    pub fn dropped_file(&self, file: FileIndex) -> Option<&DropReason> {
        self.dropped_files
            .iter()
            .find(|f| f.file == file)
            .map(|f| &f.reason)
    }
}

impl Document for BrukerDocument {
    const ALLOWED_DROPPED: &'static [AllowedDrop] = ALLOWED_DROPPED;

    fn fields(&self) -> Vec<Field> {
        self.fields.clone()
    }

    fn text_slots(&self) -> Vec<Text> {
        self.texts.clone()
    }

    fn dropped(&self) -> Vec<Dropped> {
        self.dropped.clone()
    }

    fn measurements(&self) -> Vec<Measurement> {
        self.neutral().measurement.into_iter().collect()
    }

    const ALLOWED_WITHHELD: &'static [AllowedWithheldMeasurement] = ALLOWED_WITHHELD;

    /// Each FID or spectrum the document holds that no measurement does, with the gap that withholds it.
    /// [`Document::measurements`] and this together account for every FID and spectrum, a multidimensional spectrum
    /// once for each part.
    fn withheld(&self) -> Vec<WithheldMeasurement> {
        self.neutral().withheld
    }
}

/// Decodes one experiment directory, given as every file's path relative to it (such as `acqus`, `fid` or
/// `pdata/1/1r`; case and `\` separators do not matter) and its bytes. `files[i]` is [`FileIndex`] `i`. Returns the
/// document and, beside it, the review store of every text slot's bytes. Fails only when the folder holds no `acqus`
/// and no `pdata/<procno>/procs` it can read.
pub fn read_document(files: &[(&str, &[u8])]) -> Result<Decoded<BrukerDocument>> {
    let mut folder = Folder {
        files: BTreeMap::new(),
        dropped: Vec::new(),
    };
    for (i, &(path, data)) in files.iter().enumerate() {
        let index = FileIndex(
            u32::try_from(i)
                .map_err(|_| fault("an experiment", "more files than a u32 counts", ""))?,
        );
        let file = File { index, data };
        match folder.files.entry(normalize(path)) {
            std::collections::btree_map::Entry::Occupied(_) => folder.refuse(
                file,
                &fault("an experiment", "a second file at the same path", ""),
            ),
            std::collections::btree_map::Entry::Vacant(v) => {
                v.insert(file);
            }
        }
    }
    let mut map = Map::default();
    let mut parameter_files = Vec::new();

    let acqus = read_params(&mut folder, "acqus");
    let acqu2s = read_params(&mut folder, "acqu2s");
    let acqu3s = acqu2s
        .as_ref()
        .and_then(|_| read_params(&mut folder, "acqu3s"));
    let acqu = folder.files.get("acqu").map(|f| f.data);

    let acquisition = {
        let indirect: Vec<&Read<'_>> = acqu2s.iter().chain(acqu3s.iter()).collect();
        match &acqus {
            Some(r) => match acquisition(r, &indirect) {
                Ok(a) => Some(a),
                Err(e) => {
                    folder.refuse(r.file, &e);
                    None
                }
            },
            None => None,
        }
    };

    let mut fid = None;
    for (name, kind) in [("fid", FidKind::Fid), ("ser", FidKind::Ser)] {
        let Some(file) = folder.take(name) else {
            continue;
        };
        if fid.is_some() {
            folder.refuse(file, &fault("an experiment", "both a fid and a ser", ""));
            continue;
        }
        let readable = acqus.as_ref().filter(|_| acquisition.is_some());
        let indirect: Vec<&Read<'_>> = if kind == FidKind::Ser {
            acqu2s.iter().chain(acqu3s.iter()).collect()
        } else {
            Vec::new()
        };
        let mode = acquisition.as_ref().and_then(|a| a.acquisition_mode);
        match decode_fid(kind, file, readable, &indirect, acqu, mode) {
            Ok((f, layout)) => {
                map.commit(layout, file.data);
                fid = Some(f);
            }
            Err(e) => folder.refuse(file, &e),
        }
    }

    if let Some(r) = acqus
        && acquisition.is_some()
    {
        let checked: &[&str] = if fid.is_some() {
            &["TD", "BYTORDA", "DTYPA"]
        } else {
            &[]
        };
        parameter_files.push(r.finish("acqus", None, checked, &mut map)?);
    }
    let ser = fid.as_ref().is_some_and(|f| f.kind == FidKind::Ser);
    for (name, entry) in [("acqu2s", acqu2s), ("acqu3s", acqu3s)] {
        if let Some(r) = entry {
            let checked: &[&str] = if ser { &["TD"] } else { &[] };
            parameter_files.push(r.finish(name, None, checked, &mut map)?);
        }
    }

    let mut procnos: Vec<u32> = folder
        .files
        .keys()
        .filter_map(|k| {
            let rest = k.strip_prefix("pdata/")?;
            let (procno, name) = rest.split_once('/')?;
            (!name.contains('/')
                && !procno.is_empty()
                && procno.bytes().all(|b| b.is_ascii_digit()))
            .then(|| procno.parse().ok())
            .flatten()
        })
        .collect();
    procnos.sort_unstable();
    procnos.dedup();

    let mut processings = Vec::new();
    for procno in procnos {
        if let Some(p) = processing(&mut folder, procno, &mut parameter_files, &mut map)? {
            processings.push(p);
        }
    }

    if acquisition.is_none() && processings.is_empty() && fid.is_none() {
        if let Some(DropReason::Refused(reason)) = folder.dropped.first().map(|f| &f.reason) {
            return Err(InstrumentError::InvalidBruker(reason.clone()));
        }
        return Err(fault(
            "an experiment",
            "no acqus and no pdata procs the reader reads",
            "",
        ));
    }
    let mut dropped_files = folder.dropped;
    for (path, file) in folder.files {
        dropped_files.push(DroppedFile {
            file: file.index,
            length: file.data.len(),
            reason: DropReason::NotDecoded,
            allowed: allowed_entry(&path).map(|a| a.name),
        });
    }
    dropped_files.sort_by_key(|f| f.file);
    for f in &dropped_files {
        if f.length > 0 {
            map.dropped.push(Dropped {
                region: region(f.file, 0, f.length),
                name: match (&f.reason, f.allowed) {
                    (DropReason::NotDecoded, Some(name)) => name,
                    (DropReason::NotDecoded, None) => UNNAMED_FILE,
                    (DropReason::Refused(_), _) => REFUSED_FILE,
                },
            });
        }
    }
    Ok(Decoded {
        document: BrukerDocument {
            acquisition,
            fid,
            processings,
            parameter_files,
            dropped_files,
            fields: map.fields,
            texts: map.texts,
            dropped: map.dropped,
        },
        review: map.review,
    })
}

/// Reads every file under the experiment directory at `exp_dir` (the one holding `acqus` and `pdata`) and decodes it
/// ([`read_document`]). Returns each file's path relative to `exp_dir`, in the order the reader was given them, beside
/// what it read.
pub fn read_document_dir(exp_dir: &Path) -> Result<(Vec<String>, Decoded<BrukerDocument>)> {
    let mut owned: Vec<(String, Vec<u8>)> = Vec::new();
    let mut pending = vec![(exp_dir.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = pending.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = format!("{prefix}{name}");
            let kind = entry.file_type()?;
            if kind.is_dir() {
                pending.push((entry.path(), format!("{path}/")));
            } else if kind.is_file() {
                owned.push((path, std::fs::read(entry.path())?));
            }
        }
    }
    let files: Vec<(&str, &[u8])> = owned
        .iter()
        .map(|(p, b)| (p.as_str(), b.as_slice()))
        .collect();
    let decoded = read_document(&files)?;
    Ok((owned.into_iter().map(|(p, _)| p).collect(), decoded))
}

fn fault(file: &str, reason: &str, detail: &str) -> InstrumentError {
    InstrumentError::InvalidBruker(if detail.is_empty() {
        format!("{reason} in {file}")
    } else {
        format!("{reason} in {file}: {detail}")
    })
}

fn error_text(e: &InstrumentError) -> String {
    match e {
        InstrumentError::InvalidBruker(s) => s.clone(),
        other => other.to_string(),
    }
}

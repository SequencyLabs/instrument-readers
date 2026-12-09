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

#[derive(Debug, Clone)]
pub struct BrukerDocument {
    pub acquisition: Option<Acquisition>,
    pub fid: Option<Fid>,
    pub processings: Vec<Processing>,
    pub parameter_files: Vec<ParameterFile>,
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

fn compared_named(n: &mut Option<Named>) {
    if matches!(n, Some(Named::Text(_))) {
        *n = None;
    }
}

impl BrukerDocument {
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
    #[must_use]
    pub fn processing(&self, procno: u32) -> Option<&Processing> {
        self.processings.iter().find(|p| p.procno == procno)
    }

    #[must_use]
    pub fn parameter_file(&self, name: &str, procno: Option<u32>) -> Option<&ParameterFile> {
        self.parameter_files
            .iter()
            .find(|f| f.name == name && f.procno == procno)
    }

    #[must_use]
    pub fn uncovered(&self) -> Vec<&DroppedFile> {
        self.dropped_files
            .iter()
            .filter(|f| f.allowed.is_none())
            .collect()
    }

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

    fn withheld(&self) -> Vec<WithheldMeasurement> {
        self.neutral().withheld
    }
}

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

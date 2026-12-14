use std::collections::BTreeMap;

use super::constants::{NUCLEI, PULSE_PROGRAMS, SOLVENTS, sourced};
use super::jcamp::{acqus_dir, timestamp_prefix_len};
use super::params::{Item, Param, Params, Raw, fault, key_fault};
use super::types::StringRole;
use crate::bruker::bad;
use crate::document::{
    self as doc, Domain, Encoding, FileIndex, Grammar, Nucleus, PulseProgram, Quantity, Scalar,
    Solvent,
};
use crate::error::{Error, Kind, Result};

mod getters;
mod layout;
mod model;
mod neutral;
mod number;
mod signal;

use getters::*;
use layout::*;
pub(crate) use model::*;
pub(crate) use number::*;
use signal::*;

#[derive(Debug)]
pub(crate) struct BrukerDocument {
    pub(crate) acquisition: Option<Acquisition>,
    pub(crate) fid: Option<Fid>,
    pub(crate) processings: Vec<Processing>,
    pub(crate) parameter_files: Vec<ParameterFile>,
    pub(crate) refused: Vec<Refused>,
}

impl BrukerDocument {
    #[must_use]
    pub(crate) fn processing(&self, procno: u32) -> Option<&Processing> {
        self.processings.iter().find(|p| p.procno == procno)
    }

    #[must_use]
    pub(crate) fn parameter_file(&self, name: &str, procno: Option<u32>) -> Option<&ParameterFile> {
        self.parameter_files
            .iter()
            .find(|f| f.name == name && f.procno == procno)
    }
}

pub(crate) fn read_document(files: &[(&str, &[u8])]) -> crate::Result<BrukerDocument> {
    let mut folder = Folder::default();
    for (i, &(path, data)) in files.iter().enumerate() {
        let index = FileIndex(
            u32::try_from(i).map_err(|_| bad(Kind::malformed("more files than a u32 counts")))?,
        );
        let file = File { index, data };
        match folder.files.entry(normalize(path)) {
            std::collections::btree_map::Entry::Occupied(_) => {
                folder.refuse(file, bad(Kind::malformed("a second file at the same path")));
            }
            std::collections::btree_map::Entry::Vacant(v) => {
                v.insert(file);
            }
        }
    }
    let mut parameter_files = Vec::new();

    let mut acqus = folder.read("acqus", "acqus");
    let mut acqu2s = folder.read("acqu2s", "acqu2s");
    let mut acqu3s = acqu2s
        .as_ref()
        .and_then(|_| folder.read("acqu3s", "acqu3s"));
    let acqu = folder.files.get("acqu").map(|f| f.data);

    let acquisition = {
        let mut indirect: Vec<&mut Read<'_>> = acqu2s.iter_mut().chain(acqu3s.iter_mut()).collect();
        match &mut acqus {
            Some(r) => match acquisition(r, &mut indirect) {
                Ok(a) => Some(a),
                Err(e) => {
                    folder.refuse(r.file, e);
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
            folder.refuse(file, bad(Kind::malformed("both a fid and a ser")));
            continue;
        }
        let readable = acqus.as_mut().filter(|_| acquisition.is_some());
        let mut indirect: Vec<&mut Read<'_>> = if kind == FidKind::Ser {
            acqu2s.iter_mut().chain(acqu3s.iter_mut()).collect()
        } else {
            Vec::new()
        };
        let mode = acquisition.as_ref().and_then(|a| a.acquisition_mode);
        match decode_fid(kind, file, readable, &mut indirect, acqu, mode) {
            Ok(f) => fid = Some(f),
            Err(e) => folder.refuse(file, e),
        }
    }

    if let Some(r) = acqus
        && acquisition.is_some()
    {
        parameter_files.push(r.finish("acqus", None)?);
    }
    for (name, entry) in [("acqu2s", acqu2s), ("acqu3s", acqu3s)] {
        if let Some(r) = entry {
            parameter_files.push(r.finish(name, None)?);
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
        let (rest, pdata) = processing(folder.split_off(&format!("pdata/{procno}/")), procno)?;
        folder.absorb(rest);
        if let Some(pdata) = pdata {
            parameter_files.extend(pdata.parameter_files);
            processings.push(pdata.processing);
        }
    }

    if acquisition.is_none() && processings.is_empty() && fid.is_none() {
        return Err(match folder.dropped.into_iter().next() {
            Some(refused) => refused.error,
            None => bad(Kind::missing("acqus or pdata procs the reader reads")),
        });
    }
    let mut refused = folder.dropped;
    refused.sort_by_key(|f| f.file);
    Ok(BrukerDocument {
        acquisition,
        fid,
        processings,
        parameter_files,
        refused,
    })
}

fn missing(file: &str, key: &str) -> Error {
    bad(Kind::missing(key.to_owned())).in_file(file.to_owned())
}

fn normalize(path: &str) -> String {
    path.replace('\\', "/")
        .split('/')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("/")
        .to_ascii_lowercase()
}

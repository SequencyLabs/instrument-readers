//! The Bruker TopSpin document reader decodes every acquired and processed point, and its counts equal the counts the
//! fixtures' own parameter files declare. Every fixture is synthetic.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use sequency_instruments::bruker::document::{
    ALLOWED_DROPPED, AcquisitionMode, BrukerDocument, Complex, DropReason, Fid, FidKind, Key,
    Named, Parameter, ParameterFile, ParameterValue, Part, Points, TdSource, Temperature, TextSlot,
    Timestamp, allowed_drop, read_document, read_document_dir,
};
use sequency_instruments::bruker::{ByteOrder, PdataType};
use sequency_instruments::document::{
    Decoded, Document, Encoding, FileIndex, Quantity, Region, ReviewTexts, Scalar, Unit, Value,
};

mod params;
mod signal;

/// 1D `acqus`: `TD` 200 (not a whole 1024-byte row of `i32`), little-endian `i32`, `NC` 2.
const ACQUS_1D: &str = "##TITLE= Parameter file, TopSpin 4.5.0\n\
##$AQ_mod= 3\n##$BF1= 600.13\n##$BYTORDA= 0\n##$D= (0..3)\n0 1.5 0.002 0\n##$DATE= 1780000000\n\
##$DECIM= 1664\n##$DIGMOD= 1\n##$DS= 2\n##$DSPFVS= 20\n##$DTYPA= 0\n##$GRPDLY= 67.98\n##$INSTRUM= <spect>\n\
##$NC= 2\n##$NS= 16\n##$NUC1= <1H>\n##$O1= 3700.5\n##$PULPROG= <zg30>\n##$RG= 101\n##$SFO1= 600.1337005\n\
##$SOLVENT= <CDCl3>\n##$SW= 20.5\n##$SW_h= 12335.5\n##$TD= 200\n##$TE= 298.1\n##END=\n";

const PROCS_1D_LE_INT: &str = "##$AXNUC= <1H>\n##$BYTORDP= 0\n##$DTYPP= 0\n##$NC_proc= -1\n\
##$OFFSET= 12.5\n##$SF= 600.13\n##$SI= 8\n##$SW_p= 12335.5\n##$XDIM= 0\n##END=\n";

const PROCS_1D_BE_F64: &str = "##$AXNUC= <1H>\n##$BYTORDP= 1\n##$DTYPP= 2\n##$NC_proc= 0\n\
##$OFFSET= 12.5\n##$SF= 600.13\n##$SI= 4\n##$SW_p= 12335.5\n##$XDIM= 4\n##END=\n";

fn i32_le(values: impl IntoIterator<Item = i32>) -> Vec<u8> {
    values.into_iter().flat_map(i32::to_le_bytes).collect()
}

fn f64_be(values: impl IntoIterator<Item = f64>) -> Vec<u8> {
    values.into_iter().flat_map(f64::to_be_bytes).collect()
}

/// A 1D experiment: a padded `fid`, two procnos, one of them big-endian `f64`.
fn one_d() -> Vec<(&'static str, Vec<u8>)> {
    let mut fid = i32_le(0..200);
    fid.resize(1024, 0);
    vec![
        ("acqus", ACQUS_1D.as_bytes().to_vec()),
        ("fid", fid),
        ("pdata/1/procs", PROCS_1D_LE_INT.as_bytes().to_vec()),
        ("pdata/1/1r", i32_le([2, 4, 6, 8, 10, 12, 14, 16])),
        ("pdata/1/1i", i32_le([-2, -4, -6, -8, -10, -12, -14, -16])),
        ("pdata/1/title", b"a title\n".to_vec()),
        ("pdata/2/procs", PROCS_1D_BE_F64.as_bytes().to_vec()),
        ("pdata/2/1r", f64_be([0.5, -1.25, 3.0, 1e9])),
        ("pdata/2/auditp.txt", b"ignored".to_vec()),
        ("audita.txt", b"ignored".to_vec()),
    ]
}

fn decoded(files: &[(&str, Vec<u8>)]) -> sequency_instruments::Result<Decoded<BrukerDocument>> {
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(p, b)| (*p, b.as_slice())).collect();
    read_document(&refs)
}

fn read(files: &[(&str, Vec<u8>)]) -> sequency_instruments::Result<BrukerDocument> {
    decoded(files).map(|d| d.document)
}

/// A slot's text, from the review store.
fn slot(review: &ReviewTexts, t: Option<&TextSlot>) -> Option<String> {
    t.and_then(|t| t.value(review)).map(|v| v.into_owned())
}

/// Each value as `text:`, `const:`, `num:`, `flag:`, `stamp:` or `empty`, with lab text from the review store.
fn show(review: &ReviewTexts, values: &[ParameterValue]) -> Vec<String> {
    values
        .iter()
        .map(|v| match v {
            ParameterValue::Named(Named::Text(t)) => {
                format!("text:{}", slot(review, Some(t)).unwrap())
            }
            ParameterValue::Named(Named::Constant(c)) => format!("const:{c}"),
            ParameterValue::Whole(n) => format!("num:{:?}", n.value()),
            ParameterValue::Real(n) => format!("num:{:?}", n.value()),
            ParameterValue::Flag(f) => format!("flag:{f}"),
            ParameterValue::Timestamp(t) => format!("stamp:{}", t.to_seconds_string()),
            ParameterValue::Empty => "empty".to_owned(),
        })
        .collect()
}

/// The encoding of the text slot that is the first of `values`.
fn encoding_of(values: &[ParameterValue]) -> Encoding {
    match values.first() {
        Some(ParameterValue::Named(Named::Text(t))) => t.0.encoding(),
        other => panic!("not a text slot: {other:?}"),
    }
}

/// The parameter of `file` keyed `key`, whether `jcamp.rs` knows the key or its name is a text slot.
fn param<'a>(review: &ReviewTexts, file: &'a ParameterFile, key: &str) -> Option<&'a Parameter> {
    file.parameters.iter().find(|p| match &p.key {
        Key::Vendor(k) => k == key,
        Key::Text(t) => slot(review, Some(t)).as_deref() == key.strip_prefix('$'),
    })
}

fn complex(fid: &Fid) -> &[Complex] {
    match &fid.points {
        Points::Complex(p) => p,
        Points::Real(_) => panic!("real points"),
    }
}

/// Why the reader refused a file of `files`, from the error when nothing reads, else from the file's dropped entry.
fn refusal(files: &[(&str, Vec<u8>)]) -> String {
    match read(files) {
        Err(e) => e.to_string(),
        Ok(doc) => doc
            .dropped_files
            .iter()
            .filter_map(|f| match &f.reason {
                DropReason::Refused(r) => Some(r.clone()),
                DropReason::NotDecoded => None,
            })
            .collect::<Vec<_>>()
            .join("; "),
    }
}

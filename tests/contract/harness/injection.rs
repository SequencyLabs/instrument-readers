//! The injection check: probes planted at every offset must not survive in either writer's output, outside held
//! values.

use std::fmt::Write as _;

use sequency_instruments::document::{
    Counts, Decoded, Document, FieldKind, FileIndex, Measurement, Region,
};

use super::{Files, Format, Tally, count_gaps, wholly_in, withheld_counts, writer_gaps};

/// A string a lab file could hold, and the encoding it is planted in.
pub struct Probe {
    pub text: &'static str,
    pub planted: Vec<u8>,
}

fn gbk(text: &str) -> Vec<u8> {
    encoding_rs::GBK.encode(text).0.into_owned()
}

fn utf16(text: &str, be: bool) -> Vec<u8> {
    text.encode_utf16()
        .flat_map(|u| if be { u.to_be_bytes() } else { u.to_le_bytes() })
        .collect()
}

/// The probes: a name, a notebook code, Chinese in UTF-8, GBK and UTF-16, and full-width digits. Each is at least four
/// bytes and holds no zero byte. The shortest, two characters in GBK, is four bytes, so a slot of four bytes is probed.
pub fn probes() -> Vec<Probe> {
    let chinese = "张伟实验";
    vec![
        Probe {
            text: "张伟",
            planted: gbk("张伟"),
        },
        Probe {
            text: "Zhang Wei",
            planted: b"Zhang Wei".to_vec(),
        },
        Probe {
            text: "NB-2401-A",
            planted: b"NB-2401-A".to_vec(),
        },
        Probe {
            text: chinese,
            planted: chinese.as_bytes().to_vec(),
        },
        Probe {
            text: chinese,
            planted: gbk(chinese),
        },
        Probe {
            text: chinese,
            planted: utf16(chinese, false),
        },
        Probe {
            text: "１２３４",
            planted: "１２３４".as_bytes().to_vec(),
        },
    ]
}

/// The byte strings that would show a probe survived: its planted bytes, and its text in UTF-8, UTF-16 and GBK, so a
/// writer that decodes and re-encodes a value is caught too.
fn witnesses(p: &Probe) -> Vec<Vec<u8>> {
    let mut out = vec![
        p.planted.clone(),
        p.text.as_bytes().to_vec(),
        utf16(p.text, false),
        utf16(p.text, true),
        gbk(p.text),
    ];
    out.sort();
    out.dedup();
    out
}

/// Whether every byte of `r` lies in held values of `doc`, measured or number fields, possibly several adjacent ones.
/// The read accepted them, so each lies inside its domain: the domain is the only guard on such a value.
fn wholly_held<D: Document>(doc: &D, r: Region) -> bool {
    wholly_in(doc, r, &[FieldKind::Measured, FieldKind::Number])
}

/// Plants every probe at every offset of every file, recomputes checksums and lengths, reads the result, and checks
/// that no probe appears in any output, unless it lay wholly in held values of the document read from the probed
/// files: measured values, or numbers the instrument measured or set, each inside its domain. The writers carry those
/// exactly, so a probe whose bytes read as an in-domain value survives as that value, and only the domain guards it.
/// A probe that spans a held value and anything else must not survive. Each accepted read's measurements and withheld
/// data must also hold the counts the probed files declare, so a reader that sizes an array by where it stops fails
/// once a probe moves that.
pub fn injection<F: Format>(files: &Files) -> Result<Tally, String> {
    let mut tally = Tally::default();
    for probe in probes() {
        let witnesses = witnesses(&probe);
        let len = probe.planted.len();
        for (i, (_, file)) in files.iter().enumerate() {
            for offset in 0..(file.len() + 1).saturating_sub(len) {
                let mut planted = files.clone();
                planted[i].1[offset..offset + len].copy_from_slice(&probe.planted);
                F::fix_up(&mut planted);
                let Ok(Decoded { document: doc, .. }) = F::read(&planted) else {
                    tally.refused += 1;
                    continue;
                };
                let counted: Counts = doc.measurements().iter().map(Measurement::counts).sum();
                let kept = withheld_counts(&doc, &planted).map_err(|e| {
                    format!("with a probe planted at offset {offset} of file {i}, {e}")
                })?;
                let gaps = writer_gaps(F::VENDOR, &doc).map_err(|e| {
                    format!("with a probe planted at offset {offset} of file {i}, {e}")
                })?;
                count_gaps(&mut tally, F::VENDOR, &gaps);
                let declared = F::declared(&planted);
                if counted + kept != declared {
                    return Err(format!(
                        "with a probe planted at offset {offset} of file {i}, the files declare {declared:?}, the \
                         measurements hold {counted:?} and the withheld data {kept:?}"
                    ));
                }
                let at = Region {
                    file: FileIndex(u32::try_from(i).map_err(|e| e.to_string())?),
                    offset,
                    length: len,
                };
                if wholly_held(&doc, at) {
                    tally.in_held += 1;
                    continue;
                }
                let touches =
                    |r: Region| r.file == at.file && r.offset < at.end() && at.offset < r.end();
                if doc.text_slots().iter().any(|t| touches(t.region())) {
                    tally.in_text += 1;
                } else {
                    let mut kinds: Vec<String> = doc
                        .fields()
                        .iter()
                        .filter(|f| touches(f.region))
                        .map(|f| format!("{:?}", f.kind))
                        .chain(
                            doc.dropped()
                                .iter()
                                .filter(|d| touches(d.region))
                                .map(|_| "Dropped".to_owned()),
                        )
                        .collect();
                    kinds.sort();
                    kinds.dedup();
                    *tally
                        .searched_outside_text
                        .entry(kinds.join("+"))
                        .or_default() += 1;
                }
                tally.searched += 1;
                for out in F::outputs(&doc)? {
                    if let Some(w) = witnesses
                        .iter()
                        .find(|w| memchr::memmem::find(&out, w).is_some())
                    {
                        let mut shown = String::new();
                        for b in w {
                            let _ = write!(shown, "{b:02x}");
                        }
                        return Err(format!(
                            "probe {:?} planted at {at:?} survives in an output as bytes {shown}",
                            probe.text
                        ));
                    }
                }
            }
        }
    }
    Ok(tally)
}

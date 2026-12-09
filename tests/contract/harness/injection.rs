use std::fmt::Write as _;

use sequency_instruments::document::{
    Counts, Decoded, Document, FieldKind, FileIndex, Measurement, Region,
};

use super::{Files, Format, Tally, count_gaps, wholly_in, withheld_counts, writer_gaps};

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

fn wholly_held<D: Document>(doc: &D, r: Region) -> bool {
    wholly_in(doc, r, &[FieldKind::Measured, FieldKind::Number])
}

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

use std::marker::PhantomData;

use sequency_instruments::document::{Decoded, Document, FieldKind, Region, Text};

use super::{Files, Format, Tally, slice};

enum Outcome {
    Changed,
    SlotsOnly,
    Equal,
}

pub fn honesty<F: Format>(files: &Files) -> Result<Tally, String> {
    let doc = unflipped_read::<F>(files)?;
    let slots = sorted_slots(&doc);
    let mut flips = Flips::<F>::new(files);
    let mut coder_slack = 0;
    for field in doc.fields() {
        slice(files, field.region).map_err(|_| format!("{field:?} is outside its file"))?;
        flips.each(field.region, |read| {
            let outcome = match read {
                Ok(again) if again.document == doc => {
                    if sorted_slots(&again.document) == slots {
                        Outcome::Equal
                    } else {
                        Outcome::SlotsOnly
                    }
                }
                _ => Outcome::Changed,
            };
            match (field.kind, outcome) {
                (_, Outcome::Changed) | (FieldKind::Structure, Outcome::SlotsOnly) => Ok(()),
                (FieldKind::CoderTail, Outcome::Equal) => {
                    coder_slack += 1;
                    Ok(())
                }
                (FieldKind::CoderTail, Outcome::SlotsOnly) => {
                    Err("tagged CoderTail, changes only the text slots".to_owned())
                }
                (kind, _) => Err(format!("tagged {kind:?}, reads back to an equal document")),
            }
        })?;
    }
    Ok(Tally {
        flipped: flips.flipped,
        coder_slack,
        ..Tally::default()
    })
}

pub fn dropped_flips<F: Format>(files: &Files) -> Result<Tally, String> {
    let doc = unflipped_read::<F>(files)?;
    let slots = sorted_slots(&doc);
    let mut flips = Flips::<F>::new(files);
    for drop in doc.dropped() {
        slice(files, drop.region).map_err(|_| format!("{drop:?} is outside its file"))?;
        flips
            .each(drop.region, |read| match read {
                Ok(again) if again.document != doc => Err("changes the document".to_owned()),
                Ok(again) if sorted_slots(&again.document) != slots => {
                    Err("changes the text slots".to_owned())
                }
                _ => Ok(()),
            })
            .map_err(|e| {
                let file = &files[drop.region.file.0 as usize].0;
                format!(
                    "{}: {file}: in dropped region {:?}, {e}",
                    F::NAME,
                    drop.name
                )
            })?;
    }
    Ok(Tally {
        dropped_flipped: flips.flipped,
        ..Tally::default()
    })
}

fn unflipped_read<F: Format>(files: &Files) -> Result<F::Doc, String> {
    Ok(F::read(files)
        .map_err(|e| format!("the fixture is refused: {e}"))?
        .document)
}

struct Flips<F: Format> {
    unflipped: Files,
    changed: Files,
    flipped: usize,
    format: PhantomData<F>,
}

impl<F: Format> Flips<F> {
    fn new(files: &Files) -> Self {
        let mut unflipped = files.clone();
        F::fix_up(&mut unflipped);
        Self {
            unflipped,
            changed: files.clone(),
            flipped: 0,
            format: PhantomData,
        }
    }

    fn each(
        &mut self,
        region: Region,
        mut judge: impl FnMut(Result<Decoded<F::Doc>, String>) -> Result<(), String>,
    ) -> Result<(), String> {
        let i = region.file.0 as usize;
        for offset in region.offset..region.end() {
            for bit in 0..8 {
                self.changed[i].1[offset] ^= 1 << bit;
                let mut fixed = self.changed.clone();
                F::fix_up(&mut fixed);
                let read = if fixed == self.unflipped {
                    &self.changed
                } else {
                    &fixed
                };
                let verdict = judge(F::read(read));
                self.changed[i].1[offset] ^= 1 << bit;
                verdict
                    .map_err(|e| format!("flipping bit {bit} of byte {offset} of file {i}, {e}"))?;
                self.flipped += 1;
            }
        }
        Ok(())
    }
}

fn sorted_slots<D: Document>(doc: &D) -> Vec<Text> {
    let mut slots = doc.text_slots();
    slots.sort_by_key(|t| t.region());
    slots
}

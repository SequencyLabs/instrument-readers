//! The flip checks. Honesty: flipping any bit of any field byte must make the read refuse or change what the
//! document holds, except in a coder tail, where it may also leave the document and its text slots equal. Dropped
//! flips: flipping any bit of any dropped byte must make the read refuse or leave the document as it was.

use std::marker::PhantomData;

use sequency_instruments::document::{Decoded, Document, FieldKind, Region, Text};

use super::{Files, Format, Tally, slice};

/// What a flipped read did, compared with the unflipped read.
enum Outcome {
    /// The read refused, or the document changed.
    Changed,
    /// The document is equal, but its text slots differ.
    SlotsOnly,
    /// The document and its text slots are equal.
    Equal,
}

/// Flips each bit of every field byte in turn, whatever its kind, recomputes checksums and lengths, and reads the
/// result. The read must refuse, or the flip must do what [`FieldKind`] says for the byte's kind, judged by the
/// document's `PartialEq`, which read-back uses too, and by the document's text slots. A flip that changes only the
/// slots passes for structure alone. A [`FieldKind::CoderTail`] flip may also leave the document and its slots equal,
/// which counts as coder slack, but fails when it changes only the slots. Any other flip that leaves the document
/// equal fails: the reader does not hold the byte.
///
/// When the fix-up undoes the flip, because it recomputes the flipped byte itself, such as a checksum or a length, the
/// flipped files are read without the fix-up: the reader must check that byte.
///
/// Every bit of every byte is flipped. The registered fixtures are small enough that this takes about a second, so the
/// check does not sample. Returns how many bits it flipped and how many of those were coder slack.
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

/// Flips each bit of every byte of every dropped region in turn, recomputes checksums and lengths as [`honesty`] does,
/// and reads the result. The read must refuse, or give a document and text slots equal to the unflipped read's. A
/// dropped byte is never read into the document, though the reader may check it and refuse: a flip that changes the
/// document fails, since the byte is then a channel no writer is told to carry. Returns how many bits it flipped.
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

/// The flip step the flip checks share: flip one bit, recompute checksums and lengths, read.
struct Flips<F: Format> {
    /// The fixture as the fix-up leaves it, to tell when the fix-up undoes a flip.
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

    /// Flips each bit of each byte of `region` in turn and passes the read to `judge`. When the fix-up undoes the
    /// flip, the flipped files are read without it. Fails on the first flip `judge` fails, naming its bit, byte and
    /// file.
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

/// The document's text slots, sorted by region.
fn sorted_slots<D: Document>(doc: &D) -> Vec<Text> {
    let mut slots = doc.text_slots();
    slots.sort_by_key(|t| t.region());
    slots
}

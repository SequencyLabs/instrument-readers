//! The honesty check: flipping any bit of any field byte must make the read refuse or change what the document holds.

use sequency_instruments::document::{Document, FieldKind, Text};

use super::{Files, Format, slice};

/// Flips each bit of every field byte in turn, whatever its kind, recomputes checksums and lengths, and reads the
/// result. The read must refuse, or the flip must do what [`FieldKind`] says for the byte's kind, judged by the
/// document's `PartialEq`, which read-back uses too, and for structure by the document's text slots as well. A byte
/// whose flip does neither fails: the reader does not hold it.
///
/// When the fix-up undoes the flip, because it recomputes the flipped byte itself, such as a checksum or a length, the
/// flipped files are read without the fix-up: the reader must check that byte.
///
/// Every bit of every byte is flipped. The registered fixtures are small enough that this takes about a second, so the
/// check does not sample. Returns how many bits it flipped.
pub fn honesty<F: Format>(files: &Files) -> Result<usize, String> {
    let doc = F::read(files)
        .map_err(|e| format!("the fixture is refused: {e}"))?
        .document;
    let slots = sorted_slots(&doc);
    let mut unflipped = files.clone();
    F::fix_up(&mut unflipped);
    let mut changed = files.clone();
    let mut flipped = 0;
    for field in doc.fields() {
        let i = field.region.file.0 as usize;
        slice(files, field.region).map_err(|_| format!("{field:?} is outside its file"))?;
        for offset in field.region.offset..field.region.end() {
            for bit in 0..8 {
                changed[i].1[offset] ^= 1 << bit;
                let mut fixed = changed.clone();
                F::fix_up(&mut fixed);
                let read = if fixed == unflipped { &changed } else { &fixed };
                let equal = F::read(read).is_ok_and(|again| {
                    again.document == doc
                        && (field.kind != FieldKind::Structure
                            || sorted_slots(&again.document) == slots)
                });
                changed[i].1[offset] ^= 1 << bit;
                if equal {
                    return Err(format!(
                        "flipping bit {bit} of byte {offset} of file {i}, tagged {:?}, reads back to an equal document",
                        field.kind
                    ));
                }
                flipped += 1;
            }
        }
    }
    Ok(flipped)
}

/// The document's text slots, sorted by region.
fn sorted_slots<D: Document>(doc: &D) -> Vec<Text> {
    let mut slots = doc.text_slots();
    slots.sort_by_key(|t| t.region());
    slots
}

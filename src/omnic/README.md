# OMNIC .spa on the one-reader, two-writers contract

`document.rs` reads a Thermo Nicolet OMNIC `.spa` file into a `SpaDocument`, which implements `crate::document::Document`, and returns it beside the file's text in a `Decoded`. It is the first format on the contract in `WRITERS.md`, and the `contract` test runs every check on it.

The reader is built on `parser::parse_document`, which types every byte of the file and says what each number is (`NumberRole`). Each byte span becomes a field or a text slot, and the document holds the value of every field it tags measured or a number:

- the spectrum's points (key 3), its x bounds and its acquisition time are measured values, which the open file carries
- the interferograms (keys 102 and 103) are measured values, held as `f32` arrays for the vendor writer
- counts, offsets and lengths are structure: the directory entry count, each entry's block offset and length, the key 2 point count, the interferogram point counts, the peak count, the key 130 sub-block lengths, the status string count and lengths, and the report body length; so are magic numbers, block tags and reserved zeros
- the key 2 x-axis and y-axis unit codes are constants from the closed tables `X_UNIT_WAVENUMBER` and `Y_UNITS`
- every other number is a number, held typed (`u16`, `u32` or `f32`) with its role in `SpaDocument::vendor_numbers`: the header flags and edit count, the other key 2 words, the key 100 and 101 interferogram parameters, the peak positions (key 104), the key 105 version, flags and mode, the bench parameters (key 106), the key 130 sequence numbers, and the experiment version, accessory codes, optical parameters and report handle of the key 130 sub-blocks
- the title, comment, history, peak labels and experiment, status and report texts are text slots. The document holds only their regions and encodings; `read_document` returns their bytes beside it in a `ReviewTexts` store, which no writer takes. Each slot's encoding is the one the shared `Encoding::detect` gives, as `read_spa` decodes the title: ASCII, UTF-8, GBK, Latin-1 or Windows-1252. The cleaner masks nothing in a `.spa` file, since the reader locates no person field in one.
- each string's NUL terminator is structure, outside its text slot. One helper, `Builder::push_terminated`, places every NUL-terminated string. Where the file declares the string's length, as the status strings and the report body do, a missing terminator or an interior NUL refuses the read.
- the report table name is structure, since the parser requires `PEAKTABLE` or `SEARCHTABLE`. No public source names these spellings, so neither is a sourced constant.

The `contract` test's honesty check flips every bit of every field byte, and each flip must do what the doc of `FieldKind` in `src/document/mod.rs` says for its kind.

The parser refuses an x-axis unit code outside SpectroChemPy's table of 1, 2, 3, 4 and 32 (`XUnit`), and `read_spa` labels the axis from it. The reader refuses an x-axis unit other than wavenumbers and a y-axis unit other than absorbance, transmittance percent or reflectance percent, since a writer needs them to place and scale the points. The codes come from SpectroChemPy's `read_omnic.py` at commit 1db4e352, since OMNIC has no public format specification.

## What the open file carries

The open writer writes one JCAMP-DX infrared spectrum (`export::jcamp_spectrum`) holding:

- every point of key 3, as stored, printed as an `f32`
- the first and last x values, in cm⁻¹
- the y unit, with a factor of 0.01 for a spectrum stored in percent
- the acquisition time, as `##LONGDATE` in UTC, when the file records one

Everything else is vendor-only: the document holds it for the vendor writer, and no open file carries it. That is the interferograms and their headers, the bench and optical parameters, the auxiliary flags, the peak positions and every other number in `vendor_numbers`. The vendor writer is not built yet.

## Allowed dropped regions

`ALLOWED_DROPPED` is empty. The reader drops no bytes: every reserved byte is checked to be zero and typed as structure.

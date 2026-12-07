# Thermo Finnigan v66 binary format specification

This document specifies the Thermo Xcalibur and TraceFinder Finnigan v66 binary formats for acquisition runs (`.raw`) and sequence lists (`.sld`) parsed by `parser.rs` and masked by `mask.rs`.

The reader walks every byte from byte 0 to EOF and assigns each span to a typed field (fixed framing, scalar number, numeric array, decoded string, or embedded file). It accepts version 66 only. Any other version, unknown controller kind, unknown OLE2 method stream, unknown `GenericDataDescriptor` type, non-zero reserved region, invalid UTF-16LE or UTF-8 sequence, or unaccounted gap or trailing byte fails closed with the byte offset and cause.

## Primitive wire encodings

All integers and IEEE 754 floating-point values are little-endian.

| Type | Wire encoding |
| --- | --- |
| `u8`, `i16`, `u16`, `i32`, `u32`, `u64` | Little-endian integers (1, 2, 4, or 8 bytes) |
| `f32`, `f64` | Little-endian IEEE 754 single or double precision (4 or 8 bytes) |
| `PascalString` | `u32(char_count)` followed by `char_count * 2` UTF-16LE bytes (no NUL terminator) |
| Fixed UTF-16LE slot | Fixed even byte length, NUL-padded UTF-16LE; typed as string up to the last non-zero unit so stale post-NUL bytes are masked |
| Fixed ASCII slot | Fixed byte length, NUL-padded 8-bit text; typed as string up to the last non-zero byte so stale post-NUL bytes are masked |
| `FILETIME` | `u64` count of 100-nanosecond ticks since January 1, 1601 |

## Shared Finnigan file header

Every `.raw` file, `.sld` file, embedded method file, and OLE2 `LCQ Header` stream begins with the same 1,356-byte (`0x54C`) `FileHeader`.

```text
Offset  Size  Type               Field
0x000   18    fixed              Magic: 01 A1 + UTF-16LE "Finnigan"
0x012   16    fixed (zeros)      Magic padding
0x022   2     u16                File type: 0x0002 (.sld), 0x0008 (.raw), 0x0100 (method)
0x024   4     u32                Format version (must be 66)
0x028   8     u64 (FILETIME)     Audit entry 1 timestamp
0x030   50    fixed UTF-16LE     Audit entry 1 login slot 1 (25 UTF-16 code units)
0x062   50    fixed UTF-16LE     Audit entry 1 login slot 2 (25 UTF-16 code units)
0x094   4     u32                Audit entry 1 tag value
0x098   8     u64 (FILETIME)     Audit entry 2 timestamp
0x0A0   50    fixed UTF-16LE     Audit entry 2 login slot 1 (25 UTF-16 code units)
0x0D2   50    fixed UTF-16LE     Audit entry 2 login slot 2 (25 UTF-16 code units)
0x104   4     u32                Audit entry 2 tag value (revision counter)
0x108   64    fixed (zeros)      Reserved
0x148   1028  fixed UTF-16LE     Description or tag slot (514 UTF-16 code units)
```

## Shared sequence row

Both `.raw` (one row at `0x54C`) and `.sld` (`row_count` rows after the preamble) store injections as `SeqRow` records.

A `SeqRow` begins with a 64-byte `InjectionData` block:

```text
Offset  Size  Type            Field
0x00    4     u32             Unknown 1
0x04    4     u32             Row number or sample type
0x08    4     u32             Unknown 2
0x0C    12    fixed UTF-16LE  Vial identifier (6 UTF-16 code units)
0x18    8     f64             Injection volume
0x20    8     f64             Sample weight
0x28    8     f64             Sample volume
0x30    8     f64             Internal standard amount
0x38    8     f64             Dilution factor
```

Immediately after `InjectionData`, a `SeqRow` stores 31 `PascalString` fields with one `u32` inserted before string 16:

| Index | Field | Role |
| --- | --- | --- |
| 0 | Unnamed slot 0 | `SeqRowExtra` |
| 1 | Sample name | `SeqRowSampleName` |
| 2 | Sample ID | `SeqRowSampleId` |
| 3 | Comment | `SeqRowComment` |
| 4 to 8 | User labels 1 to 5 | `SeqRowUserLabel` |
| 9 | Instrument method path | `SeqRowPath` |
| 10 | Processing method path | `SeqRowPath` |
| 11 | Data file name or path | `SeqRowPath` |
| 12 | Folder path | `SeqRowPath` |
| 13 | Vial identifier | `SeqRowVial` |
| 14 | Calibration file path | `SeqRowPath` |
| 15 | Reference file path | `SeqRowPath` |
| — | `u32` mid field (before index 16) | Fixed |
| 16 to 30 | Additional row strings | `SeqRowExtra` |

## Sequence list layout

A `.sld` file (`file_type == 0x0002`) lays out its sections sequentially with no pointer table:

```text
Offset   Size       Field
0x000    1356       FileHeader (file_type = 0x0002, version = 66)
0x54C    4          SequencePreamble.mode (u32)
0x550    4          SequencePreamble.version (u32: 2 or 4)
0x554    4          Reserved (4 zero bytes)
0x558    42         Column display widths (21 x i16), unchecked and rewritten to zero when cleaned
0x582    42         Column display order (21 x u16)
0x5AC    4          Reserved (4 zero bytes)
0x5B0    variable   5 user-label headings (5 x PascalString)
...      64         Reserved (64 zero bytes)
...      4          row_count (u32)
...      variable   row_count x SeqRow
...      0 or 4+    Version 2 ends here; version 4 ends with a 4-byte zero u32 footer
```

Version 4 files may carry trailing all-zero padding bytes after the 4-byte zero footer (for example, one observed lab sequence holds 16 trailing zero bytes consistent with an in-place shorter re-save that zero-filled the tail without truncating the file). The reader accepts trailing bytes on version 4 only when every byte is zero and types them as fixed padding. Any non-zero trailing byte on version 4, or any trailing byte at all on version 2 or on `.raw` files, fails closed.

## Acquisition run layout

A `.raw` file (`file_type == 0x0008`) stores a header prefix, an optional embedded method file, scan data, and one or more controller blocks indexed by 64-bit offsets.

```text
FileHeader (1356 bytes, file_type = 0x0008, version = 66)
SeqRow (1 sample row)
AutoSamplerInfo (24-byte header + 1 PascalString)
RawFileInfo (0x740 fixed bytes + 6 PascalStrings)
MethodFile (present when RawFileInfo.method_file_present == 1)
Controller data and RunHeader blocks (at 64-bit file offsets)
```

### RawFileInfo

`RawFileInfo` begins immediately after `AutoSamplerInfo`:

```text
Offset  Size  Type     Field
0x000   4     u32      method_file_present (0 or 1)
0x004   16    8 x u16  SYSTEMTIME creation timestamp (year, month, dow, day, h, m, s, ms)
0x014   4     u32      Unknown flag
0x018   4     fixed    Reserved (4 zero bytes)
0x01C   4     u32      controller_count (0 to 64)
0x020   4     u32      controller_count_2
0x024   772   fixed    Reserved zeros
0x328   8     u64      data_addr (must equal byte offset right after RawFileInfo or MethodFile)
0x330   1024  64 x 16B Controller table: (u32 kind, u32 number, u64 run_header_addr)
0x730   8     2 x u32  Trailer flags
0x738   8     fixed    Reserved zeros
0x740   var   6 x str  5 user-label headings + 1 workstation host identifier
```

Runs stopped before acquisition starts have `controller_count == 0` and end at `data_addr`. Chromeleon-embedded Thermo `.raw` blobs set `method_file_present == 0` and have one MS controller (`kind == 0`). Standalone TraceFinder TSQ runs set `method_file_present == 1` and have three controllers: two auxiliary SII/GC status controllers (`kind == 5`) and one MS controller (`kind == 0`).

### Embedded MethodFile

When `RawFileInfo.method_file_present == 1`, an embedded `.meth` container starts immediately after the 6th `RawFileInfo` string:

1. A 1,356-byte Finnigan `FileHeader` (`file_type == 0x0100`, `version == 66`, with 4 login slots and a 514-char tag slot).
2. `ole_size` (`u32`): exact byte length of the OLE2 compound file.
3. `orig_method_path` (`PascalString`): original `.meth` Windows path.
4. `n_devices` (`u32`) followed by `n_devices` pairs of `PascalString` `(display_name, storage_name)`.
5. `ole_size` bytes of an OLE2 Compound File (MS-CFB), whose end equals `RawFileInfo.data_addr`.

Inside the OLE2 container, the reader parses every sector and allows only six known stream paths (any unknown stream path is refused):

| Stream path | Encoding | Contents |
| --- | --- | --- |
| `AuditData` | 4 fixed bytes | Zero `u32` |
| `LCQ Header` | 1,356-byte `FileHeader` | Embedded Finnigan header (`file_type == 0x0100`, 4 login slots, tag) |
| `SiiXcalibur/Data` | UTF-8 XML | Chromeleon SII `<CmData>` method XML (server, host, URI, user, comment properties) |
| `SiiXcalibur/Text` | UTF-16LE text | Human-readable SII method overview and script |
| `TSQ8/Data` | Gzipped UTF-8 XML | `<TripleQuadMethod>` instrument parameters (inflated and validated fail-closed) |
| `TSQ8/Text` | UTF-16LE text | Human-readable TSQ method summary |

Unallocated and slack bytes inside the OLE2 container are tracked via `ole::OleFile::unallocated` and masked when non-zero.

### Controller RunHeader and streams

Each entry `(kind, number, run_header_addr)` in `RawFileInfo` points to a 7,576-byte (`0x1D98`) `RunHeader`:

```text
Offset   Size  Type            Field
0x0000   88    SampleInfo      version, unk, first_scan, last_scan, inst_log_len, error_log_len,
                               reserved(16B), unk_f64, max_ion_current, low_mz, high_mz,
                               start_time, end_time
0x0058   124   fixed (zeros)   Reserved
0x00D4   372   fixed UTF-16LE  Channel tag (for example "C#000")
0x0248   8     u32 + zeros     Flag + 4 zero bytes
0x0250   3120  6 x 520B        Six fixed MAX_PATH UTF-16LE slots (+0x660 holds the .raw path)
0x0E80   16    2 x f64         Controller timing parameters
0x0E90   3640  7 x 520B        Seven fixed MAX_PATH UTF-16LE temp path slots
0x1CC8   32    8 x u32         Reserved + duplicate last_scan (+0x1CD4) + flag (+0x1CD8)
0x1CE8   8     2 x u32         Pointer table flags
0x1CF0   8     u64             scan_index_addr
0x1CF8   8     u64             data_addr
0x1D00   8     u64             inst_log_addr
0x1D08   8     u64             error_log_addr
0x1D10   8     u64             Unused tune pointer (must be 0)
0x1D18   8     u64             trailer_addr
0x1D20   8     u64             scan_params_addr
0x1D28   8     2 x u32         Controller kind and number (must match table entry)
0x1D30   8     u64             self_addr (must equal run_header_addr)
0x1D38   96    fixed (zeros)   Reserved
```

Directly after `RunHeader` (`run_header_addr + 0x1D98`) sit:

1. `InstID`: 3 `u32` values followed by 8 `PascalString` fields (`name`, `model`, `serial`, `sw_version`, `hw_version`, `units1`, `units2`, `y_axis_label`).
2. `StatusLog` `GenericDataHeader` (for `kind == 5`, preceded by an empty 0-field `GenericDataHeader`), ending at `inst_log_addr`.
3. `InstLog` (`inst_log_addr..error_log_addr`): `inst_log_len` records, each an `f32` retention time followed by fields described by `StatusLog` `GenericDataHeader`.
4. `ErrorLog` (`error_log_addr`): a zero `u32` header followed by `error_log_len` pairs of `(f32 rt, PascalString message)`.

For auxiliary controllers (`kind == 5`), `scan_count` is 0, `ErrorLog` ends at `scan_index_addr`, and `data_addr` holds a 4-byte zero sentinel right before `run_header_addr`.

For mass spectrometer controllers (`kind == 0`), the stream continues from `ErrorLog` to `scan_index_addr` and beyond:

1. `ScanEventHierarchy`: `u32(n_segments)` and per segment `u32(n_events)`, each with a 136-byte preamble (validated reserved words and enum byte bounds), `u32(n_reactions)` 56-byte `Reaction` blocks (`f64 precursor_mass`, `f64 isolation_width`, `f64 collision_energy`, `u32 collision_energy_valid`, 28 reserved zero bytes), `u32(n_mass_ranges)` pairs of `(f64 low_mz, f64 high_mz)`, 12 reserved zero bytes, and a `PascalString` event name.
2. `TrailerGDH` (`GenericDataHeader` describing per-scan `ScanParams` fields).
3. `TuneGDH` (`GenericDataHeader`) followed immediately by one or more tune records filling up to `scan_index_addr`.
4. `ScanIndex` (`scan_index_addr..trailer_addr`): `scan_count` 88-byte `ScanIndexEntry` records (retention time, TIC, base peak intensity and m/z, low/high m/z, and 64-bit `packet_offset` relative to `data_addr`).
5. `ScanData` (starting at `data_addr`): for each scan, centroided `(f32 mz, f32 intensity)[n_peaks]`, per-peak flag bytes `u8[n_peaks]`, and a 56-byte `PacketHeader` at `data_addr + packet_offset`.
6. `Trailer` (`trailer_addr..scan_params_addr`): empty in Chromeleon exports or a 4-byte zero sentinel in standalone TraceFinder runs.
7. `ScanParams` (`scan_params_addr..EOF`): a 4-byte zero header followed by `scan_count` records matching `TrailerGDH`.

### GenericDataHeader descriptor types

Each descriptor in a `GenericDataHeader` is `(u32 dtype, u32 length, PascalString label)`:

| `dtype` | Wire size | Meaning |
| --- | --- | --- |
| 0 | 0 bytes | Section heading (no record payload) |
| 1 to 3 | 1 byte | Boolean, on/off, or yes/no flag |
| 4, 5 | 1 byte | Signed or unsigned 8-bit integer |
| 6, 7 | 2 bytes | `i16` or `u16` |
| 8 to 10 | 4 bytes | `i32`, `u32`, or `f32` |
| 11 | 8 bytes | `f64` |
| 12 | `length` bytes | Fixed-width NUL-padded ASCII string |
| 13 | `length * 2` bytes | Fixed-width NUL-padded UTF-16LE string |

## Typed document

`document.rs` builds one `ThermoRawDocument` per `.raw` run from the same parse (`read_raw_document`), under the contract in `WRITERS.md`. It holds every MS scan with its full centroid m/z and intensity arrays, and every controller's status log, which `channels()` returns as numeric channels over time. It also holds the error log, the tune and `ScanParams` records, the instrument identity, and the run's text slots. `read_raw` and `parse_run` read a whole run through the document. The ranged-read helpers (`decode_scan_index`, `decode_peak_record`, `decode_peak_pairs`) decode index entries, packet headers and peaks with the same functions the parser uses.

Each scan takes its constants from its scan event's preamble. The reader accepts only the values the lab's files show, read with Thermo's published enum tables:

| Preamble byte | Field | Accepted values |
| --- | --- | --- |
| 4 | Polarity | 1 positive |
| 5 | Data mode | 0 centroid |
| 6 | MS order (signed) | 1 with no reaction, 2 or -1 (parent scan) with one |
| 7 | Scan type | 0 full; 2 SIM with no reaction; 3 SRM with one |

Bytes 6 and 7 track the event's reaction count, which confirms them. Bytes 4 and 5 hold one value in every lab event, so no file confirms that they discriminate. The precursor of an MS2 scan is its event's one reaction. The document refuses any other value of these bytes, any packet type but 24 (`LowResolutionSpectrumType4`) and any scan outside segment 0. As in the parser, it also refuses profile packets and UV, PDA and analog controllers: no file of those kinds has been seen to fix their layout.

`parse_run` reads a whole run through the document and fails with the document's error when the document refuses the file, including a file cut short. `parse_run_head` is a separate function for a buffer that may stop early: it reads only the leading headers (`FileHeader`, sample row, `RawFileInfo`, and the MS `RunHeader` and `InstID` where present), reads no scans or logs, and vouches for nothing past those headers. The engine's `thermo.read_run` calls it, since that reader reports a run's header fields and must keep what a cut-short run's first bytes give.

### Text, timestamps and numbers

Every string in the document is a text slot, except an instrument model listed in `INSTRUMENT_MODELS`. That closed table cites a vendor source for each entry. The masker's closed sets and grammars feed no constant: they were built from the lab's files. A status log value that matches the status log's date grammar (`M/D/YYYY h:mm:ss AM +HH:MM`) is a typed `Timestamp`.

Each scalar number declares its `Domain`, the same constant in `types::domain` that the parser checks it against. A status controller's run bounds are fixed sentinels, which the parser checks, so only a mass spectrometer has `RunBounds`.

The RunHeader's scan bounds and scan pointers are read only through `SampleInfo`, `ScanBounds` and `ScanPointers` in `types.rs`, at `RUN_HEADER_SCAN_BOUNDS` and `RUN_HEADER_SCAN_POINTERS`. The parser, the prefix parse and the ranged-read helpers all use them.

### Dropped regions

`ALLOWED_DROPPED` names each region the reader may drop:

| Region | Reason |
| --- | --- |
| embedded method OLE2 container | the instrument method's OLE2 streams are not decoded into the document |
| ScanEvent preamble bytes 0 to 3 | vendor bytes whose meaning no published table gives |
| ScanEvent preamble bytes 8 to 135 | vendor bytes whose meaning no published table gives |
| InstID header words | three small vendor words whose meaning no published table gives |
| InjectionData unknown1 | a word the parser requires to be zero |
| InjectionData unknown2 | a word the parser requires to be zero |
| SeqRow word before string 16 | a word the parser requires to be zero |

## Masking policy

All masking runs through the single shared `written::Cleaner` and `measure::changed` pipeline using wire-aware `MaskEncoding` (`MaskEncoding::Utf16Le` for UTF-16LE strings so every non-NUL code unit becomes `[0x58, 0x00]` `'X'` rather than `0x5858` U+5858, `MaskEncoding::Bytes` for 8-bit text, and `MaskEncoding::Zero` for unallocated OLE2 slack, `.sld` column display widths, `FileHeader.audit1.value`, OLE2 directory `ctime`/`mtime`, and `TSQ8/Data` gzip `mtime`). Exact byte lengths stay unchanged so all container offsets, Pascal string length prefixes, and OLE2 sector chains remain valid.

The reader keeps a string unmasked only when it matches a closed vendor schema set (`schema.rs`) or a strict typed number, timestamp, or version format written in ASCII digits; everything else is masked, and unknown XML elements, attributes, properties, namespaces, processing instructions, disallowed XML declarations, comments, CDATA sections, or out-of-range numeric/framing fields fail closed:

- masked always: all 4 login slots in every `FileHeader` (outer, embedded `MethodFile`, and OLE2 `LCQ Header`), all 31 `SeqRow` strings and the `InjectionData` vial slot, the 5 user-label headings, `AutoSamplerInfo.text`, `RawFileInfo` host string, `MethodFile` original path, all 13 `RunHeader` path slots, `InstLog` `User`, `Message`, `Text`, `Id`, and sensitive `Property value` entries, non-literal values in `SiiXcalibur/Data` XML, all non-line-ending text in `SiiXcalibur/Text` and `TSQ8/Text`, any non-allowlisted vendor/status/header string, `.sld` column display widths (rewritten to fixed default width 0), `FileHeader.audit1.value`, OLE2 directory `ctime`/`mtime`, `TSQ8/Data` gzip `mtime`, and non-zero OLE2 unallocated slack bytes
- kept only when matching a closed vendor set or typed format: `FileHeader.tag` (`"New Method"`), `MethodFile` device names, `RunHeader` channel tag (`C#ddd`), `InstID` vendor metadata, static and `AutoTune_(AEI|EI)` timestamp `GenericDataHeader` schema labels, numeric and status `InstLog` values, known `ErrorLog` messages, and `ScanEvent` full-scan labels
- validated fail-closed and never modified: OLE2 container framing (header, exact DIFAT/FAT sector match with no `DIFSECT`, exact MiniFAT chain length and `ENDOFCHAIN` when unused, active and unused directory entries including zero CLSID/state bits and storage/empty-stream start/size rules, every used directory entry reachable from the Root Entry exactly once, complete sector ownership with no unowned non-free sectors, and complete MiniFAT ownership with every mini stream chain exactly its size and every other MiniFAT entry free), XML declarations and namespaces (no namespaces in `SiiXcalibur/Data`, only `xmlns:xsd`, `xmlns:xsi`, `xsi:nil`, and `xsi:type` in gzipped `TSQ8/Data`, zero processing instructions, comments, CDATA, or bytes after the gzip member), `GenericDataDescriptor` lengths (string fields at most 1,024 characters even when no record reads them), numeric fields, timestamps, scan index entries, centroid peak arrays, peak flags, tune records, and scan parameters

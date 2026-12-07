# Agilent MassHunter binary format specification

This document describes the byte layouts of Agilent MassHunter binary files covered by `masshunter/cd.rs`, `masshunter/stg.rs`, `masshunter.rs`, and `written/signal.rs`. It covers chromatogram directories (`*.cd`), chromatogram data files (`*.cg`), centroid peak files (`MSPeak.bin`), two-block scan indices (`MSScan.bin`), and OLE2 acquisition method files (`*.stg`).

Each reader accounts for every byte from byte 0 to EOF. Unknown constants, unknown string slots, invalid encodings, non-zero stream slack, or trailing bytes cause the reader to refuse the file.

## Shared 68-byte Agilent header

Every Agilent MassHunter binary data file (`MSScan.bin`, `MSProfile.bin`, `MSPeak.bin`, `MSPeriodicActuals.bin`, `*.cd`, and `*.cg`) starts with a 68-byte header. Bytes 0 and 1 hold a two-byte file type code, and bytes 2 through 67 are all zero.

| File class | Bytes 0 to 1 | Description |
| --- | --- | --- |
| `MSScan.bin` | `01 01` | Scan index records |
| `MSProfile.bin` | `02 01` | Run-length encoded profile scans |
| `MSPeak.bin` | `03 01` | Centroid peak scans |
| `MSPeriodicActuals.bin` | `09 01` | Periodic instrument actuals |
| `*.cd` | `00 02` | LC or detector chromatogram directory |
| `*.cg` | `01 02` | LC or detector chromatogram signal arrays |

## Chromatogram directory files

Each `*.cd` file sits beside a matching `*.cg` file in `AcqData/` (for example `VWD1.cd` beside `VWD1.cg`, or `QuatPump1.cd` beside `QuatPump1.cg`). All integers and IEEE 754 floating-point values are little-endian. Strings use .NET `BinaryWriter` 7-bit variable-length integer byte prefixes followed by UTF-8 bytes without a trailing NUL.

```text
Offset  Size  Type     Field
0       68    fixed    Agilent header: 00 02 followed by 66 zero bytes
68      4     u32      Format version (must be 1)
72      4     u32      Device identifier (closed vendor set: 1011, 1012, 1013, 1014)
76      4     u32      Channel count N
80      var   record   N contiguous channel records to EOF
```

Each channel record has the following layout:

```text
Field           Type          Constraint
signal_id       7-bit UTF-8   Vendor channel code or localized VWD label
description     7-bit UTF-8   Vendor signal name or Wavelength=<number> nm
signal_kind     u32           1 for analytical signal, 2 for status trace
cg_offset       u64           Byte offset in sibling *.cg (contiguous from 68)
point_count     u32           Number of f64 samples in sibling *.cg
axis_flags_1    [u32; 4]      Constant [1, 2, 1, 2]
x_scale         f64           Exact IEEE 754 1.0
axis_flags_2    [u32; 4]      Constant [6, 3, 2, 0]
unit            7-bit UTF-8   Vendor unit (for example bar, mL/min, °C, mAU, counts)
y_scale         f64           Exact IEEE 754 1.0
axis_flags_3    [u32; 2]      Constant [6, 2]
```

### Masking rules for chromatogram directories

Chinese installations of MassHunter write localized vendor strings in `signal_id`, `description`, and `unit` (for example `" 压力"`, `" 流量"`, `"VWD: 板温度"`, and `"计数"`). The reader validates every string against the closed vendor set and masks any string containing Han characters in place with ASCII `X` bytes. Byte lengths, UTF-8 validity, channel offsets, and sample counts stay unchanged. Any string outside the closed vendor set is refused.

## Chromatogram data files

Each `*.cg` file stores the numeric arrays declared by its sibling `*.cd` file. It starts with the 68-byte Agilent header (`01 02` followed by 66 zero bytes). Channel blocks follow end to end from byte 68 to EOF with no gaps or trailing bytes.

For each channel with `point_count > 0`, the block at `cg_offset` contains `16 + 8 * point_count` bytes:

```text
Offset in block  Size             Type             Field
0                8                f64              Start time in minutes
8                8                f64              Time step in minutes
16               8 * point_count  [f64; count]     Channel intensity values
```

A channel with `point_count == 0` occupies 0 bytes. `written/signal.rs` validates the header and confirms that every channel declared by the sibling `*.cd` file tiles `*.cg` from byte 68 to EOF.

## Centroid peak files and two-block scan indices

`MSPeak.bin` stores centroid peak lists referenced by `MSScan.bin`. It starts with the 68-byte Agilent header (`03 01` followed by 66 zero bytes), followed immediately by centroid scan payloads packed end to end to EOF.

### Scan index spectrum blocks

Each scan record in `MSScan.bin` starts at byte 228 after the 68-byte header (`01 01`) and a 160-byte field table (`68..228`). Byte 76 (`0x4c`, `u32`) inside that field table gives the number of `SpectrumParamsType` blocks stored per scan record:

- one block (`0x4c == 1`, table SHA-256 `b6b8cecad8b734a2114576d7ae1ff725379e3ade8e18f37a60b624bb258c7f14`): record stride is `156 + 64 = 220` bytes
- two blocks (`0x4c == 2`, table SHA-256 `98d291b8ace80a859a2333375ac6313e69df3f942e0cf9a3b4b4b329a9d8a485`): record stride is `156 + 2 * 64 = 284` bytes, storing both a profile block (`SpectrumFormatID == 1`) and a centroid block (`SpectrumFormatID == 2`) for each scan

### Centroid scan layout

Each `SpectrumParamsType` block with `SpectrumFormatID == 2` gives `SpectrumOffset`, `ByteCount`, and `PointCount`. An empty centroid scan has `PointCount == 0`, `ByteCount == 0`, and `SpectrumOffset == 0`, and occupies 0 bytes in `MSPeak.bin`. Every non-empty centroid scan has `ByteCount == PointCount * 12` in structure-of-arrays layout:

```text
Offset in span   Size            Type             Field
0                8 * PointCount  [f64; count]     Flight time or m/z values
8 * PointCount   4 * PointCount  [f32; count]     Peak intensities
```

`written/signal.rs` validates the 68-byte header (`03 01`) and confirms that every non-empty centroid scan block in `MSScan.bin` satisfies `ByteCount == PointCount * 12` and tiles `MSPeak.bin` from byte 68 to EOF.

## Acquisition method files

Each `*.stg` file (for example `AcqData/<method>.m/191_1.stg`) is an OLE2 Compound File Binary Format (MS-CFB) version 3.62 container with 512-byte sectors, 64-byte mini-sectors, a 4096-byte mini-stream cutoff, and zero transaction signature.

### Compound file container layout

Every valid `*.stg` container holds a single root storage in directory slot 0 and two streams:

- `Root Entry` (type 5, slot 0 only): color 0 or 1, `left` and `right` set to `0xFFFFFFFF`, `child` pointing to a stream slot, CLSID `{47D84106-639C-496B-A3D8-3C05E68B8982}`, `state_bits == 0`, `ctime == 0`, and `mtime` either 0, a Windows FILETIME between 1995 and 2100 UTC, or masked UTF-16LE `X\0` units (non-zero `mtime` is masked in place with UTF-16LE `X\0` units so its low bytes cannot carry text)
- `\x01CompObj` (type 2, mini-stream): color 0 or 1, `child == 0xFFFFFFFF`, sibling pointers `0xFFFFFFFF` or another stream slot, exact 92-byte Agilent `AgtMSMethod0.0` vendor constant
- `MSMETHOD` (type 2, regular FAT stream): color 0 or 1, `child == 0xFFFFFFFF`, sibling pointers `0xFFFFFFFF` or another stream slot, serialized mass spectrometer method tables
- remaining directory slots: unused (type 0, all zero except sibling and child pointers set to `0xFFFFFFFF`)

Each FAT sector's own FAT entry must be `FATSECT` (`0xFFFFFFFD`). The mini-stream container sector chain must hold exactly `ceil(root.size / 512)` sectors. All stream tail slack in `MSMETHOD` and in the mini-stream container must be zero. Unused DIFAT, FAT, and MiniFAT slots (including unused mini-sectors within `root.size`) must be `0xFFFFFFFF`. Unallocated sectors marked `FREESECT` (`0xFFFFFFFF`) in the FAT are accounted for separately because Windows COM transactional saves can leave older directory, FAT, or `MSMETHOD` sectors in free space.

### MSMETHOD stream layout

The `MSMETHOD` stream consists of a 56-byte header, two tables of time segments, and a 15-variant tail section:

```text
Offset  Size  Type       Field
0       56    [u32; 14]  Header: [1, 0, N, 280, 4, 1, N, 120, 2004, 11, 30, 14, 20, 0]
56      var   segments   Table 1: N time segments, each 16-byte header + 280 COM VARIANTs
...     var   segments   Table 2: N time segments, each 16-byte header + 120 COM VARIANTs
...     var   variants   Tail: 15 COM VARIANTs (real-time chromatogram display settings)
```

Each segment in Table 1 and Table 2 starts with a 16-byte segment header:

```text
Offset  Size  Type  Field
0       4     u32   Variant count (280 for Table 1, 120 for Table 2)
4       4     u32   Segment version (must be 1)
8       8     f64   Time segment start time in minutes
```

Each COM `VARIANT` starts with a little-endian `u16` type tag (`vt`). Every one of the 415 slots (280 in Table 1, 120 in Table 2, 15 in Tail) is pinned to its exact `vt` from observed MassHunter files, with only eight optional array slots accepting `VT_EMPTY`:

| Tag | Name | Payload |
| --- | --- | --- |
| `0x0000` | `VT_EMPTY` | 0 bytes (33 fixed empty slots plus 8 optional array slots) |
| `0x0002` | `VT_I2` | `i16` (2 bytes), pinned per slot to its closed vendor range (39 slots) |
| `0x0003` | `VT_I4` | `i32` (4 bytes), pinned per slot to its closed vendor range (24 slots) |
| `0x0005` | `VT_R8` | `f64` (8 bytes), exact `+0.0` or finite magnitude `>= 1e-4` in `-100000..=100000000` (208 slots) |
| `0x0008` | `VT_BSTR` | `u16` UTF-16LE code-unit count (including trailing NUL) followed by `2 * count` UTF-16LE bytes (5 slots) |
| `0x000B` | `VT_BOOL` | `i16` (`0` or `-1`, 13 slots) |
| `0x2000 \| base` | `VT_ARRAY` | Allowed only in the 93 pinned array slots across Table 1, Table 2, and Tail with each slot's required element type (`VT_I2`, `VT_I4`, or `VT_R8`), required 1-D or 2-D shape, and per-slot element ranges (`VT_I2` per-slot closed range, `VT_I4` exact per-slot values `0` / `9652` / `1`, `VT_R8` exact `+0.0` or finite magnitude `>= 1e-4` in `-100000..=100000`) |

### String roles and masking rules for acquisition methods

Only five variant slots may hold a `VT_BSTR` string. A string in any other slot causes the parser to refuse the file.

| Section and slot | Role | Policy |
| --- | --- | --- |
| Table 1, slot 37 | `TuneFile` | Keep known Agilent tune filenames (`TOFMassCalibration-3200mzRange.tun`, `Q-TOFCheckTune-3200mzRange.tun`); mask any other filename, path, or Chinese text in place with UTF-16LE `X` (`58 00`) code units while keeping the trailing NUL |
| Table 1, slot 118 | `ReferenceOption` | Vendor enum (`"None"`); refuse unknown values |
| Table 1, slot 255 | `CollisionGas` | Vendor enum (`"N2"`); refuse unknown values |
| Table 1, slot 273 | `InstrumentModel` | Vendor model (`"G6530A"`); refuse unknown values |
| Tail, slot 5 | `ChromatogramType` | Vendor trace label (`"TIC"`); refuse unknown values |

All non-zero 2-byte pairs in unallocated (`FREESECT`) OLE2 sectors are masked in place with UTF-16LE `X` (`58 00`) pairs so deleted method copies and stale UTF-16 strings cannot survive or turn into `58 58` (U+5858) while the OLE2 container stays valid.

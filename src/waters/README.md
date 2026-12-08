# Waters MassLynx non-signal format specification

This document specifies the four Waters MassLynx non-signal files parsed by `parse.rs`: `_HEADER.TXT`, `_extern.inf`, `_inlet.inf`, and `_HISTORY.INF`. Only `_HEADER.TXT` holds person fields (`User Name`, `Submitter`), which `mask.rs` selects, so the cleaner reads no other Waters file and ships the rest as the instrument wrote them. Signal files (`_FUNC*.DAT`, `_FUNC*.IDX`, `_FUNC*.STS`, and `_FUNCTNS.INF`) ship as the instrument wrote them.

Each parser assigns every byte from offset 0 to EOF to a typed `ByteSpan` (fixed syntax, scalar number, numeric array, or string) and runs `ParsedWatersFile::verify_full_coverage` before returning. Any unknown key, unsupported version, unrecognized line, invalid number, invalid UTF-8 sequence, out-of-range binary field, or unexpected non-zero byte fails closed with the exact byte offset.

## Common byte classification and masking rules

Every parsed byte belongs to one of four `FieldKind` variants:

- `Fixed`: structural markers, key labels, delimiters, whitespace, line endings, vendor banner lines, binary headers, and validated zero padding
- `Number`: scalar ASCII or bounded binary integer and floating-point values
- `NumericArray`: binary `u16` lookup tables
- `String(role)`: decoded text or uninitialized slack bytes classified by `StringRole`

The cleaner (`written::clean`) masks a string by its `StringRole` alone, and only a role with the personal flag:

| Role | Masked | Personal flag | Description |
| --- | --- | --- | --- |
| `FormatVersion` | No | No | Fixed version string (`01.00`) |
| `InstrumentModel` | No | No | Closed Waters instrument model name |
| `Timestamp` | No | No | Acquisition or calibration date and time |
| `CalibrationToken` | No | No | Calibration polynomial tag, reference compound, or scan mode |
| `InstrumentEnum` | No | No | Ionization polarity, calibration mode, or `OFF` gas state |
| `InletEnum` | No | No | Inlet degasser state (`Normal`, `Off`, or `On`) |
| `Person` | Yes | Yes | Operator or submitter name (`User Name`, `Submitter`) |
| `MethodPath` | No | No | Workstation path to a method, parameter, or calibration file |
| `SampleText` | No | No | Lab-typed sample name, job code, description, or spare text |
| `HeapSlack` | No | No | Uninitialized process heap slack in `_HISTORY.INF` slot 0 |

The cleaner replaces every non-zero byte in each masked span with ASCII `X` (`0x58`), preserving exact byte lengths and any zero bytes, and verifies the clean copy parses and measures identically.

## _HEADER.TXT

`_HEADER.TXT` is a UTF-8 text file containing CRLF- or LF-terminated `$$ <Key>: <Value>` lines (and optional horizontal-whitespace-only blank lines as `Fixed`). Empty files, whitespace-only files with no `$$ ` lines, NUL bytes, bare CR bytes, and non-empty lines lacking the `$$ ` prefix or `:` delimiter fail closed. Keys are validated even when their value is empty.

### Closed key schema

Version line:

- `Version`: must equal `01.00` (`FormatVersion`). Any other value fails closed.

Vendor and timestamp fields (unmasked, strictly validated):

- `Instrument`: closed Waters model set (`SQ Detector 2`, `ZQ`, `QDa`, `ACQUITY QDa`, `SQD2`)
- `Acquired Date`: `DD-Mon-YYYY` with an English three-letter month
- `Acquired Time`: `H:MM:SS` or `HH:MM:SS`
- `Cal Date`: `MM/DD/YY`, `MM/DD/YYYY`, or `DD-Mon-YYYY`
- `Cal Time`: `H:MM`, `HH:MM`, `H:MM:SS`, or `HH:MM:SS`

Numeric and calibration fields (unmasked, strictly parsed):

- `Solvent Delay`, `Analog Channel 1 Offset` to `Analog Channel 4 Offset`, `Cal Temperature`: ASCII floating-point number
- `Mux Stream`, `Reinjections`: ASCII signed integer
- `Bottle Number`: ASCII unsigned integer or Waters plate coordinate (`<plate>:<row>,<well>`)
- `PIC MRM Function`, `PIC Scan Function`, `ScanWave Func List`: comma-separated ASCII integers
- `Cal MS1 Static`, `Cal MS2 Static`, `Cal Function <N>` (`N` in 1 to 999): comma-separated ASCII floating-point coefficients with an optional trailing `T<digit>` transform tag (for example `T0`)
- `Cal StdDev Function <N>`: ASCII floating-point number or Microsoft CRT special float (`-1.#IND00000000000e0`, `1.#INF...`, `1.#QNAN...`)
- `Cal CoVar <N>`: comma-separated ASCII floating-point numbers (including Microsoft CRT special floats)
- `Cal MS1 Static Params`, `Cal MS1 Dynamic Params`, `Cal MS1 Fast Params`, `Cal MS2 Static Params`, `Cal MS2 Dynamic Params`, `Cal MS2 Fast Params`: nine comma-separated fields consisting of seven ASCII floats, a closed reference compound token (`""`, `Naics2`, or `NaFormatePosES`), and a closed mode token (`""`, `STAT`, `SCN`, or `FAST`)

Free-text fields (any valid UTF-8 value allowed); only `Person` is masked:

- `Person` (`personal = true`): `User Name`, `Submitter`
- `MethodPath`: `Inlet Method`, `Inlet Prerun Method`, `Inlet Postrun Method`, `Inlet Switch Method`, `HPLC Method`, `MS Method`, `Tune Method`, `FractionLynx Method`, `Calibration File`, `Associated Datafile`
- `SampleText`: `Acquired Name`, `Job Code`, `Task Code`, `Laboratory Name`, `Conditions`, `Sample Description`, `SampleID`, `Plate Desc`, `Spare1` to `Spare5`

## _extern.inf

`_extern.inf` stores MS prescan statistics and per-function instrument parameters. Raw lab files use GBK encoding (notably `0xA1 0xE3` for the degree sign `°`). The cleaner does not read `_extern.inf`, which holds no person field, so it ships in GBK as written. The parser requires valid UTF-8 and rejects NUL bytes and invalid sequences.

### Line grammar

- Blank or whitespace-only lines: `Fixed`
- `Parameters for <path>`: `<path>` is `MethodPath` (kept)
- `Prescan Statistics:`: `Fixed` section heading
- `Instrument Parameters - Function <N>:`: `N` in 1 to 999 (`Number`)
- `Parameter File - <path>`: `<path>` is `MethodPath` (kept)
- Tab-separated key-value lines from a closed 20-key set:
  - `Polarity`: closed vendor set (`ES+`, `ES-`, `AP+`, `AP-`, `APCI+`, `APCI-`, `EI+`, `EI-`, `CI+`, `CI-`, `ESCI+`, `ESCI-`)
  - `Calibration`: `None` or `(Dynamic|Static|Fast) <N>`
  - One or two numeric columns (setpoint and optional readback): `Capillary (kV)`, `Cone (V)`, `Extractor (V)`, `RF Lens (V)`, `Source Temperature (°C)`, `Desolvation Temperature (°C)`, `Multiplier (V)`
  - One or two numeric columns or `OFF`: `Cone Gas Flow (L/Hr)`, `Desolvation Gas Flow (L/Hr)`
  - Single numeric column: `LM 1 Resolution`, `HM 1 Resolution`, `Ion Energy 1`, `Initial Average Intensity`, `Initial Average Std Dev`, `Bunch Zero Level`, `Bunch Std Dev`, `Bunch Threshold`, `Spike Removal Std Dev`

## _inlet.inf

`_inlet.inf` is a Waters ACE Experimental Record describing the HPLC pump, UV detector, and autosampler method. Raw lab files use Windows-1252 encoding (`0xB0` for `°`, `0xB5` for `µ`). The cleaner does not read `_inlet.inf`, which holds no person field, so it ships in Windows-1252 as written. The parser requires valid UTF-8 and rejects NUL bytes and invalid sequences.

### Line grammar

- Blank or whitespace-only lines and fixed Waters Alliance 2695 / Waters 2487 UV section banners: `Fixed`
- `Inlet Method File: <path>`: `<path>` is `MethodPath` (kept)
- Pump initial-condition compound lines:
  - `Degasser\t(Normal|Off|On)Stroke Volume\t<float> µlFinal Flow Settings not being held at End of Run\t A%\t+<float> Solvent A`
  - `(B|C|D)%\t+<float> Solvent (B|C|D)`
  - `Column Position\t+Column <uint>Pre-column Volume (µl)\t+<float>`
- Single tab-separated numeric parameters: `Flow (ml/min)`, `Flow Ramp`, `Stop Time (mins)`, `Column Temperature (°C)`, `Column Temperature Limit (°C)`, `Min Pressure (Bar)`, `Max Pressure (Bar)`, `Pre-column Volume (µl)`, `Needle Depth (mm)`, `Sample Temperature (°C)`, `Sample Temperature Limit (°C)`, `Purge Loop Volumes`
- Gradient timetable: `The gradient Timetable contains <uint> entries which are :` followed by seven-column tab-separated numeric rows (`Time`, `A%`, `B%`, `C%`, `D%`, `Flow`, `Curve`)
- UV detector channels: `Channel <uint>,  Wavelength=<float> nm,  SampleRate=<float> points per second`
- Autosampler injection volume: `Injection Volume (ul)   -   <float>`

## _HISTORY.INF

`_HISTORY.INF` is a little-endian binary processing-history file. The registry classifies it as `BINARY` and `PARSED`.

### Binary layout

Every valid `_HISTORY.INF` has exact byte length `2052 + (N + 1) * 123`, where `N` is the 16-bit record count at bytes `2..4` (`1 <= N <= 64`, observed 1 to 6 across 629 unique files).

```text
Offset  Size      Field
0       2         max_functions: u16 LE (must equal 512 / 0x0200)          [Fixed]
2       2         record_count: u16 LE (1..=64)                            [Number]
4       1024      func_first_record: [u16; 512] LE (each 0..=N)            [NumericArray]
1028    1024      func_last_record: [u16; 512] LE (each 0..=N)             [NumericArray]
2052    123       slot_0_heap_slack: uninitialized process heap block      [String(HeapSlack)]
2175    123 * N   records[1..=N]: N processing-history records             [Fixed / Number]
```

Table consistency: for every function index `i` in `0..512`, either both `func_first_record[i]` and `func_last_record[i]` are `0`, or `1 <= func_first_record[i] <= func_last_record[i] <= N`.

### Slot 0 heap slack (bytes 2052 to 2175)

MassLynx uses 1-based record indexing and leaves slot 0 uninitialized when writing `_HISTORY.INF`. Across real files, bytes `2052..2060` hold two 8-byte-aligned 32-bit Windows heap pointers, and bytes `2060..2175` hold stale heap memory from earlier operations (often full or partial paths such as `D:\data\...\_HISTORY.INF` or `\...\.RAW\_FUNC003.DAT`, or `_FUNC*.STS` field names). These 123 bytes hold arbitrary process heap contents and no measurement data. They are not a person field, so the cleaner leaves them as written.

### Processing-history records (bytes 2175 to EOF)

Each 123-byte record in `records[1..=N]` is either all zero (`Fixed`) or holds fixed-offset little-endian numeric fields bounded from the 629 real files, with zero padding in all remaining bytes:

| Record offset | Size | Type | Allowed range | Observed values |
| --- | --- | --- | --- | --- |
| `0..2` | 2 | `u16` | 1 to 16 | 1 |
| `10..12` | 2 | `u16` | 0 to 31 | 2 |
| `12..14` | 2 | `u16` | 0 to 31 | 13 |
| `20..22` | 2 | `u16` | 0 to 31 | 21 |
| `55..59` | 4 | `u32` | 1,577,836,800 to 2,051,222,400 (2020 to 2035 Unix epoch) | 1,680,328,073 and 1,714,363,070 |
| `59..61` | 2 | `u16` | 0 to 4,096 | 26 and 257 |
| `63..65` | 2 | `u16` | 0 to 4,096 | 23 and 248 |
| `87..89` | 2 | `u16` | 0 to 255 | 8 and 23 |
| `99..101` | 2 | `u16` | 0 to 16 | 1 |
| `101..103` | 2 | `u16` | 0 to 16 | 1 |
| `109..111` | 2 | `u16` | 0 to 16 | 1 |
| `117..121` | 4 | `f32` | finite 0.0 to 1.0 | 1.0 |

Any out-of-range value or non-zero byte outside these numeric offsets causes the parser to fail closed at that exact offset.

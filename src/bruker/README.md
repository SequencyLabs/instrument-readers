# Bruker TopSpin non-signal format specification

The `bruker` module parses every non-signal file in a Bruker TopSpin NMR dataset byte for byte. Every byte in a parsed file belongs to one typed span: fixed syntax, a number, a numeric array, or a UTF-8 string with an explicit semantic role. The reader fails closed on unrecognized file types, unknown parameter keys, unknown comments, invalid UTF-8, unverified pulse programs, trailing bytes, or Han characters inside unmasked vendor fields.

Because every byte in `BRUKER_ACQUS` and `BRUKER_PROCS` files is typed, those entries carry `.byte_complete(bruker_strings)`, a classifier that types each string the reader keeps, so the cleaner skips its residual roster-name scan on them and masks fields by semantic role alone. Other Bruker files (`unread(r".")`, signal files, and report files) keep the fallback scan.

## Scope and dataset layout

A Bruker TopSpin 3.5, 4.4, or 4.5 experiment directory holds three groups of files:

- signal files (`fid`, `ser`, `1r`, `1i`, `2rr`, `2ri`, `2ir`, `2ii`, `3rrr`, `peaks`, and related spectrum arrays), which `written/signal.rs` validates by binary layout
- binary processed files (`t1_disp`, `t1elim`, `t1peaks`, `t1ints`, `intgap`, and `int`) under `pdata/<n>/`, which `bruker/binary.rs` parses byte for byte
- text metadata, parameter, audit, configuration, export, and pulse-program files, which `bruker/jcamp.rs`, `bruker/text.rs`, and `bruker/constants.rs` parse byte for byte

The file renamer in `written/own_names.rs` replaces non-standard filenames before the reader runs. The dispatcher in `bruker/mask.rs` therefore identifies text files by SHA-256 allowlist and content signature, not by filename alone, and handles both dataset paths and `.mnova` embedded member paths such as `doc.mnova!1/acqus` (routed through `bruker_byte_complete` in `written.rs`). The six binary processed filenames are kept in `written/registry.rs` so they remain identifiable and bypass text decoding. In `written/registry.rs`, `BRUKER_ACQUS` and `BRUKER_PROCS` carry `.byte_complete(bruker_strings)`, a classifier that types each string the reader keeps, so `written/clean.rs` skips its residual roster-name scan on those files, while `unread(r".")`, signal files, and report files still run the fallback scan.

## Typed field model

`bruker/types.rs` defines four span kinds that partition `0..data.len()` without gaps or overlaps:

- `FieldKind::Fixed` for syntax delimiters, headers, labels, boolean tokens (`yes` and `no`), and whitespace; `SpanBuilder::emit_fixed` requires an exact literal byte match, `emit_whitespace` allows only ASCII whitespace, and `emit_rule_chars` allows only explicit separator characters so no fixed span can accept unchecked bytes
- `FieldKind::Number` for a single scalar number in text or binary form
- `FieldKind::NumericArray` for a contiguous sequence of numeric values
- `FieldKind::String(StringEncoding::Utf8, StringRole)` for text whose role decides whether masking applies

Each `StringRole` maps deterministically to a masking action:

| String role | Masked | Personal flag | Description |
| --- | --- | --- | --- |
| `Owner` | yes | yes | `##OWNER=` login name |
| `User` | yes | yes | `##$USER*`, `##$USERA*`, `##$USERP*`, `uxnmr.info` User, export `USER`, and ICON-NMR user ID |
| `LoginStamp` | yes | yes | `login@HOST` stamp on `$$` and `#` timestamp lines |
| `AuditWho` | yes | yes | `WHO` tuple field and `by user '...'` entry in audit trails |
| `AuditHost` | yes | no | `WHERE` host tuple field, `Host:` and `Configured in:` host in `uxnmr.info`, and host tags in audit entries |
| `XmlPerson` | yes | yes | `creator` and `owner` attributes in `peaklist.xml` |
| `Path` | yes | no | Filesystem paths in `$$` comments (including `$$ process`), `##TITLE=`, `##$DATPATH*`, `##$DU*`, `##$MULTDISP*`, non-vendor `##$LAYOUT`, audit trails, `uxnmr.info`, portfolios, projections, tables, `simfit`, `precom.output`, and preprocessor linemarkers |
| `DatasetName` | yes | no | `##$NAME*`, non-vendor `##$SPNAM`, `##$GPNAM`, `##$CPDPRG`, and `##$SUBNAM` entries, audit and portfolio dataset names, `.stc` quoted names, XML `name` attributes (including `vtc_pid_settings`), and export `NAME` |
| `SampleTitle` | yes | no | `title`, `auditc.txt` body, `##$TI`, `##$SAMPLEID`, `##$COMPOUND`, `##$MOL`, `##$NMR`, `##$RACK_ID`, `##$IMPURITIES`, `##$CUSTOM_IMPURITIES`, `##$SHAPE_USER_DEF`, `##$DETAILS`, `##$CHEMSTR`, non-template audit `by user` text, audit `user comment:` text, and XML annotations |
| `LabIdentifier` | yes | no | `##$FQ1LIST` to `##$FQ8LIST`, hardware serial, ethernet, port, and firmware parameters, `##$PROBHD`, `##$EXP`, `##$Description`, `##$OrderNo`, `##$UUID`, `##$Location`, `##$CustRegisterNo`, `##$ServiceNo`, `##$CURPLOT`, non-vendor `##$INSTRUM`/`##$SOLVENT`/`##$PULPROG`/`##$AUNM`/`##$AUNMP`/`##$SREGLST`, `shimvalues` `#$$` headers, `topshimreport` `probe`, `uxnmr.info` `Description`/`Spectrometer`/`Location`/`Bruker Order`, and `parm.txt` `INSTRUM`/`PROBHD` |
| `Timestamp` | no | no | ISO, ctime, and Bruker date or time strings |
| `VendorHeader` | no | no | Standard JCAMP header values (`##TITLE=`, `##ORIGIN=`, `##DATATYPE=`) and vendor table headers |
| `VendorParam` | no | no | Exact closed-set TopSpin hardware, nucleus, solvent, and acquisition parameters |
| `VendorConstant` | no | no | Byte-exact SHA-256 verified vendor files and verified pulse-program bodies |
| `AuditProcess` | no | no | Exact closed-set process names, TopSpin versions, and structured command templates in audit entries |

`SpanBuilder` refuses any file where an unmasked string span contains a Chinese character (`\p{Han}`).

## JCAMP-DX files and audit trails

`bruker/jcamp.rs` parses every Bruker JCAMP-DX parameter file (`acqu`, `acqus`, `acqu2`, `acqu2s`, `proc`, `procs`, `proc2`, `proc2s`, `scon2`, `specpar`, `uxnmr.par`, `curdat2`, `outd`, `shimpar`, `vtu.par`, `mas.par`, `difframp`, waveform and gradient tables, and `.dx` relaxation files) as well as `audita.txt` and `auditp.txt`.

A JCAMP-DX file consists of four record forms:

- standard labeled data records (`##TITLE=`, `##JCAMPDX=`, `##JCAMP-DX=`, `##DATATYPE=`, `##DATA TYPE=`, `##ORIGIN=`, `##OWNER=`, `##DATE=`, `##TIME=`, `##XUNITS=`, `##YUNITS=`, numeric header keys such as `##NPOINTS=`, `##XYPOINTS= (XY..XY)`, `##XYDATA= (X++(Y..Y))`, `##AUDIT TRAIL=`, and `##END=`), with closed vendor allowlists on header values and automatic masking of non-vendor `##TITLE=` values
- private Bruker parameters (`##$<KEY>= <value>`), parsed as empty, scalar number, boolean (`yes` or `no`), angle-bracket scalar (including multiline `##$TI=`), or `(0..N)` numeric, boolean, or string array; empty values and empty `<>` strings still validate `<KEY>` against the known Bruker key set
- `$$` comment lines, limited to four recognized forms: timestamp plus `login@HOST` stamp, `$$ process <path>`, filesystem path, and exact MD5 checksum or column header lines
- `##AUDIT TRAIL=` tuple entries `(index,<when>,<who>,<where>,<process>,<version>,<what>)` with strict validation of `<when>`, `<process>`, and `<version>`, and multiline `<what>` bodies parsed line by line for `ICON-NMR User ID:`, embedded `TITLE=...TITLE_END` user comments (masked as `SampleTitle`), dataset-and-path lines (quoted and unquoted), `by user '...'`, host references, embedded drive paths, MD5 lines, and allowlisted TopSpin audit prose

Any private string key, empty private key, string-array key, or audit line not in the explicit TopSpin allowlists causes a parse error.

## Non-JCAMP text formats

`bruker/text.rs` parses each remaining TopSpin text format with its own grammar:

- `title` and `auditc.txt`: every non-empty body line is typed as `SampleTitle`
- `format.temp`, `format.ased`, and `plot_acqu.form`: `EDIT_PAR COMMAND FILE` header followed by allowlisted `EDIT_PAR` directives
- `uxnmr.info`: `CONFIGURATION INFORMATION` sections with `User:`, `Host:`, `Path:`, `Installed in:`, `Configured in:`, and `Date:` fields typed individually
- `vtc_pid_settings`: `VTC_REG_PID_SET_CH<n>=\` header followed by a `<pid_settings>` XML document validated with `roxmltree` against an allowlist of tags
- `shimvalues`: `#$$` probe and magnet header lines, `#` comments, `<coil> <number>` pairs (including coil names with parentheses such as `(X2-Y2)Z2`), and `SHIM_SETTING [ <n>] <number>` rows
- `topshimreport`: `New TopShim run:` sections with filesystem paths masked as `Path`
- `adcInfo_TRX*.xml`: `<TRX channel="N">` XML documents validated against allowlisted tags and attributes
- `peaklist.xml` and `solventlist.xml`: `<PeakList>` XML documents validated against allowlisted tags and attributes, with exact byte spans extracted for `creator`, `owner`, `name`, `source`, `annotation`, `comment`, and `label`
- `portf` and `portfolio.por`: optional `#!Portfolio` header, entry count line, and `"<path>" "<dataset>" <expno> <procno>` rows (stripping any `corbaloc:...##%` prefix before the dataset path)
- `f1projn`, `f1projp`, `f2projn`, and `f2projp`: `<path> <int> <int> <int>` projection rows
- `multiplet.txt`, `multiplethz.txt`, `daisymultiplet.txt`, `daisymultiplethz.txt`, and `mol2ppm.txt`: `# TOPSPIN` tables with optional leading `# <timestamp> <login@HOST>` stamp and `# <path>` header line
- `parm.txt`, `peak.txt`, `integrals.txt`, and `int1d`: TopSpin tabular exports with `NAME`, `USER`, `DU`, `DATPATH`, `EXPNO`, and `PROCNO` metadata fields typed and masked
- `ct1t2.txt`, `dt1t2.txt`, `pt1t2.par`, and `ppmt1t2.txt`: TopSpin SIMFIT reports and parameter files with inline and next-line `Dataset :` paths masked
- `*.stc`: Shape Tool command lines `st manipulate "<name>" ...` with the quoted name masked as `DatasetName`
- `*.prop`: Java properties files limited to numeric and boolean (`true` or `false`) values
- `fq1list`, `solvents.f1list`, and `lists/f1/*`: frequency mode header (`O`, `P`, `B`, `S`, `sfo`, `bf`, or `HZ`) followed by numeric rows
- `intrng`, `peakrng`, `reg`, and `solvents.reg`: mode header (`A`, `P`, `H`, `S`, or `I`), optional `#` stamp or path lines, and numeric rows
- `difflist`, `baslpnts`, `nuslist`, `automatic`, `t1delay`, `t1elim.txt`, `t1ints.txt`, `t1peaks.txt`, `base_info`, and `lists/vc/*` or `lists/vd/*`: pure numeric lists
- `precom.output`: compiler output with quoted `pulse program: "<path>"` masked
- `watercontent.txt`: `Water Content:` numeric percentage and calculation note

## Vendor constants and pulse programs

`bruker/constants.rs` maintains two sorted SHA-256 allowlists:

- `VENDOR_RAW_SHA256` covers verified unmodified Bruker vendor files (`lists/pp/*` including `.incl` headers, `lists/cpd/*`, `au/src/*`, `lists/form/*`, and standalone `pulseprogram` or `cpdprg2` files)
- `PRECOMP_BODY_SHA256` covers verified preprocessed pulse-program bodies (`pulseprogram.precomp`, `pulseprogram`, and `stanprogram*`)

For preprocessed pulse programs, `text::parse_precompiled_pp` parses every C-preprocessor linemarker `# <line> "<path>" [flags]`. Built-in markers (`<built-in>` and `<command-line>`) stay fixed; every other quoted path is typed as `Path` and replaced with `<PATH>` in a normalized buffer. The reader computes the SHA-256 digest of that normalized buffer and accepts the file only if the digest matches `PRECOMP_BODY_SHA256`. Any lab-edited or unknown pulse program fails closed.

## Binary processed files

`bruker/binary.rs` parses six little-endian binary files under `pdata/<n>/`. None of these files carry text or personal data; the floats in `int`, `t1_disp`, `t1peaks`, and `t1ints` are signal data that nobody types into. The reader validates headers, lengths, index order, sentinels, and real-data numeric bounds, and refuses any truncated, non-finite, out-of-range, or trailing bytes.

| File | Element layout | Validation rules |
| --- | --- | --- |
| `t1_disp` | `f32` tag, `f32` count `N`, `N` finite `(x: f32, y: f32)` pairs, trailing `(0.0f32, 0.0f32)` | `tag == 1.0`, `N` is an exact integer in `1..=10_000`, `x` in `0.0..=1e6`, `y` in `-1e14..=1e14`, exact byte size `8 + 8 * N + 8` |
| `t1elim` | Contiguous `u16` array | Length `1..=100_000` elements, even byte length, every element is `0` or `1` |
| `t1peaks` | Contiguous 16-byte `(i32, f32, f32, i32)` records | Sequence of slices: two headers `(0, x_val, 0.0, 0)` and `(0, 0.0, 0.0, count)` with `count` in `0..=10_000`, `count` finite peak records `(left, pos, val, right)` with `0 <= left <= right <= 4_194_304` and float values in `-1e14..=1e14`, terminated by exact EOF sentinel `(0, -1.0f32, 0.0, 0)` |
| `t1ints` | Same 16-byte slice-and-sentinel layout as `t1peaks` | Same slice header, index ordering, finite value bounds, and EOF sentinel checks as `t1peaks` |
| `intgap` | `count: i32`, then `count` `(start_pt: i32, end_pt: i32)` pairs | `count` in `0..=100_000`, `0 <= start_pt <= end_pt <= 4_194_304`, exact byte size `4 + 8 * count` |
| `int` | Contiguous `f32` cumulative integral array | Length `1..=4_194_304` elements, multiple of four bytes, every value finite in `-1e14..=1e14` |

## Masking and round-trip invariants

All masking goes through the single production `written::Cleaner` pipeline (`written.rs::bruker_byte_complete`), which calls `bruker::parse_file` and `bruker::select_fields_to_mask` and replaces every non-zero byte in each masked span with ASCII `X`. This preserves exact byte offsets and file lengths so TopSpin and downstream parsers keep reading every file cleanly.

Every Bruker non-signal file is either UTF-8 text or pure binary numbers; none hold UTF-16 strings.

`written::measure::changed` verifies that masking leaves all Bruker acquisition and processing measurements unchanged. `written/measure.rs` excludes masked JCAMP parameter keys from the JCAMP parameter digest so masking never triggers a false measurement change.

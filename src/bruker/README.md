# Bruker TopSpin non-signal format specification

The `bruker` module parses every non-signal file in a Bruker TopSpin NMR dataset byte for byte. Every byte in a parsed file belongs to one typed span: fixed syntax, a number, a numeric array, or a string with its encoding and an explicit semantic role. The reader fails closed on unrecognized file types, unverified pulse programs, trailing bytes, and JCAMP-DX records it cannot frame. In a JCAMP-DX file, a value outside its closed allowlist, an unknown `##$` key's name, an unknown `$$` comment, Han text, and any string in a file that is not UTF-8 are read as masked `LabIdentifier` strings, never refused.

The cleaner masks the fields whose role names a person, such as `##OWNER=`, and nothing else (`crates/sequency-instruments/WRITERS.md`, "Vendor files").

## Scope and dataset layout

A Bruker TopSpin 3.5, 4.4, or 4.5 experiment directory holds three groups of files:

- signal files (`fid`, `ser`, `1r`, `1i`, `2rr`, `2ri`, `2ir`, `2ii`, `3rrr`, `peaks`, and related spectrum arrays), which ship as the instrument wrote them and `bruker/document.rs` decodes (see "The measurement document")
- binary processed files (`t1_disp`, `t1elim`, `t1peaks`, `t1ints`, `intgap`, and `int`) under `pdata/<n>/`, which `bruker/binary.rs` parses byte for byte
- text metadata, parameter, audit, configuration, export, and pulse-program files, which `bruker/jcamp.rs`, `bruker/text.rs`, and `bruker/constants.rs` parse byte for byte

The cleaner keeps each file at the lab's path. The dispatcher in `bruker/mask.rs` therefore identifies text files by SHA-256 allowlist and content signature, not by filename alone, and handles both dataset paths and `.mnova` embedded member paths such as `doc.mnova!1/acqus` (routed through `bruker` in `written.rs`). The six binary processed filenames are kept in `written/registry.rs` so they remain identifiable.

## The measurement document

`bruker/document/` decodes one experiment directory into one `BrukerDocument`, the reader side of the contract in `WRITERS.md`, on the shared types of `crate::document`. `read_document` takes each file's path relative to the experiment directory and its bytes, and returns a `Decoded`: the document, and beside it the `ReviewTexts` store that holds the bytes of every text slot. `read_document_dir` reads a directory and every file below it. Paths ignore case and accept `\` separators. A file is named in the document by its position in the list the reader was given (`FileIndex`), never by its path, which can be lab text. `read_acqus`, `read_pdata` and `read_dir` in `bruker.rs`, and the Python `bruker_parse_acqus`, `bruker_read_pdata` and `bruker_read_dir`, are views of this one document and its review store, so they refuse what it refuses.

Every file in the folder is either decoded or a whole-file `DroppedFile` with its position, length and reason: `NotDecoded` for a file the measurement does not use, with the `ALLOWED_DROPPED` pattern that names it, or `Refused` with the reason the reader refused it. A reason holds numbers and the names of keys `jcamp.rs` knows, never the file's text: `params.rs` keeps only the byte offset of a `jcamp.rs` refusal, whose message can quote a value. One refused file loses only itself and the files that need it: a bad `fid` keeps every spectrum, and a bad `procs` keeps every other `procno`. `read_document` fails only when no file at all is readable.

Parameter files (`acqus`, `acqu2s`, `acqu3s`, `procs`, `proc2s`, `proc3s`) are read through `bruker/params.rs`, a key-value view built on the typed spans of `jcamp.rs`, so a parameter file `jcamp.rs` refuses has no values, and a value is never reparsed from its text. Each string of a file that is not UTF-8 is decoded in its own encoding (`Encoding::detect`, below), which its text slot records. A value of another kind than its dedicated field holds, such as `##$NS= <many>`, is refused only for a key a writer needs to place or scale the points (`TD`, `BYTORDA`, `DTYPA`, `NC`, `AQ_mod`, `SW`, `SFO1`, `O1`, `BF1`, `SI`, `XDIM` and the like); for any other key it stays a `Parameter`. A `(0..N)` array must hold `N + 1` values, and every number must be a finite `f64` (a whole number at most `2^53`). The reader also refuses a key written twice in one file, and any number not spelled the one way `params::spelled_number` accepts, so every byte of a number is a number field. Its significant digits, from the first that is not zero, trailing zeros included, are `S` digits, at most 17, and must be the value correctly rounded to `S` digits (C's `%.{S}g`): each value has one digit string for each `S`, so a flipped digit reads as another value or is refused. Since a flip can also turn a digit into a space, or the space before a number into a zero, it also refuses a leading zero, a fraction ending in zero (`1.50`, `0.0`), a point with no digit on one side, a capital `E`, an exponent of zero (`1.5e+00`), an exponent on a zero mantissa (`0e5`) and a whole `-0`. Every line of a parameter file must end the same way, `\n` or `\r\n`, which the document holds as the file's `LineEnding`; a CR must end a line, and a vertical tab or form feed outside a `<...>` string is refused. `jcamp.rs` reads space, tab, CR, LF and form feed alike, and one bit turns a CR into a tab or a form feed, so without these rules such a flip would read as the same file. A tab and a space are more than one bit apart, so which separates two values needs no field. A property test checks, over random values and every `S` from 1 to 17, plain and with Rust's and C's exponents, that no single-bit flip of a number's bytes or the space before it reads as the same value.

Every value of a parameter file is typed. The parameters below are dedicated fields. Every other record is a `Parameter` of its `ParameterFile`: its key, its `(0..N)` count, and each value in file order as a `ParameterValue`:

- a number (`ParameterValue::Whole` or `ParameterValue::Real`, a `Scalar`) with no unit and the domain its grammar gives it: an integer (`Value::Int`, any `i64`) when it is digits with an optional sign, else a decimal (`Value::Decimal`, any finite `f64`). The unit is the one the TopSpin parameter reference gives the key, and the vendor writer writes the number back under the same key. A number that names a thing (`HOLDER`, `EXPNO`, `PROCNO`, serial and part numbers) is a text slot
- a flag, `yes` or `no`
- a string: a constant when its key has a sourced closed table that holds it (nuclei, `SOLVENT`, `PULPROG`, `AUNM`, `AUNMP`, `SREGLST`, `SPNAM`, `CPDPRG`, `EXP`, `AXNAME`, `SPECTYP`, and the JCAMP-DX `##JCAMPDX=`, `##DATATYPE=` and `##ORIGIN=` values), else a text slot, such as `##TITLE=`, `##OWNER=`, `PROBHD` (which holds the probe's serial number) or `LAYOUT` (which may name a lab's own layout)
- the time stamp of a `$$` line, and its login as a text slot
- an empty string, `<>`

A key `jcamp.rs` does not know, private (`##$`) or standard (`##`), is a `Parameter` whose `Key` is a text slot, since its name may be the lab's.

`ParameterFile.value_bytes` counts the bytes of values. Every byte of every file the document holds maps to one field, text slot or dropped region (`Document::fields`, `text_slots` and `dropped`), and the `contract` test checks it:

- `Number`: a number the instrument measured or set, held as a `Scalar` of its quantity, with its unit from `crate::document::Unit` (`None` for a count, a code, a time stamp or a generic parameter) and its `Domain`; the reader refuses a value outside its domain. A byte a bit flip could change without changing the value is structure: a leading `0` (`0.5`), a trailing `0` (`1.50`), an exponent's `e`, and the sign of a whole `-0`. The `$$` stamp is a number in a timestamp grammar, nanoseconds since 1970
- `Constant`: a value of a sourced closed table in `constants.rs` (`NUCLEI`, `SOLVENTS`, `PULSE_PROGRAMS` and the others), held as the table's `&'static str`, never the file's own string; a flag; and the acquisition mode (`AQ_mod`), an `AcquisitionMode`
- a text slot (`TextSlot`): a nucleus, solvent or pulse program outside those tables, `INSTRUM`, the data path and login of the `$$` comment lines, every string of a parameter record outside a closed table, an identifier written as a number, an unknown key's name, and each `pdata/<n>/title`, whole. Each slot records its encoding: ASCII, UTF-8, or for a file that is not UTF-8, GBK, Windows-1252 or Latin-1. Callers may read the data path to link a measurement to its sample, through the review store; no writer takes it
- `Measured`: every point of `fid`, `ser` and each processed spectrum
- structure: `##` framing, keys, `=`, `<` and `>`, whitespace, `(0..N)` counts, `##END=`, `$$ hash MD5` checksum lines, `<>`, the counts and storage codes that size the points (`TD`, `SI`, `BYTORDA`, `DTYPA`, `BYTORDP`, `DTYPP`) when a signal file the document holds checks them, and the zeros padding each acquired row. With no such file, `TD` and `SI` are numbers. `XDIM` is always a number the document holds as written, since `0`, `SI` and any count above it all leave an axis untiled

`BrukerDocument`'s `PartialEq` compares what it holds, numbers and points by their bits: the acquisition, the signal, the processings, and each parameter file's name and parameters. It ignores where values lie, every text slot (a slot equals no slot, since a slot a writer blanks may read back as none, and a slot among a parameter's values equals `<>`), how the `pdata` folders are numbered (only their order), how a processed spectrum is tiled, sizes, and the dropped files.

The `$$` stamp of `acqus` is a `Timestamp` with its UTC offset. `acquired_at` takes `DATE`, and falls back to the stamp.

### The neutral measurement

`Document::measurements` builds one `Measurement::Nmr` for a 1D experiment, one with no `acqu2s` (or no `acqus` the reader reads): the FID of the `fid`, complex for `AQ_mod` 1 or 3 with a dwell of `1 / SW_h`, or real for `AQ_mod` 0 or 2 with a dwell of `1 / (2 SW_h)` (the dwell time `DW` of TopSpin's Acquisition Commands and Parameters, 4.2.0, p. 20), its stored values with the factor `2^NC`, and its detection mode from `AQ_mod`: `qf` single, `qseq` sequential, and `qsim` and `DQD` simultaneous (Processing Commands and Parameters, v007, pp. 62 and 63, under `ft`, and Acquisition Commands and Parameters, p. 16), which the writer carries as `##.ACQUISITION MODE=`; and each 1D processed spectrum with a `1r`, its `1i` as the imaginary part, the factor `2^NC_proc`, its first point at `OFFSET * SF` Hz, its width `SW_p`, its reference `SF`, and `PHC0` and `PHC1`. The parameters are the acquisition's, and a nucleus, solvent or pulse program reaches the open writer only as a constant.

A 2D experiment, one with `acqu2s` and no `acqu3s`, builds one `Measurement::NmrNd`: the `ser` as complex rows with the factor `2^NC` and a dwell of `1 / SW_h`; each processed spectrum with as many axes, each part (`2rr`, `2ii` and so on) a `Quadrant` in file name order, on one `FrequencyAxis` per axis placed as a 1D axis is; and the indirect dimension from `acqu2s`: its nucleus, `SFO1`, `O1`, `TD`, `SW_h` and `FnMODE` (`Undefined` when missing). TopSpin writes no `ND0`, and `IN0` only as the first item of the `IN` array of `acqus`, so the reader does not derive a missing `SW_h` as `1 / (ND0 * IN0)`. The open writer withholds an undefined or echo-antiecho experiment; the reader still builds it. A 3D experiment builds no measurement yet.

The points of every FID and spectrum stay in the document whether or not a measurement holds them. `Document::withheld` returns each one no measurement holds as a `WithheldMeasurement`: its measured regions, its counts, and a gap that `ALLOWED_WITHHELD` (`bruker/document/gaps.rs`) names, with why: a `fid` or `ser` with no `SW_h` above zero in `acqus`; a spectrum with an axis lacking `SF` and `SW_p` above zero and `OFFSET`; a `ser` or multidimensional spectrum whose indirect dimension has no `TD` or no `SW_h` above zero; every `ser` and spectrum of a 3D experiment; one whose `FnMODE` the table lacks; a `ser` of real points, since the neutral `ser` holds complex points only; a 1D processing with a `1i` and no `1r`, since the neutral spectrum holds a real part; and a `fid` or spectrum whose count of dimensions differs from the acquisition's. `measurements` and `withheld` together account for every FID and spectrum, a multidimensional spectrum once for each part.

The document holds:

| Part | Source | Decoding |
| --- | --- | --- |
| Acquisition | `acqus`, then `acqu2s` and `acqu3s` | Per axis: `NUC1`, `SFO1`, `BF1`, `O1`, `SW`, `SW_h`, `TD`, `FnMODE`. Once: `PULPROG`, `SOLVENT`, `INSTRUM`, `TE`, `NS`, `DS`, `RG`, `D`, `DATE`, `GRPDLY`, `DECIM`, `DSPFVS`, `DIGMOD`, `AQ_mod`, and the `$$` data path and stamp |
| `fid` or `ser` | `BYTORDA`, `DTYPA` (0 for `i32`, 2 for `f64`), `TD`, `NC`, `AQ_mod`, and each indirect `TD` | One row for a `fid`, and the product of the indirect `TD` for a `ser`. Each row is stored bare or padded with zeros to a whole number of 1,024 bytes; a row whose padding is not all zero, or a last block with bytes other than zero after its `TD` values, is refused. `AQ_mod` 1 (qsim) and 3 (DQD) give `TD / 2` complex points in each row; 0 (qf) and 2 (qseq) give `TD` real points, as nmrglue reads them. Each value is the stored point, and `Storage::factor` (`2^NC`) scales it |
| Each `pdata/<procno>` with a `procs` | `BYTORDP`, `DTYPP`, `NC_proc`, and per axis `SI`, `XDIM`, `SF`, `OFFSET`, `SW_p`, `AXNUC` | Every file named a digit `d` then `d` letters `r` or `i` (`1r`, `1i`, `2rr`, `2ri`, `2ir`, `2ii`, `3rrr` and so on). The letters give the part along each axis, F2 first. A spectrum has `SI` points on each axis and is stored in submatrices of `XDIM` points per axis, the submatrices and the points within each in row-major order with the slowest axis first. The reader untiles it to row-major order, as nmrglue's `bruker.reorder_submatrix` does. Each value is the stored point, and `Storage::factor` (`2^NC_proc`) scales it |

A `TD` of 0 in `acqus` means the acquisition stopped before TopSpin wrote it. The reader then takes `TD` from `acqu` when that `TD` gives exactly the size of the `fid`, and records `TdSource::Acqu`; otherwise it refuses the `fid`.

The reader keeps the stored samples with the power of two that scales them, and refuses a point that the scaling does not keep exactly or that is not a finite number, so every value maps back to its stored bits. It does not shift the FID by its group delay (`GRPDLY`), apodize or phase it; the group delay is a number in the document.

The reader refuses a file whose sizes depart from its headers: a `fid` or `ser` other than its rows of `TD` values, bare or padded, a spectrum other than the product of its `SI` values, an odd `TD` for complex points, an `XDIM` that does not divide `SI`, a `DTYPA` or `DTYPP` other than 0 or 2, a missing `BYTORDA`, `DTYPA`, `AQ_mod`, `BYTORDP`, `DTYPP`, `TD` or `SI`, a `ser` with no `acqu2s`, a spectrum with no readable `procs`, and an experiment with both a `fid` and a `ser`. A row whose padding is not all zero is refused too, so no byte of a `fid` or `ser` is dropped.

`written/measure.rs` still reads parameters through the lenient `parse_jcamp`, `parse_acqus_bytes` and `parse_procs_bytes`, and `mnova.rs` through `parse_acqus_fields`: the cleaner's measurement digest hashes every key of masked files, and the MestReNova reader cannot fail, so moving them onto the document would change what they accept.

### Sourced closed tables

The document's closed tables are in `constants.rs`: `NUCLEI`, `SOLVENTS`, `PULSE_PROGRAMS`, `AU_PROGRAMS`, `PROCESSING_AU_PROGRAMS`, `SCALING_REGION_FILES`, `SHAPES`, `DECOUPLING_PROGRAMS`, `PARAMETER_SETS` and `JCAMP_HEADERS`. Each entry is a value and its source:

- a page of a Bruker TopSpin manual: the acquisition and processing references, and the pulse program catalogues
- an open NMR reader's code (`Source::Published`), pinned to a full 40-character commit and never to a test or data path: ssNake's isotope table and NMRFx's solvent names, spelled as NMRFx spells them
- Bruker's example data (`Source::VendorExample`): TopSpin's `exam1d_1H` `procs`, for the three JCAMP-DX header values, named by the vendor example set and file, with the copy read noted at its full commit hash. Its `acqus`, `pdata/1/procs` and `audita.txt` in some copies are another lab's, and source nothing

A lab's files are never a source, and an open reader's test data is a lab's files. A value no table holds reads as a text slot, and a key with no table, such as `PROBHD`, `LAYOUT`, `AXNAME` or `SPECTYP`, reads as text slots. The cleaner's older `VENDOR_*` allowlists, which decide what `jcamp.rs` and `text.rs` keep unmasked, record no sources and are not closed tables of the document; they go with the cleaner. The JCAMP-DX NMR writer's `Nucleus`, `Solvent` and `PulseProgram` take their values from those allowlists, and the `contract` test checks that every sourced nucleus, solvent and pulse program is among them, so none is lost on the way to the open file.

### Allowed dropped files

`ALLOWED_DROPPED` (`&[AllowedDrop]`, the document's `Document::ALLOWED_DROPPED`) names each file of the experiment folder the reader may drop whole, with its reason. Paths are relative to the experiment folder, lowercase, with `<n>` for a run of digits. There is no other entry: a file it does not name, or one the reader refuses, fails coverage (`BrukerDocument::uncovered`).

| Reason | Files |
| --- | --- |
| TopSpin's current, editable copy of a parameter file; the document reads the file as acquired or processed (`acqus`, `procs`) instead | `acqu`, `acqu2`, `acqu3`, `pdata/<n>/proc`, `pdata/<n>/proc2`, `pdata/<n>/proc3` |
| spectrometer configuration and state, not the measurement | `adcinfo_trx1.xml`, `adcinfo_trx2.xml`, `adcinfo_trx3.xml`, `format.ased`, `format.temp`, `pdata/<n>/curdat2`, `priority`, `prosol_history`, `scon2`, `shimvalues`, `specpar`, `topshimreport`, `uxnmr.info`, `uxnmr.par`, `vtc_pid_settings` |
| a copy of a TopSpin pulse, decoupling, gradient, shape or AU program the experiment ran: program text, not the measurement | `au/src/au_assure`, `au/src/au_getlcosy`, `au/src/au_zg`, `au/src/au_zg135`, `au/src/au_zg_single_h2o`, `au/src/proc_1d`, `au/src/proc_1dapks`, `au/src/proc_2dhom`, `au/src/proc_2dphf2hetpl`, `au/src/proc_2dpl`, `au/src/proc_assureshim`, `au/src/proc_cpd135`, `lists/cpd/garp4`, `lists/cpd/garp4.p61`, `lists/cpd/waltz16`, `lists/cpd/waltz65`, `lists/gp/ea`, `lists/gp/smsq10.100`, `lists/pp/avance.incl`, `lists/pp/cosygpmfqf`, `lists/pp/delay.incl`, `lists/pp/deptsp135`, `lists/pp/deptsp45`, `lists/pp/deptsp90`, `lists/pp/grad.incl`, `lists/pp/hmbcgpndqf`, `lists/pp/hsqcedetgpsisp2.3`, `lists/pp/mlevphpp`, `lists/pp/noesygpphpp`, `lists/pp/noesyigld1d`, `lists/pp/roesyphpp.2`, `lists/pp/sysconf.incl`, `lists/pp/zg2h.2`, `lists/pp/zg30`, `lists/pp/zgesgp`, `lists/pp/zggd30`, `lists/pp/zgig`, `lists/pp/zgpg30`, `lists/wave/crp60,0.5,20.1`, `lists/wave/crp60_xfilt.2`, `lists/wave/crp60comp.4`, `lists/wave/sinc1.1000`, `precom.output`, `pulseprogram`, `pulseprogram.precomp`, `stanprogram<n>` |
| TopSpin's audit trail of the dataset: users, times and commands, not the measurement | `audita.txt`, `pdata/<n>/auditp.txt` |
| a TopSpin list the experiment read (a non-uniform sampling schedule, frequency or counter list), not decoded yet | `fq1list`, `lists/vc/automatic`, `nuslist` |
| display, plot or output settings, or a preview image, not the measurement | `lists/form/plot_acqu.form`, `pdata/<n>/assocs`, `pdata/<n>/clevels`, `pdata/<n>/multiplet_options.prop`, `pdata/<n>/outd`, `pdata/<n>/parm.txt`, `pdata/<n>/portf`, `pdata/<n>/portfolio.por`, `pdata/<n>/thumb.png`, `pdata/<n>/used_from` |
| peaks, integrals, multiplets, projections or a quantitative result derived from the spectrum: measurement data the document does not decode yet | `pdata/<n>/cmcq`, `pdata/<n>/daisymultiplet.txt`, `pdata/<n>/daisymultiplethz.txt`, `pdata/<n>/f2projn`, `pdata/<n>/f2projp`, `pdata/<n>/int_labels.txt`, `pdata/<n>/integrals.txt`, `pdata/<n>/intrng`, `pdata/<n>/mol2ppm.txt`, `pdata/<n>/multiplet.txt`, `pdata/<n>/multiplethz.txt`, `pdata/<n>/peaklist.xml`, `pdata/<n>/peakrng`, `pdata/<n>/peaks` |

## Typed field model

`bruker/types.rs` defines four span kinds that partition `0..data.len()` without gaps or overlaps:

- `FieldKind::Fixed` for syntax delimiters, headers, labels, boolean tokens (`yes` and `no`), and whitespace; `SpanBuilder::emit_fixed` requires an exact literal byte match, `emit_whitespace` allows only ASCII whitespace, and `emit_rule_chars` allows only explicit separator characters so no fixed span can accept unchecked bytes
- `FieldKind::Number` for a single scalar number in text or binary form
- `FieldKind::NumericArray` for a contiguous sequence of numeric values
- `FieldKind::String(StringEncoding::Utf8, StringRole)` for text, whose role says whether it names a person

Each `StringRole` decides whether the cleaner masks a string: only a person's is masked.

| String role | Masked | Personal flag | Description |
| --- | --- | --- | --- |
| `Owner` | yes | yes | `##OWNER=` login name |
| `User` | yes | yes | `##$USER*`, `##$USERA*`, `##$USERP*`, `uxnmr.info` User, export `USER`, and ICON-NMR user ID |
| `LoginStamp` | yes | yes | `login@HOST` stamp on `$$` and `#` timestamp lines |
| `AuditWho` | yes | yes | `WHO` tuple field and `by user '...'` entry in audit trails |
| `AuditHost` | no | no | `WHERE` host tuple field, `Host:` and `Configured in:` host in `uxnmr.info`, and host tags in audit entries |
| `XmlPerson` | yes | yes | `creator` and `owner` attributes in `peaklist.xml` |
| `Path` | no | no | Filesystem paths in `$$` comments (including `$$ process`), `##TITLE=`, `##$DATPATH*`, `##$DU*`, `##$MULTDISP*`, non-vendor `##$LAYOUT`, audit trails, `uxnmr.info`, portfolios, projections, tables, `simfit`, `precom.output`, and preprocessor linemarkers |
| `DatasetName` | no | no | `##$NAME*`, non-vendor `##$SPNAM`, `##$GPNAM`, `##$CPDPRG`, and `##$SUBNAM` entries, audit and portfolio dataset names, `.stc` quoted names, XML `name` attributes (including `vtc_pid_settings`), and export `NAME` |
| `SampleTitle` | no | no | `title`, `auditc.txt` body, `##$TI`, `##$SAMPLEID`, `##$COMPOUND`, `##$MOL`, `##$NMR`, `##$RACK_ID`, `##$IMPURITIES`, `##$CUSTOM_IMPURITIES`, `##$SHAPE_USER_DEF`, `##$DETAILS`, `##$CHEMSTR`, non-template audit `by user` text, audit `user comment:` text, and XML annotations |
| `LabIdentifier` | no | no | `##$FQ1LIST` to `##$FQ8LIST`, hardware serial, ethernet, port, and firmware parameters, `##$PROBHD`, `##$EXP`, `##$Description`, `##$OrderNo`, `##$UUID`, `##$Location`, `##$CustRegisterNo`, `##$ServiceNo`, `##$CURPLOT`, non-vendor `##$INSTRUM`/`##$SOLVENT`/`##$PULPROG`/`##$AUNM`/`##$AUNMP`/`##$SREGLST`, `shimvalues` `#$$` headers, `topshimreport` `probe`, `uxnmr.info` `Description`/`Spectrometer`/`Location`/`Bruker Order`, and `parm.txt` `INSTRUM`/`PROBHD` |
| `Timestamp` | no | no | ISO, ctime, and Bruker date or time strings |
| `VendorHeader` | no | no | Standard JCAMP header values (`##TITLE=`, `##ORIGIN=`, `##DATATYPE=`) and vendor table headers |
| `VendorParam` | no | no | Exact closed-set TopSpin hardware, nucleus, solvent, and acquisition parameters |
| `VendorConstant` | no | no | Byte-exact SHA-256 verified vendor files and verified pulse-program bodies |
| `AuditProcess` | no | no | Exact closed-set process names, TopSpin versions, and structured command templates in audit entries |

`SpanBuilder` gives a string that holds a Chinese character (`\p{Han}`) the lab-text role `LabIdentifier`, when its role is not lab text already.

After masking an audit trail's `WHO` field, the cleaner writes the trail's `$$ hash MD5` again (`bruker::rehash_audit`): TopSpin's hash is the MD5 of every byte before the `##END=` line, with each CRLF read as LF.

## JCAMP-DX files and audit trails

`bruker/jcamp.rs` parses every Bruker JCAMP-DX parameter file (`acqu`, `acqus`, `acqu2`, `acqu2s`, `proc`, `procs`, `proc2`, `proc2s`, `scon2`, `specpar`, `uxnmr.par`, `curdat2`, `outd`, `shimpar`, `vtu.par`, `mas.par`, `difframp`, waveform and gradient tables, and `.dx` relaxation files) as well as `audita.txt` and `auditp.txt`.

A JCAMP-DX file consists of four record forms:

- standard labeled data records (`##TITLE=`, `##JCAMPDX=`, `##JCAMP-DX=`, `##DATATYPE=`, `##DATA TYPE=`, `##ORIGIN=`, `##OWNER=`, `##DATE=`, `##TIME=`, `##XUNITS=`, `##YUNITS=`, numeric header keys such as `##NPOINTS=`, `##XYPOINTS= (XY..XY)`, `##XYDATA= (X++(Y..Y))`, `##AUDIT TRAIL=`, and `##END=`), with closed vendor allowlists on header values and automatic masking of non-vendor `##TITLE=` values
- private Bruker parameters (`##$<KEY>= <value>`), parsed as empty, scalar number, boolean (`yes` or `no`), angle-bracket scalar (including multiline `##$TI=`), or `(0..N)` numeric, boolean, or string array; a `<KEY>` outside the known Bruker key set is a masked `LabIdentifier` string, so its record still reads
- `$$` comment lines, limited to four recognized forms: timestamp plus `login@HOST` stamp, `$$ process <path>`, filesystem path, and exact MD5 checksum or column header lines
- `##AUDIT TRAIL=` tuple entries `(index,<when>,<who>,<where>,<process>,<version>,<what>)` with strict validation of `<when>`, `<process>`, and `<version>`, and multiline `<what>` bodies parsed line by line for `ICON-NMR User ID:`, embedded `TITLE=...TITLE_END` user comments (masked as `SampleTitle`), dataset-and-path lines (quoted and unquoted), `by user '...'`, host references, embedded drive paths, MD5 lines, and allowlisted TopSpin audit prose

A string value outside the TopSpin allowlists, under a known or an unknown key, is a masked `LabIdentifier` string. An audit line outside them still causes a parse error, as do a record with no `=`, a line that is no record, a non-number in a numeric array, and content after `##END=`.

In a JCAMP-DX file that is not UTF-8, each string with a byte past ASCII is a masked `LabIdentifier` string, and each is decoded on its own by `Encoding::detect` in `crate::document`, the one detection every reader uses, whose documentation gives its order (ASCII, UTF-8, GBK, Latin-1, Windows-1252) and the strings the bytes alone cannot settle. So one file can hold a GBK string and a Windows-1252 one. Its ASCII bytes parse as they are. A string keeps its bytes whatever the encoding, so the choice only changes how a reviewer sees it. The cleaner still refuses such a file whole, because Bruker declares UTF-8 for its text files (`written/text.rs`).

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

All masking goes through the single production `written::clean` pipeline (`written.rs::bruker`), which calls `bruker::parse_file` and `bruker::select_fields_to_mask`, keeps the fields whose role names a person, and replaces every non-zero byte in each with ASCII `X`. This preserves exact byte offsets and file lengths so TopSpin and downstream parsers keep reading every file cleanly.

Every Bruker non-signal file is either UTF-8 text or pure binary numbers; none hold UTF-16 strings.

`written::measure::changed` verifies that masking leaves all Bruker acquisition and processing measurements unchanged. `written/measure.rs` excludes masked JCAMP parameter keys from the JCAMP parameter digest so masking never triggers a false measurement change.

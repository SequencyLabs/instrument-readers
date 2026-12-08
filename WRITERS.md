# One reader, two writers

Each instrument format has one reader and two writers. The reader turns a lab's files into one typed document. The vendor writer builds a new vendor-format file from that document, and the open writer builds open-format files from it. Neither writer ever copies a byte from the lab's files.

The document is the single source of truth. A value the reader did not decode is not in the document, so no writer can ship it. The coverage check below catches a gap in a reader, because every byte the reader skipped must be a dropped region, and a non-zero one must be named in the format's `ALLOWED_DROPPED`. A gap never shows up as lab text in a buyer's hands.

## Scope, as of December 8, 2026

This section overrides the rest of this file where they differ:

- readers serve the open-format writers. They type only the measurement and the acquisition settings an allowlist names.
- every other metadata byte is a dropped region. It needs no source, no typing and no text slot.
- the flip checks apply to what is read. A dropped region passes when its flips leave the document as it was.
- vendor-format writers are dropped. A vendor file ships only when a buyer picks it instead of open data, with known person fields masked.
- mass spectrometry data ships as vendor files only. No open writer takes it: buyers convert vendor MS files with ProteoWizard `msconvert`.
- UV and diode-array absorbance with its wavelength goes to mzML, since the ANDI template has no place for a wavelength. A UV trace with no wavelength goes to mzML too when a point or a time is not exactly a 32-bit float, the ANDI template's type.
- other detector channels go to ANDI, when the template and the reader's closed tables have a place for all they hold.

This replaces cleaning in place: copying the lab's file and masking what the cleaner recognizes. Formats move to this contract one at a time. A format still on the old cleaner keeps it until its writers pass the checks below.

## Where the code lives

Every format on this contract uses the shared types in the `crate::document` module:

- `Text`, a text slot: its region and encoding, and no byte of its value
- `Encoding`, how a slot's bytes are encoded. `Encoding::detect` is the one detection every reader uses for a value whose encoding the format does not record: ASCII, then UTF-8, then GBK, then Windows-1252 or Latin-1. Its doc states the rules and the ambiguities that remain. `Latin1` maps each byte to the code point of the same value. `Bytes` is for a binary identifier a reader sets explicitly; detection never returns it, and the review store shows it as hex. `contains_han` is the one Han-script test.
- `ReviewTexts`, the review store that holds each text slot's bytes, and `Decoded`, which a reader returns: the document beside its review store
- `Region`, a run of bytes: a `FileIndex`, an offset and a length
- `Dropped`, a dropped region: its `Region` and a static name that `ALLOWED_DROPPED` can list
- `Field` and `FieldKind`, the region of each decoded field and whether it is a measured value, a number the instrument measured or set, a constant, structure or a coder tail
- `Domain`, the allowed range or grammar of a scalar number, and `Scalar<Q>`, a number that refuses any value outside its quantity's domain
- `Unit`, one closed table of units for all formats, each unit with its source
- `Source` and `Entry`, the source of a closed-table entry, recorded next to its value
- the `Document` trait, which lists a document's fields, text slots and dropped regions, exposes `ALLOWED_DROPPED`, and builds its neutral measurements, a `Vec<Measurement>`. Its `withheld()` lists the data the document holds that the measurements leave out, each a `WithheldMeasurement`: the regions that hold it, a name `ALLOWED_WITHHELD` lists with its reason, and its counts. Both default to empty.

A region names its file by position in the list of files the reader was given, not by name. A file name in a lab's folder or archive can be lab text, and a region is public to every caller. A reader of a folder takes its files in a fixed order, such as sorted by name. A reader of an archive takes the archive's members as its files, in the archive's order. The container's own bytes are not in that list, since the vendor writer lays out its own container.

Each format has:

- a reader, `src/<format>/document.rs`, whose `read_document` returns a `Decoded`: the format's document type, which implements `Document`, and the `ReviewTexts` that hold its text slots' values
- a vendor writer, `src/rebuild/<format>.rs`, whose `write` takes the document and returns bytes
- `ALLOWED_DROPPED`, a constant in the format's module that names each dropped region the format allows, with its reason. The harness reads it, and the format README quotes it.
- `ALLOWED_WITHHELD`, when the format withholds data from its open writers: each name, with its reason. The harness reads it, and the format README quotes it.
- a README that says which document fields the open files carry and which stay in the vendor file only
- a module in the `contract` test that implements its `Format` hooks: fixtures, the reader, the checksum and length fix-up, and the counts its headers declare

The format has no other decoder. Plots, the cleaner and every other caller read the document. When a format moves to this contract, its older decode functions are rebuilt on the document and their own parsing is deleted. A helper that reads only part of a file, such as one scan by byte range, calls the same field decoders the reader uses. `src/written` is the old cleaner. A format's cleaner, and every table the new reader takes from it, moves out or is deleted once the format's vendor writer passes the checks.

## The document

A reader returns one document per measurement. Every field in it has one of these types:

- number: a scalar or an array, with its unit from `Unit`
- constant: an exact value from a closed table of vendor values or our own values
- text: a slot where the lab or the instrument wrote something, such as a sample name, an operator, a comment or a serial number
- structure: counts, offsets, lengths, checksums, ordering, padding and file layout, which the writers recompute

There is no type for opaque bytes. A reader that meets bytes it cannot type records them as a dropped region. It does not carry them.

A folder or archive is read in full. Every file in it is either decoded or recorded as a dropped region that covers the whole file.

### Numbers

Every scalar number field declares its `Domain`: an integer or decimal range, or a grammar such as a timestamp. A value outside its domain fails the read. A number field is a scalar the instrument measured or set, such as a temperature, a flow, a frequency, a bench parameter or an acquisition time. The document holds it and the vendor writer carries it exactly, and the open writer carries it too when the format README says so. Its domain is the only guard on it: bytes that read as a value inside the domain are carried as that value, whatever wrote them. A number stored as digits in text is parsed into a number with a domain. Its digit string is never kept.

An array needs no domain if it holds measured values: intensities, m/z values, absorbances, FID points, retention times, status readings and calibration coefficients. The offset and count of every array come from header fields in the measurement's own files, never from where the reader happens to stop. Bit flags and other arrays that are not measured values are decoded into numbers or constants element by element.

A number that names something rather than measuring it is a text slot. That covers sample, vial, sequence, processing and serial numbers, and any other identifier the lab or the instrument assigns.

### Constants

A closed table holds only values from a source outside the lab's files: the vendor's documentation, the vendor's software or example files, a published standard, or a published open-source reader of the format, pinned to a commit. Many vendor formats have no public specification, so for some codes an open-source reader is the only outside source. Each entry records its source in the code, next to the value, as a `Source`. A value seen only in a lab's files does not enter a table. It reads as a text slot.

A value missing from a closed table becomes a text slot. If a writer needs the value to place or scale the numbers, such as a data type, a unit or a byte order, the reader refuses the file instead.

### Text slots

A text slot holds the lab's value only for review. No writer writes it, and that includes stored English translations. The open writer leaves it out. The vendor writer writes it blank: zero bytes at the format's fixed length in a fixed-width binary field, a zero length in a length-prefixed one, or the format's empty value in a text format, such as `<>` in a Bruker parameter file. The lab's string length never shows in the output.

Lab text is kept out of the writers' types. A document's `Text` holds only the slot's region and encoding. The slot's bytes are in a separate review store, `ReviewTexts`, keyed by region, which `read_document` returns beside the document in a `Decoded`. The internal pipeline takes both: the review app reads the store, and so does linking a reading by its run name. A vendor writer takes the document alone, and an open writer takes a `Measurement`, so no writer can reach a slot's value through the types it is given. `ReviewTexts` implements no `Display`, `Deref`, `AsRef` or `Serialize`, and its `Debug` shows only how many slots it holds. The harness checks that each reader's store holds exactly the document's text slots, each holding the file's bytes at its region.

## The vendor writer

The vendor writer builds the vendor file from nothing. A binary file starts as a zeroed buffer. A text file, such as a Bruker `acqus`, a Waters `_HEADER.TXT` or an OpenLab XML file, is written line by line from the document in the format's own layout. The writer writes:

- every number and constant at the place the format puts it
- each text slot blank, as above
- every structure field recomputed: offsets, lengths, checksums, `.chk` files, archive directories and padding

In a binary file, bytes the format needs but the document does not hold are zero. Dropped regions are not written. The writer lays the file out without them, so offsets can differ from the lab's file.

The container is ours. That covers zip, OLE2 and netCDF files, folders and the files in them:

- no comments, extra fields or unused space we did not lay out
- file, folder and member names are vendor constants, such as `fid`, `acqus` or `_FUNC001.DAT`, or names the release makes. A processing folder such as Bruker `pdata/3` is renumbered from 1.
- container timestamps, such as zip times, OLE2 times and file modification times, are a fixed value

An acquisition time that the format stores in its own header is a measured number, not container metadata. It ships with the measurement.

Our own reader reading a vendor file back proves only that the reader and the writer agree. Open-source readers of vendor formats do not prove more: they are reverse-engineered, they read only part of a file, and they accept files the vendor's software rejects. Before we offer a format's vendor files to buyers, its rebuilt files must also pass two checks, tracked in [issue #1686](https://github.com/SequencyLabs/sequencylabs/issues/1686):

- the vendor's own reader library, such as Thermo RawFileReader or the vendor DLLs that ProteoWizard `msconvert` loads, reads every rebuilt fixture to the document's values
- a chemist opens a handful of rebuilt files in the vendor's software and confirms they display and process normally

Bruker TopSpin, Chromeleon, OpenLab, LabSolutions and MestReNova have no reader library we can call, so their formats need only the chemist's check.

## The open writer

The open writer turns the document into a set of neutral measurements, then writes each in an open format:

- UV and diode-array absorbance with its wavelengths, an `AbsorbanceRun`: one mzML file holding each absorption chromatogram with its detection wavelength when known, and the diode-array cube as one absorption spectrum per time point with every wavelength, as ProteoWizard writes it: an "electromagnetic radiation spectrum" and a "profile spectrum" with a "wavelength array" in nanometers, with no MS level. Its intensity arrays are in absorbance units, where ProteoWizard writes detector counts. The file has no mass spectra. Its instrument is the vendor's instrument model term and its source file the vendor container's format term, from closed enums, or the generic terms when unknown.
- any other detector channel, such as a UV trace with no wavelength and 32-bit points: netCDF in the ANDI chromatography layout, one file per channel, when the template and the reader's closed tables have a place for all it holds

A reader emits a UV trace that has a wavelength as an absorption chromatogram in an `AbsorbanceRun`, not as an ANDI `Channel`. `export::absorbance_route` is the one rule for where a UV trace goes, and every reader that emits one calls it.
- NMR: JCAMP-DX, with the FID and every processed spectrum at full resolution, 1D and 2D
- infrared and ultraviolet spectra: JCAMP-DX, every point

Every JCAMP-DX number prints as a positional decimal, never in exponent form, since some readers misread `e`: the Python `jcamp` 1.2.2 reader reads `1e-7` as three values. A point keeps the type its vendor file stores it in, so an `f32` prints in its own shortest form, `0.0000001`, and parses back as an `f32` to the stored bits. `##FIRSTY` is the first data value as printed, times `##YFACTOR`. The JCAMP-DX writers share one module, `export::jcamp`, for formatting, parsing and the self-check. A spectrum's acquisition time is `##LONGDATE`, in UTC.

`tests/python/test_jcamp_reader.py` reads every JCAMP-DX golden with the `jcamp` reader. `jcamp` gives no arrays for an NTUPLES file, such as an NMR FID: it keeps only the last page's lines, as text. The test parses those pages with `jcamp`'s own data-line tokenizer, but nmrglue is the reader that checks the 1D NMR goldens as files.

A 2D NMR experiment is written in the nD NMR form of JCAMP-DX 6.0, `export::jcamp_nmr_2d`, following the draft "README for the JCAMP-DX nD-NMR test file round robin" (`http://www.jcamp-dx.org/drafts/readme.pdf`). Each increment or F1 row gets its own `##PAGE`.

The `ser` rows are evenly spaced in `T1`: row `k` is at `k / (n * SW_h)`, from the indirect dimension's spectral width and the draft's `n` for its `FnMODE`. So the draft's `SW1 = (VAR_DIM_T1 - 1) / (n * (LAST_T1 - FIRST_T1))` gives `$F1 SW_h`. `n` is 1 for QF and 2 for QSEQ, TPPI, States and States-TPPI. It follows Bruker's "Pulse Programming" manual (TopSpin 2.1 version 2.1.1, section 5.1). QF steps the evolution time by `ND0 * IN0 = 1 / SW_h` after every FID, QSEQ and TPPI step half of that after every FID, and States and States-TPPI step all of it after every second FID. For States and States-TPPI the page `T1` values are nominal: the acquisition runs rows `2j` and `2j + 1` at one `d0`, and the even spacing is what the draft's formula needs.

Two modes are withheld as `UnsourcedTiming`. The manual shows no expansion for echo-antiecho, and nmrglue only names it. Undefined means the pulse program has no `mc` statement and processing falls back to `MC2`, so the mode is unknown. A reader that finds no `FnMODE` sets undefined.

`##.ACQUISITION SCHEME` carries the draft's term: `NOT PHASE SENSITIVE` for QF, the one mode Bruker's Table 5.1 lists as phase insensitive, and `TPPI`, `STATES` or `TPPI-STATES`. It is left out for QSEQ, which is phase sensitive but has no term in the draft.

No outside reader reads these files bit for bit. Two readers check them:

- nmrglue 0.12: its `read` returns no data for these files, because it looks for data only under the data types `NMR SPECTRUM` and `NMR FID`, and it keeps only the first real and imaginary page of an NTUPLES file. `tests/jcamp_nmr_2d/test_nmrglue_2d.py` pins that. It then checks every page with nmrglue's private tokenizer (`_readrawdic` and `_parse_data`), bit for bit, with the page values and the attribute table's `##FIRST` and `##LAST`. That checks our text against nmrglue's number parsing, not nmrglue reading the file
- jcampconverter 10.0.2, cheminfo's JCAMP-DX reader: `tests/jcamp_nmr_2d/jcampconverter.test.mjs` reads each golden as a 2D data set. It reads every integer exactly. It parses a decimal digit by digit, so the test allows a float 4 ulp of error and a subnormal read as 0. The test compares the `T1` page values exactly. It compares F2 and `T2` axis values and F1 page values to within 1e-12 relative. jcampconverter gives F1 in ppm of a 13C frequency it estimates from the 1H observe frequency and the gyromagnetic ratio, so the test checks F1 up to that one scale, which must be within 0.1% of the F1 reference. Its 2D matrix holds rows in ascending F1. Building it reverses each page's y values in place when the frequency descends, but not its x values, so the (x, y) pairs it returns for a descending page are misaligned. The test reverses y back to work around this bug

NMRium's loader, `nmr-load-save`, uses jcampconverter 11 and later, which are under CC BY-NC-SA 4.0. We test 10.0.2, the last MIT release, and have not tested NMRium itself.

Each neutral measurement is derived from the document through the `Document` trait. It is not a second source. Its only strings are controlled-vocabulary terms, constants and IDs the release makes.

There is one ID scheme, the `export::id` module. An ID is built from the release's own type, TypeID and part numbers, as `ExportId::release_name` does, and never from a string a caller passes. Every writer in `src/export` takes it. The mzML run ID is the `ExportId`, and its single source file has the fixed ID `source_1`, since mzML IDs must differ from each other.

`export::write` turns any `Measurement` into its open files. The harness's `NO_OPEN_WRITER_YET` lists a measurement kind whose open writer is not built yet, and fails once a writer exists and the list still names it. Every kind has a writer now, so the list is empty. A writer may also withhold a measurement by its own design, such as an ANDI channel with a point at the fill limit (`PointAtFill`). The harness lists each such gap in `OPEN_WRITER_GAPS` (`tests/contract/harness/registry.rs`) with the formats whose reads reach it, skips it in fidelity, and counts each skip in `Tally::writer_gaps` by format and gap, for each fixture as read and each accepted probe. `run` fails when a read hits a gap not listed for its format, and when no fixture or probe of a format hits a gap listed for it, so the list names exactly the gaps reads reach.

The ANDI writer, `export::andi`, follows the AIA template `CHROM12.CDL` ("AIA Specification Version 1.0", 1-26-92), the CDL template of the ASTM E1947 chromatography standard. The ASTM E1947 text was not available: ASTM sells it, and no public copy was found. The template is public as `andichrom/distribution/CHROM12.CDL` in the AIA legacy distribution, [`AIA_MS10.zip`](https://downloads.sourceforge.net/project/andi/andi/AIA%20MS10%20Distribution/AIA_MS10.zip), the file the crate's `andi` reader reads by. `CHROM12.CDL` itself, not the zip, has SHA-256 `89e2e37e341d15a1ab98406f9f6dd5573cc3c2323915f47e20c49c97578e2f70`. The writer writes Category 1, raw data alone, as netCDF classic through the `netcdf3` crate. An open file carries only trainable data: every detector point with its time axis and its scaling, and the template's fixed container values. It writes no other text, and no number it does not need to place a point.

Every number is `float`, as `CHROM12.CDL` declares the time variables, `ordinate_values` and `raw_data_retention`, at lines 95 to 102. netCDF's `float` is a 32-bit IEEE 754 number. The writer never rounds: a channel with a point or a time that is not exactly a `float` is withheld as `NotF32Exact`, a named gap the run reports. A missing point, which a reader holds as NaN, is written as netCDF's default fill for `float`, which `ordinate_values:_FillValue` declares; the template sets none. An infinite point refuses the channel, and so does a point whose magnitude is at or above 9.9e36, `andi::FILL_LIMIT`, which readers take for a missing point:

- the netCDF Users Guide, Appendix A, says a positive `_FillValue` with no valid range defines a valid maximum two units in the last place below it
- netcdf-java 5.5.3, in its enhanced mode, takes any value within a relative 1e-5 of the fill for the fill ([`EnhanceScaleMissingUnsignedImpl.isFillValue`, line 469](https://github.com/Unidata/netcdf-java/blob/v5.5.3/cdm/core/src/main/java/ucar/nc2/dataset/EnhanceScaleMissingUnsignedImpl.java#L469), with `Misc.defaultMaxRelativeDiffFloat`, 1e-5)
- R's ncdf4 1.24 reads a value within `|_FillValue| * 1e-5` of the fill as `NA` ([ncdf.c, line 518](https://github.com/cran/ncdf4/blob/1.24/src/ncdf.c#L518))
- the crate's own `andi` reader skips a value at or above 9.9e36 in magnitude

The Users Guide bounds only the positive side; refusing the negative side too is our choice, as the crate's reader does. The fidelity check compares a missing point with the fill.

The writer writes only names the template lists. It spells `detector_name` and `detector_unit` with the closed tables the crate's `andi` reader reads them by, so a file it writes reads back to the channel's detector and unit. A channel holding what neither the template nor those tables has a place for is withheld whole as `NoTemplateSlot`, not written with it left out: a detector's wavelength, since a UV trace without its wavelength is ambiguous, or a detector or a unit no table spells. Today the detector table spells only UV/Vis absorbance, and the unit table absorbance units, volts, millivolts, microvolts, picoamperes and microsiemens, so a pressure, temperature, fluorescence, light-scattering or conductivity detector, or a unit such as bar or degree Celsius, is a gap until a table sources its spelling.

`detector_minimum_value` and `detector_maximum_value` are left out. `CHROM12.CDL` marks both M1 (lines 87 and 88), but they repeat what the points hold, so the writer writes only the points.

The three time scalars, `actual_run_time_length`, `actual_sampling_interval` and `actual_delay_time`, travel from the source as it stores them, each an `Option` in `Times`, and the writer writes each as stored. It derives none from another: not the run length from the delay, interval and count, and not a delay or an interval from the listed times or the run length. One pure function, `axis` in `src/export/andi.rs`, decides. A channel is written when its stored times place every point: listed times, `raw_data_retention`, written as listed with `uniform_sampling_flag` `N` (the template's line 103: "M1 only if uniform_sampling_flag = N"), or a stored delay and interval, which place point `i` at delay + i × interval. Otherwise it is withheld as `TimeAbsent`, a named gap. A scalar the source does not store is left out, though `CHROM12.CDL` marks all three M12 (lines 95 to 97), as `retention_unit` is when no unit is named: LC sources such as Shimadzu `.lcd`, Chromeleon and ChemStation `.CH` store no run length, and `.CH` no interval, and withholding their channels would lose every point. The run length is not computed, because nothing defines it one way. The template gives no definition, and the ASTM E1947 text is not public. The ANDI/MS specification in the same AIA distribution (`andims/disk1/ANDI_1.ZIP`, `DOC/ANDI_S10.PS`, sections 4.6.22 and 4.6.23) calls it the time to "the acquisition of the last scan" and "actual delay time plus sampling period". OpenChrom at commit `fd4a935` reads it as the last point's time (`AbstractCDFChromatogramArrayReader.java`, line 104), and chromConverter at commit `2e039c7` as n × interval (`R/read_cdf.R`, line 110). Of the 29 AIA test files, the 10 whose delay + n × interval is exactly a `float` store it, and none stores delay + (n − 1) × interval, but OpenChrom would read that value as a stretched axis. A real file's stored run length is often neither, and is kept as stored.

OpenChrom, at commit `723d65a`, reads these files differently from what they hold, in four ways, all in [`AbstractCDFChromatogramArrayReader.java`](https://github.com/OpenChrom/openchrom/blob/723d65a0755fd274ee425f43663ad53da02b07bd/openchrom/plugins/net.openchrom.xxd.converter.supplier.cdf/src/net/openchrom/xxd/converter/supplier/cdf/io/support/AbstractCDFChromatogramArrayReader.java):

- it refuses a channel of fewer than two points (`NotEnoughScanDataStored`, lines 63 to 65); the writer still writes a channel of one
- it reads `ordinate_values` raw, through a plain `NetcdfFile` with no `_FillValue` handling, so a missing point arrives as an intensity of 9.97e36 (line 125)
- it computes the interval as the run length less the delay over the count less one, at [line 103](https://github.com/OpenChrom/openchrom/blob/723d65a0755fd274ee425f43663ad53da02b07bd/openchrom/plugins/net.openchrom.xxd.converter.supplier.cdf/src/net/openchrom/xxd/converter/supplier/cdf/io/support/AbstractCDFChromatogramArrayReader.java#L103), so a stored run length past the last point's time spreads the points
- it never reads `raw_data_retention`: it lays every channel out from `actual_delay_time` and its interval, which it truncates to whole milliseconds with `(int)` (lines 96 to 103), so listed times read as evenly spaced, and an interval of a fraction of a millisecond reads short

A channel's detector and unit are optional. With no detector the file has no `detector_name`, which no category requires. With no unit, `detector_unit`, which Category 1 requires, is the empty string. The template's own example writes one attribute with no value, `detection_method_name`, as a single space, `" "`; the writer writes the empty string instead, since a space is a character a reader would keep. `dataset_date_time_stamp`, when the file was made, is a fixed value. `injection_date_time_stamp` is left out, though the template marks it M12345 (lines 57 and 58): it is text, and not an acquisition setting a model needs. The injection volume is one, and the template's `sample_injection_volume` (line 75) holds it: the writer writes the decimal its source stores, as text, as the template writes it (`"2.0"`). A source that stores it as a number gives the decimal that number is exactly, or none when it is not a decimal of at most 15 digits. The template has no unit for it, so none is written. The other settings a model needs, such as the column, mobile phase, gradient, flow rate and column temperature, have no template slot, nor does the software version, `appl_sw_revision`, so none is written.

The writer writes every time in the unit its source stores it in, the channel's `StoredUnit`, and converts none, so each stored time is written bit for bit. `retention_unit` names that unit, and `CHROM12.CDL` gives the three time scalars "in retention_unit" (lines 94 to 97). The writer spells it with the crate's `andi` reader's time-unit table, so it reads back to the same unit: seconds as `time in seconds`, the template's own example (line 94), and minutes as `Minutes`, as Shimadzu's `CLASSVP.CDF` writes it. No table spells milliseconds, so a channel in milliseconds is withheld as `NoTemplateSlot`. The template has one `retention_unit`, so a channel whose time variables do not share one named unit, whether they name different units or one names a unit beside one that names none, is withheld as `NoTemplateSlot` too, and so is one whose source scales a time with `scale_factor` or `add_offset`, which the template has no slot for. A time variable's empty `units` counts as not given, so it falls back to `retention_unit`. A channel whose source names no unit for any of its times, with neither a `retention_unit` nor a time variable's own `units`, is written with `retention_unit` left out, though the template marks it M12 (line 94): the writer names a unit only when the source does, and assumes none. The template's example spells seconds, but neither it nor any public AIA material states seconds as a default, and the ASTM E1947 text, which might, was not available. A reader that assumes seconds whatever `retention_unit` says reads a file in minutes 60 times short. OpenChrom, at the commit below, reads both spellings by their unit: it takes a `retention_unit` containing `min` as minutes and one containing `sec` as seconds ([`getRetentionTimeScaleFactor`, lines 131 to 143](https://github.com/OpenChrom/openchrom/blob/723d65a0755fd274ee425f43663ad53da02b07bd/openchrom/plugins/net.openchrom.xxd.converter.supplier.cdf/src/net/openchrom/xxd/converter/supplier/cdf/io/support/AbstractCDFChromatogramArrayReader.java#L131-L143)). The writer changes a point in one way only: a missing point, NaN, becomes the fill value, as above. Times must increase: listed times that go back, or, with no listed times, an interval that is not positive, refuse the channel as `TimesNotIncreasing`; equal neighbouring listed times are written as stored. The fidelity check compares the file's `retention_unit` and times with the channel's unit and stored times, bit for bit.

Each channel's file is named by its own ID: the run's `ExportId` with the channel's number, `-C1`, `-C2` and so on, which `export::ids` assigns and `export::write_all` uses. The file is that ID and `.cdf`, and its `experiment_title` is the ID.

The writer's self-check walks the file again with the crate's own netCDF walker, `netcdf::Walk`, which the `andi` reader uses too, checks every name and value against an allowlist, and encodes the header again from the walked values with `Walk::encode_header`: `numrecs`, every name and attribute, and their zero padding. The bytes before the first variable, up to `Walk::header_end`, must equal that header, so text the walk reads past, in padding, fails, and a foreign `numrecs` the walk refuses. A variable named twice fails. The first variable's values must begin where the header ends, each next where the last ends, and the last must end the file.

`export::write_all` writes every channel of a run that it can. A channel the writer refuses does not drop the others: `write_all` returns it in `Written::refused` with its index, its ID and the reason, for the caller to report. A measurement whose file would take a name already written in the run, such as a second spectrum's `spectrum.jdx`, is refused whole as `NameTaken`, so no file overwrites another. `tests/python/test_andi_reader.py` reads every ANDI golden with scipy.

The writers in `src/export` take a neutral measurement and return bytes. They never read files.

## The checks every format must pass

One test harness, the `contract` integration test, runs these checks for every format on this contract through the `Document` trait:

- coverage: every byte of every file in the lab's folder or archive maps to a field or to a dropped region. A dropped region that is not all zero fails the check unless the format's `ALLOWED_DROPPED` names it.
- read-back: the vendor writer's output reads back to the same document, except that text slots are blank, dropped regions are absent and structure fields are recomputed. The harness compares the documents with their `PartialEq`, which every `Document` implements to compare what the document holds, floats by their bits, and not where it lies or which text slots it has. It requires every text slot in the rebuilt files to be all zero bytes, and runs coverage on them. A slot blanked to a zero length may read back as no slot. A format with no vendor writer yet is listed in `NO_VENDOR_WRITER_YET`, and the check fails for a format that is listed but has a writer, or has none but is not listed.
- injection: the harness plants probes in a fixture at every byte offset, then recomputes the fixture's checksums and lengths so the read does not fail on them. Each probe is at least four bytes: a name, a notebook code, Chinese in UTF-8, GBK and UTF-16, and full-width digits. A probe must not appear as a contiguous run of bytes in either writer's output, except inside held values: measured values and number fields that the document holds, each inside its domain. Planting a probe there is allowed, because the reader cannot tell it from a value the instrument measured or set, and the writers carry it exactly as numbers. The domain is the only guard: a probe whose bytes read as an in-domain value survives as that value, and no range can stop that. A probe that spans a held value and a field that is not one must not survive. Whether a probe lies in held values is decided from the document read from the probed files. The harness also searches each output for the probe's text in UTF-8, UTF-16 and GBK, so a writer that decodes and re-encodes a value fails too. A format passes only if some probes were read in held values, and some in a text slot when its fixtures have one, so a fix-up hook that makes every read fail cannot pass.
- honesty: every byte of every field, whatever its kind, must be one the reader holds or checks. The harness flips each bit of every field byte in turn, recomputes checksums and lengths, and reads the result, which must do what the doc of `FieldKind` in `src/document/mod.rs` says for the byte's kind. That doc is the one statement of the rule. When the fix-up undoes the flip, because it recomputes the flipped byte itself, such as a checksum or a length, the harness reads the flipped files without the fix-up, so the reader must check that byte. A format that tags bytes measured to exempt them from injection, or tags them a constant or structure, without holding them, fails. Injection alone cannot catch the last two while a format has no vendor writer: its only output is numbers, so lab text in an unheld constant or structure byte would pass until a vendor writer copied it.
- coder tails: a coder tail is at most the last two bytes of an arithmetic-coded segment of measured data, such as an MQ coder's termination bytes in JPEG 2000 (T.800 Annex C). The coder may not use every bit of its final bytes, so honesty allows a flip there to leave the document and its text slots equal, and `Tally::coder_slack` counts those flips. A flip that leaves the document equal but changes a text slot fails. Coverage fails a coder tail longer than 2 bytes, or one whose previous region in its file is not a Measured field. Injection still searches coder tails, since the document does not hold them, and they are fields, so the dropped-flip check does not flip them. A format tags bytes a coder tail only when its README cites the coder's standard; a reviewer checks the citation.
- dropped flips: a dropped byte is never read into the document. The reader may check it and refuse. The harness flips each bit of every byte of every dropped region in turn, recomputes checksums and lengths as honesty does, and reads the result. The read must refuse, or give a document and text slots equal to the unflipped read's. A flip that changes either fails, and the failure names the format, the dropped region's name, the file, the byte and the bit. Coverage cannot catch this: a reader that drops a byte yet folds it into a value it decodes passes coverage, and honesty never flips the byte.
- registration: `contract` in `tests/contract/harness/registry.rs` places every `VendorFormat` on the contract or not yet, in one exhaustive match, so a new format does not compile until it is placed. A format module names its `VendorFormat`, and the harness fails it while the match does not place that format on the contract.
- fidelity: the open output holds, bit for bit, every document field the format README says it carries. That list includes at least everything the next section requires, and the parameters needed to read it: units, axes, calibration and acquisition settings. Its counts of scans, points and channels, together with the counts of the withheld data, equal the counts the source file declares in its own headers, not only the counts our reader returns. Data is withheld only by a name `ALLOWED_WITHHELD` lists, and only from regions that lie wholly in Measured fields, so the honesty check proves the document holds it. A format's `declared` hook reads those counts from the bytes itself, and the harness counts the open files with its own parser, not the writers' self-checks. Injection compares the counts, withheld data included, again on every probed file the reader accepts, so a reader that sizes an array by where it stops fails once a probe moves that point. The harness cannot check that an array's offset comes from a header field: a reviewer checks that in the reader. The harness cannot tell a text slot tagged Measured or Number and held as numbers from a measurement; a reviewer checks each tag against the format README.

The harness checks itself: `tests/contract/toy.rs` builds a toy format with one broken variant per check, and each check must fail its variant. Among them: a reader that leaks a probe spanning a text slot and a measured value, a writer that decodes and re-encodes text, a vendor writer that changes a point or keeps a dropped region, a reader that tags its text slot as measured, a reader that tags a byte of its magic number a constant without checking it, a reader that tags its unchecked trailer as structure, and a reader that tags a string terminator a number, which only moves its slot when flipped. The honesty check fails exactly those last four and the two readers that size their points by the file length, whose count is structure they never check. Three variants drop the trailer: one folds it into a point, which the dropped-flip check alone fails; one refuses a trailer that is not zero, and one ignores it, which both pass. A dropped byte that sizes the text slot fails the dropped-flip check too. Of the coder-tail variants, two bytes after the points with slack bits pass. A tail bit that sizes the text slot fails honesty. Three bytes, two bytes after a dropped region, and two bytes in another file at the offset where the points end fail coverage.

The harness lives in the crate's tests, so every probe a reviewer writes becomes a permanent test.

## What a reader must decode

The open writer can only write what the reader decoded. A reader must decode the full measurement, not the subset a plot needs:

- every chromatogram channel, including pump and oven traces
- the full diode-array cube, every wavelength at every time
- the NMR FID and every processed spectrum, real and imaginary, 1D and 2D

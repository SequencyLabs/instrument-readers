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

## Agilent MassHunter XML and QualResult.bin format specification

This document specifies the Agilent MassHunter XML metadata files and `QualResult.bin` files parsed by `xml_schema.rs` and `qual_result.rs`. Both readers assign every byte in a file to a typed `FieldKind` span, verify 100% non-overlapping byte coverage from offset zero to EOF, and fail closed on unknown structure, unknown namespaces, or unplaced text.

Binary signal files in a MassHunter `.d` folder (`MSScan.bin`, `MSProfile.bin`, `MSPeriodicActuals.bin`, `MSPeak.bin`, `MSScan.xsd`, `*.stg`, `*.cg`, and `*.cd`) are validated separately by `written/signal.rs`.

### Byte accounting and masking roles

Both readers emit a `ParsedFile` (`types.rs`) containing three span lists:

- `spans`: a complete, gap-free, non-overlapping partition of `[0..len)` using `FieldKind::Fixed`, `FieldKind::Number`, `FieldKind::NumericArray`, or `FieldKind::String(StringEncoding, StringRole)`
- `mask_spans`: exact byte ranges overwritten in place with ASCII `X` bytes (keeping NUL bytes and exact file length)
- `text_spans`: exact byte ranges of kept localized XML text fields with their XML escape depth (`1` for outer XML, `2` for embedded escaped XML), returned through `written::texts`

String roles decide masking without any fallback name scan: every MassHunter XML and `QualResult.bin` entry in `written/registry.rs` is marked `.byte_complete(...)` with a classifier that types each string it keeps.

| Role | Masked | Meaning |
| --- | --- | --- |
| `Person` | Always (`personal = true`) | Operator or workstation login such as `OperatorName`, `ConfiguredBy`, or `XYProcessingHistory.m_userName` |
| `Path` | Always | Windows drive or UNC file or folder path |
| `LabTyped` | Always | Sample name, method name, instrument name or ID, device display name, valve label, solvent label, rack code, signal or axis label, annotation, data-directory title, or an identifier: serial number, IP address, GUID in a numeric field, or checksum hash |
| `TrailingSlack` | Always | Stale bytes left after the final MS-NRBF `MessageEnd` by a shorter overwrite |
| `LocalizedVendor` | Translated in XML via `written::texts` | Vendor UI label that Agilent localizes on Chinese Windows workstations; both English and Chinese values must match the closed per-field vocabularies in `xml_vocab.rs` |
| `VendorCode` | Never | Fixed vendor enum token, model number, or firmware revision matched against a closed allowlist or exact syntax |
| `NumericLabel` | Never | Formatted numeric peak label such as `192.9861` or `* 12.400` |
| `AssemblyName`, `ClassName`, `MemberName` | Never | .NET MS-NRBF library and type metadata checked against closed allowlists |

Every non-masked `Number`, `VendorCode`, and `NumericLabel` value is checked against Chinese characters (the Unicode Han script, `\p{Han}`), Windows drive paths (`[A-Za-z]:\`), and UNC paths (`\\`), and must match its closed numeric syntax or vendor vocabulary (`xml_vocab.rs` and `qual_tables.rs`).

### MassHunter XML files

MassHunter `.d` folders store acquisition metadata, instrument configuration, LC and MS method settings, checksums, and qualitative analysis methods across 23 outer XML root schemas and nine embedded escaped-XML schemas (`xml_tables.rs` and `xml_vocab.rs`).

#### Encoding and syntax rules

- Files must be valid UTF-8, with an optional three-byte UTF-8 BOM (`EF BB BF`).
- Documents parse strictly with DTDs disabled, no processing instructions, no CDATA sections, and no prefixed element tags. The XML declaration, outer or embedded, must be exactly `<?xml version="1.0"?>`, optionally with `encoding="utf-8"`, `"UTF-8"`, `"utf-16"` or `"UTF-16"` and `standalone="yes"` or `"no"`.
- A `LocalizedVendor` value may not hold a character reference (`&#...;`) at any escape depth, so Chinese cannot pass as ASCII.
- Namespace declarations must match the closed set of four Agilent and W3C XML Schema declarations (`DSRdlReport.xsd`, `DataFileReport.xsd`, `xsd`, and `xsi`); attribute namespaces may only be omitted or `xsi:noNamespaceSchemaLocation` / `xsi:type`.
- XML comments must match the closed set of 22 Agilent template comments in `KNOWN_COMMENTS`; the XML Spy developer comment (`XMLSPY_DEVELOPER_COMMENT`) is masked in place as `LabTyped`.
- Every byte outside typed attribute values and text values (BOM, XML declaration, tag markup, validated namespace declarations, quotes, vendor comments, and whitespace) is checked for clean UTF-8 without Chinese or paths and typed as `FieldKind::Fixed`.

#### Outer XML schemas

| Root element | Typical file path | Sensitive or embedded fields |
| --- | --- | --- |
| `SampleInfo` | `AcqData/sample_info.xml` | Keyed by `Field/Name` across 29 system fields (each `Field` requires one `Name` and at most one `Value`): `OperatorName` (`Person`); `Data File`, `Method`, `Override DA Method`, `CombinedExportOutputFile` (`Path`); `Sample Name`, `Sample ID`, `Comment`, `Barcode`, `Level Name`, `SampleGroup`, `SampleInformation`, `InstrumentName`, `Rack Code` (`LabTyped`) |
| `Contents` | `AcqData/Contents.xml` | `@noNamespaceSchemaLocation` (`Path`), `InstrumentName` (`LabTyped`); `AcqSoftwareVersion` validated against closed vendor version set |
| `TimeSegments` | `AcqData/MSTS.xml` | Numeric time segment counts and times only |
| `Checksum` | `checksum.xml` | `@HASHCODE` and `Folder` hex digests (`LabTyped`); `AcqData` folder label |
| `Devices` | `AcqData/Devices.xml` | Hardware model, firmware, and driver versions matched against closed sets; `SerialNumber` (`LabTyped`) |
| `DefaultMassCalibration` | `AcqData/DefaultMassCal.xml` | TOF mass calibration formulas and coefficients |
| `ActualsDef` | `AcqData/MSActualDefs.xml` | Telemetry channel definitions matched against closed vendor tables |
| `DeviceConfigInformation` | `AcqData/DeviceConfigInfo.xml` | `Parameter/Value` keyed by locale-independent `Parameter/ResourceID` across 45 closed keys; `Device/DisplayName` (`LabTyped`); `Parameter/DisplayName` (`LocalizedVendor`) |
| `InstrConfig` | `AcqData/InstrConfig.xml` | `instrumentInfo/ConfiguredBy` (`Person`); `instrumentInfo/InstrName`, `instrumentInfo/InstrID`, and `VoyModule/DisplayName` (`LabTyped`); `VoyModule/ConfigXML` (embedded XML) |
| `DataFileMethodReport` | `AcqData/AcqMethod.xml` | `MethodReport/MethodName` and `Devices/DisplayName` (`LabTyped`); `MethodReport/MethodPath` (`Path`); `RCDevicesXml` and `SCICDevicesXml` (embedded XML) |
| `Properties` | `AcqData/<method>.m/info.xml` | `Description` and pre/post-run script fields (`LabTyped`) |
| `PumpMethod` | `AcqData/<method>.m/*Pump_*.xml` | `Channel1UserName`, `Channel2UserName`, and `SolventName` (`LabTyped`); `ConfigurationXml` (embedded `PumpConfig`) |
| `ColumnCompMethod`, `VwdMethod`, `SamplerMethod`, `VialSamplerMethod`, `ValveMethod`, `SamplerPretreatment`, `VialSamplerPretreatment` | `AcqData/<method>.m/*.xml` | Device method parameters, `ValveMethod/PositionDescription/Name` (`LabTyped`), plus `ConfigurationXml` (embedded device config) |
| `MethodMetaData` | `AcqData/<method>.m/ALS_1_MethodMetaData.xml` | Pretreatment setting flag |
| `AutomationInfo` | `DaMethod/*/info.xml` | `ProgramPath` closed to `Bin\QualAutomation.exe`; `ProgramParameters` (`LabTyped`) |
| `MethodInfo` | `DaMethod/*/method.xml` | `MethodMessage` and `TemplateFile` (`Path`) |
| `Method` | `Results/*/DaMethod/*/qualitative.xml` or `bioconfirm.xml` | Recursive `ParameterSet` tree with 666 allowed `Parameter/@id` keys (plus the id-less BioConfirm `False discovery rate threshold` parameter); path and 44 lab-typed IDs masked, 104 enum IDs matched against closed tables, remaining IDs strictly numeric; `DisplayName` and `@displayName` (`LocalizedVendor`) |

#### Embedded escaped XML

MassHunter serializes inner XML documents as XML-escaped text inside `RCDevicesXml`, `SCICDevicesXml`, `ConfigurationXml`, and `ConfigXML`. The reader unescapes entities (`&lt;`, `&gt;`, `&amp;`, `&quot;`, `&apos;`, decimal, and hexadecimal character references) while recording the exact raw byte span in the outer file for every unescaped byte.

Inner `.NET StringWriter` headers that declare `encoding="utf-16"` inside a UTF-8 outer document (as in `QTOFConfig`) are skipped as `FieldKind::Fixed` before strict inner parsing. Every inner value, localized text field, and mask span maps directly back to outer raw byte offsets, so in-place `X` masking never alters file length or breaks outer XML escaping. Kept Chinese device labels carry escape depth `2` through `written::texts` so `sequency_engine.masking` double-escapes their English translations (`connector.translation`) without guessing from surrounding bytes.

The nine allowed embedded root schemas are:

- `DSRdlReport` (inside `DataFileMethodReport/MethodReport/RCDevicesXml`): `MethodName`, `Device/Name`, `Section/DeviceType`, and `Section/ModuleDisplayName` (`LabTyped`), `MethodPath` and `FooterText` (`Path`), `Section/ParameterValue` keyed by 111 closed `ParameterID` values (`PositionDescription_Description`, `SolventComposition_Channel1SolventType_SolventName`, `SolventComposition_Channel1UserName`, and `Channel2UserName` as `LabTyped`, all others validated as numbers or closed English/Chinese enums), and Agilent UI labels as closed `LocalizedVendor`
- `NewDataSet` (inside `DataFileMethodReport/MethodReport/SCICDevicesXml`): Q-TOF method report table keyed by 86 closed `SectionInfo/ID` values (`VendorCode` enums and `Number`)
- `PumpConfig`, `ColumnCompConfig`, `SamplerConfig`, `VialSamplerConfig`, `ValveConfig`, `VwdConfig`, and `QTOFConfig` (inside `ConfigurationXml` and `ConfigXML`): hardware config with `DisplayName`, `SerialNumber`, and `ConnectionInfo/IPAddress` as `LabTyped`

### QualResult.bin MS-NRBF format

`QualResult.bin` stores qualitative analysis results as a sequence of .NET `BinaryFormatter` (MS-NRBF) streams written back to back. Both cleaning (`written::read`) and measurement (`written::measure::masshunter_qual`) parse the file through `masshunter::parse_qual_result`. Every observed MassHunter 10.0.10305.x file contains 11 streams, each starting with the 17-byte `SerializedStreamHeader` (`00 01 00 00 00 FF FF FF FF 01 00 00 00 00 00 00 00`) and ending with `MessageEnd` (`0B`).

#### Record layout and byte typing

The parser walks record types zero through 17 as defined by MS-NRBF:

- Record headers, object and metadata IDs, member counts, binary type tables, null-multiple records, length-prefix varints, and `MessageEnd` bytes are typed as `FieldKind::Fixed`.
- `BinaryLibrary` (record 12) assembly names are checked against a closed allowlist of nine Agilent 10.0.10305.x and .NET 4.0 assemblies.
- Every class definition is checked against the closed allowlist of 216 classes in `qual_tables.rs::KNOWN_CLASSES`.
- Scalar primitives (refusing `Char`) are typed as `FieldKind::Number`.
- Fixed-width numeric arrays (`ArraySinglePrimitive` record 15 and primitive `BinaryArray` record seven) refuse `Char`, `SByte`, and `Null`, and allow `Byte` arrays only when owned by `UnitDictionary::data` with at most 32 bytes all below `0x30`. Every `Boolean`, scalar or in an array, must be 0 or 1.
- String records (`BinaryObjectString` record six and primitive string or decimal five and 18) are decoded as UTF-8 and resolved through the per-stream object graph.

#### Object graph and key-aware containers

`BinaryFormatter` interns strings and emits top-level `BinaryObjectString` records referenced by `MemberReference` (record nine) from class members and arrays. The parser builds each stream's object graph and assigns roles by container key before checking direct class members. When multiple references point to the same interned string, the strictest `StringRole` wins. Every string that ends with `StringRole::VendorCode` must match its closed vocabulary in `qual_tables.rs`.

Key-aware container rules:

- `ResultAttributeValueDictionary`: pairs `ResultAttributeValueDictionaryKeyN` (resolved `ResultAttribute.value__` int32) with `ResultAttributeValueDictionaryValueN`. Key 23 (`DataFileName`) is `LabTyped` (masked), key two (`Algorithm`) is `VendorCode`, and key 138 (peak label) is `NumericLabel` (validated numeric syntax). Any other string-valued key fails closed.
- `Qualitative.DataItem`: pairs `m_xmlAttrKeyValueKey` and `m_xmlAttrKeyValueValue` arrays by index. `DI_ATTR_ANALYSIS_PATH` is `Path` (masked); the other 23 keys are `VendorCode` with closed value validation. Any unknown key or value fails closed.
- `StringParameter`: dispatches `m_value` and `m_defaultValue` by `m_usageKey`. `CefPath`, `DatabasePath`, and `RTToRICalibrationFile` are `Path` (masked).
- `StringCollectionParameter`: walks `m_value` and `m_defaultValue` through `CoreList<string>.CoreList<T>+m_list` and `List<string>._items`. `LibraryPaths` and `TargetSource` items are `Path`; `AutomationScripts` and `SpecifiedFormulas` items are `LabTyped`.
- `KeyValuePair<K, V>`: `KeyValuePair<DataView, string>.value` holds run and spectrum display titles containing `.d` sample names and is `LabTyped` (masked); `KeyValuePair<string, IParameter>.key` is checked against the 168 closed usage keys in `KNOWN_QUAL_USAGE_KEYS`; `KeyValuePair<string, Int32>.key` is closed to four section keys.

Direct `(class, member)` string roles cover 51 known Agilent `Parameter` and `PSet` classes (masking `m_displayName` and `m_validationMessage` as `LabTyped`, and checking `m_usageKey` and `m_recommendedFormat` against closed tables), mask all lab-editable signal, filter, axis, short-title, and error-message labels as `LabTyped`, and check every kept `VendorCode` field (`AlgorithmInfo`, `AcqDataSource.m_deviceName`, `BDAChromFilter.m_DeviceName`, `Font.Name`, and .NET reflection holders) against closed tables. Any unowned string or unknown `(class, member)` pair fails closed.

#### Trailing overwrite slack

MassHunter overwrites `QualResult.bin` without truncating the file when a later save is shorter than an earlier save. This leaves stale bytes from the previous save immediately after the final stream's `MessageEnd`. Because MassHunter stops deserializing at the final `MessageEnd`, the reader types any bytes after a `MessageEnd`-terminated stream that do not begin a new `SerializedStreamHeader` as `StringRole::TrailingSlack` and masks every non-zero byte in that range to `X`. The masked file keeps its original length, parses cleanly on round-trip, and passes all measurement checks with zero stale text left behind.

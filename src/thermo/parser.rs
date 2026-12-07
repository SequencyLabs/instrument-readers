//! Byte-complete parser for Thermo Finnigan v66 `.raw` and `.sld` files.
//!
//! Walks every section of a `.raw` run or `.sld` sequence list, assigning every byte in `[0..len)`
//! to a typed [`FieldKind`] and failing closed on unsupported versions, unknown controller kinds,
//! unknown OLE2 method streams, unknown `GenericDataDescriptor` types, non-zero reserved regions,
//! invalid UTF-16LE/UTF-8, or unaccounted gaps/trailing bytes.

use std::collections::HashSet;
use std::io::Read;

use flate2::bufread::GzDecoder;
use regex::Regex;

use crate::error::{InstrumentError, Result};
use crate::ole::{self, OleFile};
use crate::thermo::cursor::{Cursor, ParseState, decode_strict_utf16le, reserved_zeros};
use crate::thermo::schema::{
    SII_XML_ATTRS, SII_XML_PROPERTIES, SII_XML_TAGS, TSQ8_XML_ENUMS, TSQ8_XML_TAGS,
};
use crate::thermo::types::{
    FILE_HEADER_LEN, FILE_TYPE_METHOD, FILE_TYPE_RAW, FILE_TYPE_SLD, FieldKind, GenericField,
    GenericValue, IndexEntry, MAGIC, PEAK_RECORD_LEN, PacketHeader, ParsedController,
    ParsedInjectionData, ParsedMethodFile, ParsedOleStream, ParsedReaction, ParsedScan,
    ParsedScanEvent, ParsedSeqRow, ParsedThermo, RUN_HEADER_LEN, RUN_HEADER_SCAN_POINTERS,
    SCAN_ENTRY_LEN, SampleInfo, ScanBounds, ScanPointers, StringEncoding, StringField, StringRole,
    ThermoKind, VERSION, domain, peak_pairs, scan_count,
};
use crate::written::pattern;

const MAX_CONTROLLERS: usize = 64;
const LOGIN_SLOT_BYTES: usize = 50;
const FILE_HEADER_TAG_BYTES: usize = 1028;
const RUN_HEADER_PATH_SLOT_BYTES: usize = 520;
const SLD_COLUMN_COUNT: usize = 21;
/// Longest fixed-width GenericDataHeader string field, in characters. Below 0x2020, so a length word can hold neither
/// two printable ASCII bytes nor a UTF-16 Han unit, even when no record ever reads it.
const MAX_GDH_STRING_LENGTH: u32 = 1024;
const FILETIME_1990: u64 = 122_756_256_000_000_000;
const FILETIME_2100: u64 = 157_469_184_000_000_000;
const FILETIME_MAX_AUDIT_DELTA: u64 = 30 * 86_400 * 10_000_000;
const FILETIME_MAX_METHOD_AUDIT_DELTA: u64 = 120 * 86_400 * 10_000_000;
const UNIX_1990: u32 = 631_152_000;
const UNIX_2100: u32 = 4_102_444_800;
const OLE_FREESECT: u32 = 0xFFFF_FFFF;
const OLE_ENDOFCHAIN: u32 = 0xFFFF_FFFE;
const OLE_FATSECT: u32 = 0xFFFF_FFFD;
const OLE_DIFSECT: u32 = 0xFFFF_FFFC;
const SCAN_EVENT_ZERO_WORDS: [usize; 18] = [
    3, 4, 5, 12, 13, 15, 16, 17, 19, 20, 21, 23, 24, 25, 27, 28, 29, 33,
];

fn check_filetime(ticks: u64, at: usize, what: &str) -> Result<()> {
    if ticks != 0 && !(FILETIME_1990..=FILETIME_2100).contains(&ticks) {
        return Err(InstrumentError::InvalidThermo(format!(
            "byte {at}: out-of-range {what} FILETIME {ticks}"
        )));
    }
    Ok(())
}

fn check_f32_range(
    v: f32,
    lo: f32,
    hi: f32,
    allow_zero: bool,
    at: usize,
    what: &str,
) -> Result<()> {
    let ok = v.is_finite() && ((allow_zero && v == 0.0) || (lo..=hi).contains(&v));
    if !ok {
        return Err(InstrumentError::InvalidThermo(format!(
            "byte {at}: out-of-range {what} value {v}"
        )));
    }
    Ok(())
}

/// Auto-detects `.raw` vs `.sld` from the Finnigan `FileHeader.file_type` discriminator at byte
/// `0x22` and performs a complete byte-for-byte parse.
pub fn parse_document(data: &[u8]) -> Result<ParsedThermo> {
    if data.len() < 0x28 || !data.starts_with(MAGIC) {
        return Err(InstrumentError::InvalidThermo(
            "byte 0: not a Thermo Finnigan file".to_owned(),
        ));
    }
    let file_type = u16::from_le_bytes([data[0x22], data[0x23]]);
    match file_type {
        FILE_TYPE_RAW => parse_raw_document(data),
        FILE_TYPE_SLD => parse_sld_document(data),
        other => Err(InstrumentError::InvalidThermo(format!(
            "byte 34: unsupported Finnigan file_type 0x{other:04x} (expected 0x{FILE_TYPE_RAW:04x} for .raw or 0x{FILE_TYPE_SLD:04x} for .sld)"
        ))),
    }
}

/// Parses a complete Thermo Finnigan v66 `.raw` run from a byte slice (standalone or embedded
/// inside a Chromeleon export), verifying 100% byte coverage.
pub fn parse_raw_document(data: &[u8]) -> Result<ParsedThermo> {
    let mut state = ParseState::default();
    let mut cur = Cursor::new(data, 0, data.len(), &mut state);

    let header = parse_file_header(&mut cur, FILE_TYPE_RAW)?;
    let row = parse_seq_row(&mut cur)?;
    let autosampler_text = parse_autosampler_info(&mut cur)?;
    let rfi = parse_raw_file_info(&mut cur)?;

    let method_file = if rfi.method_file_present == 1 {
        Some(parse_method_file(&mut cur)?)
    } else {
        None
    };

    if cur.pos != rfi.data_addr {
        return Err(cur.err(
            cur.pos,
            format!(
                "RawFileInfo.data_addr (0x{:x}) does not match end of header/method section (0x{:x})",
                rfi.data_addr, cur.pos
            ),
        ));
    }

    let mut controllers = Vec::with_capacity(rfi.controllers.len());
    for &(kind, number, run_header_offset) in &rfi.controllers {
        let ctrl = parse_controller(data, kind, number, run_header_offset, &mut state)?;
        controllers.push(ctrl);
    }

    let doc = ParsedThermo {
        kind: ThermoKind::Raw,
        version: header.version,
        file_type: header.file_type,
        file_len: data.len(),
        audit_first_ticks: header.first_ticks,
        audit_second_ticks: header.second_ticks,
        audit_logins: header.logins,
        raw_file_info_host: Some(rfi.host),
        autosampler_text: Some(autosampler_text),
        creation_time: Some(rfi.creation_time),
        sld_version: None,
        user_label_headings: rfi.user_label_headings,
        rows: vec![row],
        method_file,
        controllers,
        spans: state.spans,
        strings: state.strings,
        zero_masked: state.zero_masked,
    };
    doc.verify_full_coverage()?;
    Ok(doc)
}

/// Parses a complete Thermo Finnigan v66 `.sld` sequence list from a byte slice, verifying 100%
/// byte coverage.
pub fn parse_sld_document(data: &[u8]) -> Result<ParsedThermo> {
    let mut state = ParseState::default();
    let mut cur = Cursor::new(data, 0, data.len(), &mut state);

    let header = parse_file_header(&mut cur, FILE_TYPE_SLD)?;

    let mode = cur.u32_fixed("SequencePreamble.mode")?;
    if mode > 16 {
        return Err(cur.err(
            FILE_HEADER_LEN,
            format!("unsupported SequencePreamble.mode {mode}"),
        ));
    }
    let sld_version = cur.u32_fixed("SequencePreamble.version")?;
    if !matches!(sld_version, 2 | 4) {
        return Err(cur.err(
            FILE_HEADER_LEN + 4,
            format!("unsupported .sld sequence version {sld_version} (expected 2 or 4)"),
        ));
    }
    cur.fixed_zeros(4, "SequencePreamble.reserved_0")?;
    let widths_start = cur.pos;
    cur.fixed(2 * SLD_COLUMN_COUNT, "SequencePreamble.column_widths")?;
    cur.state.record_zero_masked(widths_start, cur.pos);
    for _ in 0..SLD_COLUMN_COUNT {
        let at = cur.pos;
        let order = cur.u16("SequencePreamble.column_order")?;
        if order > 25 {
            return Err(cur.err(
                at,
                format!("out-of-range SequencePreamble.column_order {order}"),
            ));
        }
    }
    cur.fixed_zeros(4, "SequencePreamble.reserved_1")?;

    let h0 = cur.pascal_utf16(StringRole::UserLabelHeading, "Sld.user_label_heading[0]")?;
    let h1 = cur.pascal_utf16(StringRole::UserLabelHeading, "Sld.user_label_heading[1]")?;
    let h2 = cur.pascal_utf16(StringRole::UserLabelHeading, "Sld.user_label_heading[2]")?;
    let h3 = cur.pascal_utf16(StringRole::UserLabelHeading, "Sld.user_label_heading[3]")?;
    let h4 = cur.pascal_utf16(StringRole::UserLabelHeading, "Sld.user_label_heading[4]")?;
    let user_label_headings = [h0, h1, h2, h3, h4];

    cur.fixed_zeros(64, "Sld.pre_rows_reserved")?;
    let row_count = cur.u32_fixed("Sld.row_count")? as usize;
    let min_row_bytes = 64 + 31 * 4 + 4;
    if row_count > cur.rem() / min_row_bytes {
        return Err(cur.err(
            cur.pos,
            format!(
                "Sld.row_count {row_count} exceeds remaining {} bytes",
                cur.rem()
            ),
        ));
    }

    let mut rows = Vec::with_capacity(row_count);
    for _ in 0..row_count {
        rows.push(parse_seq_row(&mut cur)?);
    }

    if sld_version == 4 {
        let footer = cur.u32_fixed("Sld.v4_footer")?;
        if footer != 0 {
            return Err(cur.err(
                cur.pos - 4,
                format!("unsupported non-zero .sld v4 footer value {footer}"),
            ));
        }
        if cur.rem() > 0 {
            let rem = cur.rem();
            cur.fixed_zeros(rem, "Sld.v4_trailing_zero_padding")?;
        }
    }

    if cur.rem() != 0 {
        return Err(cur.err(
            cur.pos,
            format!(
                "unaccounted trailing {} bytes before EOF ({})",
                cur.rem(),
                data.len()
            ),
        ));
    }

    let doc = ParsedThermo {
        kind: ThermoKind::Sld,
        version: header.version,
        file_type: header.file_type,
        file_len: data.len(),
        audit_first_ticks: header.first_ticks,
        audit_second_ticks: header.second_ticks,
        audit_logins: header.logins,
        raw_file_info_host: None,
        autosampler_text: None,
        creation_time: None,
        sld_version: Some(sld_version),
        user_label_headings,
        rows,
        method_file: None,
        controllers: Vec::new(),
        spans: state.spans,
        strings: state.strings,
        zero_masked: state.zero_masked,
    };
    doc.verify_full_coverage()?;
    Ok(doc)
}

struct ParsedHeader {
    file_type: u16,
    version: u32,
    first_ticks: u64,
    second_ticks: u64,
    logins: Vec<String>,
}

fn parse_file_header(cur: &mut Cursor<'_, '_>, expected_file_type: u16) -> Result<ParsedHeader> {
    let base = cur.pos;
    if cur.rem() < MAGIC.len() || &cur.data[base..base + MAGIC.len()] != MAGIC {
        return Err(cur.err(base, "not a Thermo Finnigan file"));
    }
    let _magic = cur.fixed(MAGIC.len(), "FileHeader.magic")?;
    cur.fixed_zeros(16, "FileHeader.magic_pad")?;
    let file_type = cur.u16_fixed("FileHeader.file_type")?;
    if file_type != expected_file_type {
        return Err(cur.err(
            base + 0x22,
            format!(
                "unexpected Finnigan file_type 0x{file_type:04x}, expected 0x{expected_file_type:04x}"
            ),
        ));
    }
    let version = cur.u32_fixed("FileHeader.version")?;
    if version != VERSION {
        return Err(cur.err(
            base + 0x24,
            format!("Finnigan file version {version}, not {VERSION}"),
        ));
    }

    let mut logins = Vec::with_capacity(4);
    let first_ticks = cur.u64_fixed("FileHeader.audit1.time")?;
    check_filetime(first_ticks, base + 0x28, "FileHeader.audit1.time")?;
    logins.push(cur.fixed_utf16_slot(
        LOGIN_SLOT_BYTES,
        StringRole::AuditLogin,
        "FileHeader.audit1.tag1",
    )?);
    logins.push(cur.fixed_utf16_slot(
        LOGIN_SLOT_BYTES,
        StringRole::AuditLogin,
        "FileHeader.audit1.tag2",
    )?);
    let _tag1_val = cur.u32_fixed("FileHeader.audit1.value")?;
    cur.state.record_zero_masked(base + 0x94, base + 0x98);

    let second_ticks = cur.u64_fixed("FileHeader.audit2.time")?;
    check_filetime(second_ticks, base + 0x98, "FileHeader.audit2.time")?;
    let max_delta = if expected_file_type == FILE_TYPE_METHOD {
        FILETIME_MAX_METHOD_AUDIT_DELTA
    } else {
        FILETIME_MAX_AUDIT_DELTA
    };
    if first_ticks != 0 && second_ticks != 0 && first_ticks.abs_diff(second_ticks) > max_delta {
        return Err(cur.err(
            base + 0x98,
            format!("FileHeader audit timestamps differ by more than allowed window ({first_ticks} vs {second_ticks})"),
        ));
    }
    logins.push(cur.fixed_utf16_slot(
        LOGIN_SLOT_BYTES,
        StringRole::AuditLogin,
        "FileHeader.audit2.tag1",
    )?);
    logins.push(cur.fixed_utf16_slot(
        LOGIN_SLOT_BYTES,
        StringRole::AuditLogin,
        "FileHeader.audit2.tag2",
    )?);
    let tag2_val = cur.u32_fixed("FileHeader.audit2.value")?;
    if tag2_val > 10_000 {
        return Err(cur.err(
            base + 0x104,
            format!("out-of-range FileHeader.audit2.value {tag2_val}"),
        ));
    }

    cur.fixed_zeros(64, "FileHeader.reserved")?;
    let _tag = cur.fixed_utf16_slot(
        FILE_HEADER_TAG_BYTES,
        StringRole::FileHeaderTag,
        "FileHeader.tag",
    )?;

    debug_assert_eq!(cur.pos - base, FILE_HEADER_LEN);
    Ok(ParsedHeader {
        file_type,
        version,
        first_ticks,
        second_ticks,
        logins,
    })
}

fn parse_seq_row(cur: &mut Cursor<'_, '_>) -> Result<ParsedSeqRow> {
    let base = cur.pos;
    let unknown1 = cur.u32("InjectionData.unknown1")?;
    if unknown1 != 0 {
        return Err(cur.err(
            base,
            format!("unexpected non-zero InjectionData.unknown1 {unknown1}"),
        ));
    }
    let row_number = cur.u32("InjectionData.row_number")?;
    if row_number > 1_000_000 {
        return Err(cur.err(
            base + 4,
            format!("out-of-range InjectionData.row_number {row_number}"),
        ));
    }
    let unknown2 = cur.u32("InjectionData.unknown2")?;
    if unknown2 != 0 {
        return Err(cur.err(
            base + 8,
            format!("unexpected non-zero InjectionData.unknown2 {unknown2}"),
        ));
    }
    let inj_vial = cur.fixed_utf16_slot(12, StringRole::SeqRowVial, "InjectionData.vial")?;
    let injection_volume = cur.f64("InjectionData.injection_volume")?;
    domain::INJECTION.check(
        injection_volume,
        base + 24,
        "InjectionData.injection_volume",
    )?;
    let sample_weight = cur.f64("InjectionData.sample_weight")?;
    domain::INJECTION.check(sample_weight, base + 32, "InjectionData.sample_weight")?;
    let sample_volume = cur.f64("InjectionData.sample_volume")?;
    domain::INJECTION.check(sample_volume, base + 40, "InjectionData.sample_volume")?;
    let istd_amount = cur.f64("InjectionData.istd_amount")?;
    domain::INJECTION.check(istd_amount, base + 48, "InjectionData.istd_amount")?;
    let dilution_factor = cur.f64("InjectionData.dilution_factor")?;
    domain::INJECTION.check(dilution_factor, base + 56, "InjectionData.dilution_factor")?;

    let injection = ParsedInjectionData {
        unknown1,
        row_number,
        unknown2,
        vial: inj_vial,
        injection_volume,
        sample_weight,
        sample_volume,
        istd_amount,
        dilution_factor,
    };

    let mut strs = Vec::with_capacity(31);
    let mut mid_u32 = 0u32;
    let mut mid_at = 0;
    for i in 0..31 {
        if i == 16 {
            mid_at = cur.pos;
            mid_u32 = cur.u32_fixed("SeqRow.mid_u32")?;
            if mid_u32 != 0 {
                return Err(cur.err(
                    mid_at,
                    format!("unexpected non-zero SeqRow.mid_u32 {mid_u32}"),
                ));
            }
        }
        let role = match i {
            1 => StringRole::SeqRowSampleName,
            2 => StringRole::SeqRowSampleId,
            3 => StringRole::SeqRowComment,
            4..=8 => StringRole::SeqRowUserLabel,
            9 | 10 | 11 | 12 | 14 | 15 => StringRole::SeqRowPath,
            13 => StringRole::SeqRowVial,
            _ => StringRole::SeqRowExtra,
        };
        strs.push(cur.pascal_utf16(role, "SeqRow.string")?);
    }

    let mut it = strs.into_iter();
    let mut next_s = || it.next().unwrap_or_default();
    let s0 = next_s();
    let sample_name = next_s();
    let sample_id = next_s();
    let comment = next_s();
    let user_labels = [next_s(), next_s(), next_s(), next_s(), next_s()];
    let instrument_method = next_s();
    let processing_method = next_s();
    let data_file = next_s();
    let path = next_s();
    let vial = next_s();
    let calibration_file = next_s();
    let reference_file = next_s();
    let mut extra_strings = Vec::with_capacity(16);
    extra_strings.push(s0);
    extra_strings.extend(it);

    Ok(ParsedSeqRow {
        start: base,
        mid_at,
        injection,
        sample_name,
        sample_id,
        comment,
        user_labels,
        instrument_method,
        processing_method,
        data_file,
        path,
        vial,
        calibration_file,
        reference_file,
        mid_u32,
        extra_strings,
    })
}

fn parse_autosampler_info(cur: &mut Cursor<'_, '_>) -> Result<String> {
    let base = cur.pos;
    let u0 = cur.u32_fixed("AutoSamplerInfo.u0")?;
    let u1 = cur.u32_fixed("AutoSamplerInfo.u1")?;
    let u2 = cur.u32_fixed("AutoSamplerInfo.u2")?;
    let u3 = cur.u32_fixed("AutoSamplerInfo.u3")?;
    let u4 = cur.u32_fixed("AutoSamplerInfo.u4")?;
    let u5 = cur.u32_fixed("AutoSamplerInfo.u5")?;
    if !matches!(u0, 0 | u32::MAX)
        || !matches!(u1, 0 | u32::MAX)
        || u2 > 1
        || !matches!(u3, 0 | u32::MAX)
        || !matches!(u4, 0 | u32::MAX)
        || u5 > 16
    {
        return Err(cur.err(
            base,
            format!("unexpected AutoSamplerInfo header ({u0}, {u1}, {u2}, {u3}, {u4}, {u5})"),
        ));
    }
    cur.pascal_utf16(StringRole::AutoSamplerText, "AutoSamplerInfo.text")
}

struct ParsedRawFileInfo {
    method_file_present: u32,
    creation_time: [u16; 8],
    data_addr: usize,
    controllers: Vec<(u32, u32, usize)>,
    user_label_headings: [String; 5],
    host: String,
}

fn parse_raw_file_info(cur: &mut Cursor<'_, '_>) -> Result<ParsedRawFileInfo> {
    let base = cur.pos;
    let method_file_present = cur.u32_fixed("RawFileInfo.method_file_present")?;
    if method_file_present > 1 {
        return Err(cur.err(
            base,
            format!("unexpected RawFileInfo.method_file_present {method_file_present}"),
        ));
    }
    let year = cur.u16("RawFileInfo.creation_time.year")?;
    let month = cur.u16("RawFileInfo.creation_time.month")?;
    let dow = cur.u16("RawFileInfo.creation_time.dow")?;
    let day = cur.u16("RawFileInfo.creation_time.day")?;
    let hour = cur.u16("RawFileInfo.creation_time.hour")?;
    let minute = cur.u16("RawFileInfo.creation_time.minute")?;
    let second = cur.u16("RawFileInfo.creation_time.second")?;
    let ms = cur.u16("RawFileInfo.creation_time.ms")?;
    if (year != 0 && !(1990..=2100).contains(&year))
        || month > 12
        || dow > 6
        || day > 31
        || hour > 23
        || minute > 59
        || second > 59
        || ms > 999
    {
        return Err(cur.err(
            base + 4,
            format!("out-of-range RawFileInfo.creation_time {year}-{month}-{day} {hour}:{minute}:{second}.{ms}"),
        ));
    }
    let unk_14 = cur.u32_fixed("RawFileInfo.unknown_14")?;
    if unk_14 > 16 {
        return Err(cur.err(
            base + 0x14,
            format!("unexpected RawFileInfo.unknown_14 {unk_14}"),
        ));
    }
    cur.fixed_zeros(4, "RawFileInfo.unknown_18")?;
    let n_controllers = cur.u32_fixed("RawFileInfo.controller_count")? as usize;
    let n_controllers_2 = cur.u32_fixed("RawFileInfo.controller_count_2")? as usize;
    if n_controllers > MAX_CONTROLLERS || n_controllers_2 != n_controllers {
        return Err(cur.err(
            base + 0x1C,
            format!("invalid RawFileInfo controller counts ({n_controllers}, {n_controllers_2})"),
        ));
    }

    cur.fixed_zeros(0x328 - 0x24, "RawFileInfo.reserved_24")?;

    let data_addr_u64 = cur.u64_fixed("RawFileInfo.data_addr")?;
    let data_addr = usize::try_from(data_addr_u64)
        .map_err(|_| cur.err(base + 0x328, "RawFileInfo.data_addr overflows usize"))?;

    let mut controllers = Vec::with_capacity(n_controllers);
    for i in 0..MAX_CONTROLLERS {
        let slot_at = cur.pos;
        if i < n_controllers {
            let kind = cur.u32_fixed("RawFileInfo.controller.kind")?;
            let number = cur.u32_fixed("RawFileInfo.controller.number")?;
            let addr_u64 = cur.u64_fixed("RawFileInfo.controller.run_header_addr")?;
            let addr = usize::try_from(addr_u64)
                .map_err(|_| cur.err(slot_at + 8, "controller run_header_addr overflows usize"))?;
            controllers.push((kind, number, addr));
        } else {
            cur.fixed_zeros(16, "RawFileInfo.unused_controller_slot")?;
        }
    }

    let flag_730 = cur.u32_fixed("RawFileInfo.flag_730")?;
    let flag_734 = cur.u32_fixed("RawFileInfo.flag_734")?;
    if !matches!(flag_730, 0 | u32::MAX) || !matches!(flag_734, 0 | u32::MAX) {
        return Err(cur.err(
            base + 0x730,
            format!("unexpected RawFileInfo trailer flags (0x{flag_730:x}, 0x{flag_734:x})"),
        ));
    }
    cur.fixed_zeros(8, "RawFileInfo.reserved_738")?;

    debug_assert_eq!(cur.pos - base, 0x740);

    let h0 = cur.pascal_utf16(StringRole::UserLabelHeading, "RawFileInfo.user_label[0]")?;
    let h1 = cur.pascal_utf16(StringRole::UserLabelHeading, "RawFileInfo.user_label[1]")?;
    let h2 = cur.pascal_utf16(StringRole::UserLabelHeading, "RawFileInfo.user_label[2]")?;
    let h3 = cur.pascal_utf16(StringRole::UserLabelHeading, "RawFileInfo.user_label[3]")?;
    let h4 = cur.pascal_utf16(StringRole::UserLabelHeading, "RawFileInfo.user_label[4]")?;
    let host = cur.pascal_utf16(StringRole::RawFileInfoHost, "RawFileInfo.host")?;

    Ok(ParsedRawFileInfo {
        method_file_present,
        creation_time: [year, month, dow, day, hour, minute, second, ms],
        data_addr,
        controllers,
        user_label_headings: [h0, h1, h2, h3, h4],
        host,
    })
}

fn parse_method_file(cur: &mut Cursor<'_, '_>) -> Result<ParsedMethodFile> {
    let start = cur.pos;
    let _mf_header = parse_file_header(cur, FILE_TYPE_METHOD)?;
    let ole_size = cur.u32_fixed("MethodFile.ole_size")? as usize;
    let orig_method_path = cur.pascal_utf16(StringRole::MethodPath, "MethodFile.orig_path")?;
    let n_devices = cur.u32_fixed("MethodFile.device_count")? as usize;
    if n_devices > 64 {
        return Err(cur.err(
            cur.pos - 4,
            format!("unreasonable MethodFile.device_count {n_devices}"),
        ));
    }
    let mut devices = Vec::with_capacity(n_devices);
    for _ in 0..n_devices {
        let display =
            cur.pascal_utf16(StringRole::MethodDeviceName, "MethodFile.device_display")?;
        let storage =
            cur.pascal_utf16(StringRole::MethodDeviceName, "MethodFile.device_storage")?;
        devices.push((display, storage));
    }

    let ole_start = cur.pos;
    let ole_end = ole_start
        .checked_add(ole_size)
        .filter(|&e| e <= cur.end)
        .ok_or_else(|| {
            cur.err(
                ole_start,
                format!(
                    "MethodFile OLE2 container ({ole_size} bytes) runs past EOF ({})",
                    cur.end
                ),
            )
        })?;
    let ole_bytes = &cur.data[ole_start..ole_end];
    let (ole_streams, ole_unallocated) =
        parse_ole_method_container(ole_bytes, ole_start, cur.state)?;
    cur.pos = ole_end;

    Ok(ParsedMethodFile {
        start,
        end: ole_end,
        orig_method_path,
        devices,
        ole_start,
        ole_len: ole_size,
        ole_streams,
        ole_unallocated,
    })
}

type OleContainerParts = (Vec<ParsedOleStream>, Vec<(usize, usize)>);

/// Parses every byte of the embedded OLE2 MethodFile container (`ole_bytes` situated at outer
/// offset `ole_base`) and records typed byte spans covering `[ole_base..ole_base + ole_bytes.len())`.
fn parse_ole_method_container(
    ole_bytes: &[u8],
    ole_base: usize,
    state: &mut ParseState,
) -> Result<OleContainerParts> {
    let ole = OleFile::parse(ole_bytes)?;
    validate_ole_framing(ole_bytes, ole_base, &ole, state)?;
    let ole_len = ole_bytes.len();

    let mut occupied: Vec<(usize, usize)> = Vec::new();
    let mut ole_unallocated = Vec::new();
    for &(a, b) in ole.unallocated() {
        if a < b {
            occupied.push((a, b));
            state.record_span(ole_base + a, ole_base + b, FieldKind::Fixed);
            ole_unallocated.push((ole_base + a, ole_base + b));
        }
    }

    let mut parsed_streams = Vec::with_capacity(ole.streams().len());
    for info in ole.streams() {
        for &(a, b) in &info.extents {
            if a < b {
                occupied.push((a, b));
            }
        }
        let stream_data = ole.require_stream(&info.name)?;
        match info.name.as_str() {
            "AuditData" => {
                if stream_data.len() != 4 || stream_data.as_ref() != [0, 0, 0, 0] {
                    return Err(InstrumentError::InvalidThermo(format!(
                        "byte {ole_base}: unexpected OLE2 AuditData stream ({} bytes)",
                        stream_data.len()
                    )));
                }
                record_ole_span(
                    &info.extents,
                    ole_base,
                    0,
                    stream_data.len(),
                    FieldKind::Fixed,
                    state,
                );
            }
            "LCQ Header" => {
                parse_ole_lcq_header(&stream_data, ole_base, &info.extents, state)?;
            }
            "SiiXcalibur/Data" => {
                parse_ole_sii_xml(&stream_data, ole_base, &info.extents, state)?;
            }
            "SiiXcalibur/Text" | "TSQ8/Text" => {
                parse_ole_utf16_text(&info.name, &stream_data, ole_base, &info.extents, state)?;
            }
            "TSQ8/Data" => {
                parse_ole_tsq_gzip_xml(&stream_data, ole_base, &info.extents, state)?;
            }
            unknown => {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {ole_base}: unknown OLE2 MethodFile stream {unknown:?}"
                )));
            }
        }
        parsed_streams.push(ParsedOleStream {
            name: info.name.clone(),
            size: info.size,
            extents: info
                .extents
                .iter()
                .map(|&(a, b)| (ole_base + a, ole_base + b))
                .collect(),
        });
    }

    occupied.sort_unstable();
    let mut cursor = 0usize;
    for (a, b) in occupied {
        if a > cursor {
            state.record_span(ole_base + cursor, ole_base + a, FieldKind::Fixed);
        }
        if a < cursor {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {}: overlapping OLE2 extents in MethodFile",
                ole_base + a
            )));
        }
        cursor = b;
    }
    if cursor < ole_len {
        state.record_span(ole_base + cursor, ole_base + ole_len, FieldKind::Fixed);
    }

    Ok((parsed_streams, ole_unallocated))
}

fn read_ole_u16(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

fn read_ole_u32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

fn read_ole_u64(b: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        b[off],
        b[off + 1],
        b[off + 2],
        b[off + 3],
        b[off + 4],
        b[off + 5],
        b[off + 6],
        b[off + 7],
    ])
}

/// Validates every structural byte of the OLE2 compound file (header fields, DIFAT/FAT exact
/// sector match, MiniFAT chain and entries, active/unused directory entries, and complete sector
/// ownership) so no unvalidated framing byte or orphan sector can carry hidden text.
fn validate_ole_framing(
    ole: &[u8],
    ole_base: usize,
    parsed: &OleFile<'_>,
    state: &mut ParseState,
) -> Result<()> {
    if ole.len() < 512 {
        return Err(InstrumentError::InvalidThermo(format!(
            "byte {ole_base}: OLE2 container shorter than 512 bytes"
        )));
    }
    if ole[8..24].iter().any(|&b| b != 0) {
        return Err(InstrumentError::InvalidThermo(format!(
            "byte {}: non-zero OLE2 header CLSID",
            ole_base + 8
        )));
    }
    let minor = read_ole_u16(ole, 24);
    let major = read_ole_u16(ole, 26);
    let byte_order = read_ole_u16(ole, 28);
    let sec_shift = read_ole_u16(ole, 30);
    let mini_shift = read_ole_u16(ole, 32);
    if minor != 0x003E || major != 3 || byte_order != 0xFFFE || sec_shift != 9 || mini_shift != 6 {
        return Err(InstrumentError::InvalidThermo(format!(
            "byte {}: unexpected OLE2 header version/shifts ({minor:#x}, {major}, {byte_order:#x}, {sec_shift}, {mini_shift})",
            ole_base + 24
        )));
    }
    if ole[34..40].iter().any(|&b| b != 0) {
        return Err(InstrumentError::InvalidThermo(format!(
            "byte {}: non-zero OLE2 header reserved bytes",
            ole_base + 34
        )));
    }
    let sec_sz = 1usize << sec_shift;
    if !(ole.len() - 512).is_multiple_of(sec_sz) {
        return Err(InstrumentError::InvalidThermo(format!(
            "byte {ole_base}: OLE2 size {} not aligned to sector size {sec_sz}",
            ole.len()
        )));
    }
    let total_secs = (ole.len() - 512) / sec_sz;
    let total_secs_u32 = u32::try_from(total_secs).unwrap_or(u32::MAX);
    let dir_sec_cnt = read_ole_u32(ole, 40);
    let fat_cnt = read_ole_u32(ole, 44) as usize;
    let first_dir = read_ole_u32(ole, 48);
    let tx_sig = read_ole_u32(ole, 52);
    let mini_cutoff = read_ole_u32(ole, 56);
    let first_minifat = read_ole_u32(ole, 60);
    let minifat_cnt = read_ole_u32(ole, 64) as usize;
    let first_difat = read_ole_u32(ole, 68);
    let difat_cnt = read_ole_u32(ole, 72) as usize;
    let minifat_hdr_ok = if minifat_cnt == 0 {
        first_minifat == OLE_ENDOFCHAIN
    } else {
        first_minifat < total_secs_u32
    };
    if dir_sec_cnt != 0
        || tx_sig != 0
        || !matches!(mini_cutoff, 0 | 4096)
        || !(1..=109).contains(&fat_cnt)
        || !minifat_hdr_ok
        || difat_cnt != 0
        || !matches!(first_difat, OLE_ENDOFCHAIN | OLE_FREESECT)
        || first_dir >= total_secs_u32
    {
        return Err(InstrumentError::InvalidThermo(format!(
            "byte {}: unexpected OLE2 header counters",
            ole_base + 40
        )));
    }
    let mut fat_secs = Vec::with_capacity(fat_cnt);
    let mut fat_sec_set = HashSet::with_capacity(fat_cnt);
    for i in 0..109 {
        let entry = read_ole_u32(ole, 76 + 4 * i);
        if i < fat_cnt {
            if entry >= total_secs_u32 || !fat_sec_set.insert(entry) {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {}: invalid or duplicate OLE2 DIFAT entry {entry}",
                    ole_base + 76 + 4 * i
                )));
            }
            fat_secs.push(entry);
        } else if entry != OLE_FREESECT {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {}: non-free OLE2 header DIFAT tail entry 0x{entry:x}",
                ole_base + 76 + 4 * i
            )));
        }
    }

    let entries_per_sec = sec_sz / 4;
    let mut fat = Vec::with_capacity(fat_cnt * entries_per_sec);
    for &fs in &fat_secs {
        let off = 512 + (fs as usize) * sec_sz;
        for k in 0..entries_per_sec {
            let v = read_ole_u32(ole, off + 4 * k);
            let sec_idx = fat.len();
            if sec_idx >= total_secs {
                if v != OLE_FREESECT {
                    return Err(InstrumentError::InvalidThermo(format!(
                        "byte {}: non-free OLE2 FAT tail entry 0x{v:x}",
                        ole_base + off + 4 * k
                    )));
                }
            } else if v == OLE_DIFSECT {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {}: unexpected OLE2 DIFSECT entry when difat_cnt == 0",
                    ole_base + off + 4 * k
                )));
            } else if v == OLE_FATSECT {
                let sec_u32 = u32::try_from(sec_idx).unwrap_or(u32::MAX);
                if !fat_sec_set.contains(&sec_u32) {
                    return Err(InstrumentError::InvalidThermo(format!(
                        "byte {}: OLE2 FATSECT sector {sec_idx} is not listed in header DIFAT",
                        ole_base + off + 4 * k
                    )));
                }
            } else if v >= total_secs_u32 && !matches!(v, OLE_ENDOFCHAIN | OLE_FREESECT) {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {}: invalid OLE2 FAT entry 0x{v:x}",
                    ole_base + off + 4 * k
                )));
            }
            fat.push(v);
        }
    }
    if fat.len() < total_secs {
        return Err(InstrumentError::InvalidThermo(format!(
            "byte {ole_base}: OLE2 FAT covers {} sectors, fewer than total {total_secs}",
            fat.len()
        )));
    }
    for &fs in &fat_secs {
        if fat[fs as usize] != OLE_FATSECT {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {ole_base}: OLE2 DIFAT sector {fs} is not marked FATSECT in FAT"
            )));
        }
    }

    let mut minifat_secs = Vec::with_capacity(minifat_cnt);
    if minifat_cnt > 0 {
        let mut ms = first_minifat;
        let max_mini = u32::try_from(minifat_cnt * entries_per_sec).unwrap_or(u32::MAX);
        while ms < total_secs_u32 && minifat_secs.len() <= total_secs {
            minifat_secs.push(ms);
            let off = 512 + (ms as usize) * sec_sz;
            for k in 0..entries_per_sec {
                let v = read_ole_u32(ole, off + 4 * k);
                if v >= max_mini && !matches!(v, OLE_ENDOFCHAIN | OLE_FREESECT) {
                    return Err(InstrumentError::InvalidThermo(format!(
                        "byte {}: invalid OLE2 MiniFAT entry 0x{v:x}",
                        ole_base + off + 4 * k
                    )));
                }
            }
            ms = fat[ms as usize];
        }
        if ms != OLE_ENDOFCHAIN || minifat_secs.len() != minifat_cnt {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {ole_base}: OLE2 MiniFAT chain length {} (end 0x{ms:x}) does not match minifat_cnt {minifat_cnt}",
                minifat_secs.len()
            )));
        }
    }

    let mut dsec = first_dir;
    let mut dir_secs = Vec::new();
    let mut dir_slots = Vec::new();
    while dsec < total_secs_u32 && dir_secs.len() <= total_secs {
        dir_secs.push(dsec);
        let base = 512 + (dsec as usize) * sec_sz;
        for i in 0..(sec_sz / 128) {
            dir_slots.push(base + i * 128);
        }
        dsec = fat[dsec as usize];
    }
    if dsec != OLE_ENDOFCHAIN || dir_slots.is_empty() {
        return Err(InstrumentError::InvalidThermo(format!(
            "byte {ole_base}: corrupt OLE2 directory chain terminator 0x{dsec:x}"
        )));
    }
    let max_dir = u32::try_from(dir_slots.len()).unwrap_or(u32::MAX);
    let mut root_mini_secs = Vec::new();
    let mut dir_entries: Vec<(u8, u32, u32, u32, u32, usize)> =
        vec![(0, 0, 0, 0, 0, 0); dir_slots.len()];
    for (slot_idx, &slot_off) in dir_slots.iter().enumerate() {
        let e = &ole[slot_off..slot_off + 128];
        let etype = e[66];
        if etype == 0 {
            if slot_idx == 0 {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {}: missing OLE2 Root Entry in slot 0",
                    ole_base + slot_off
                )));
            }
            let links_ok =
                e[68..80].iter().all(|&b| b == 0) || e[68..80].iter().all(|&b| b == 0xFF);
            if e[0..68].iter().any(|&b| b != 0) || !links_ok || e[80..128].iter().any(|&b| b != 0) {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {}: non-empty unused OLE2 directory entry",
                    ole_base + slot_off
                )));
            }
            continue;
        }
        if !matches!(etype, 1 | 2 | 5) {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {}: unsupported OLE2 directory entry type {etype}",
                ole_base + slot_off + 66
            )));
        }
        if (slot_idx == 0) != (etype == 5) {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {}: OLE2 Root Entry must appear in slot 0 only (slot {slot_idx}, type {etype})",
                ole_base + slot_off + 66
            )));
        }
        let nlen = read_ole_u16(e, 64) as usize;
        if !(2..=64).contains(&nlen) || !nlen.is_multiple_of(2) {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {}: invalid OLE2 directory entry name length {nlen}",
                ole_base + slot_off + 64
            )));
        }
        if e[nlen..64].iter().any(|&b| b != 0) {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {}: non-zero OLE2 directory name padding",
                ole_base + slot_off + nlen
            )));
        }
        let name = decode_strict_utf16le(&e[..nlen - 2]).map_err(|msg| {
            InstrumentError::InvalidThermo(format!(
                "byte {}: invalid OLE2 directory name: {msg}",
                ole_base + slot_off
            ))
        })?;
        let name_ok = match etype {
            5 => name == "Root Entry",
            1 => matches!(name.as_str(), "SiiXcalibur" | "TSQ8"),
            2 => matches!(name.as_str(), "AuditData" | "LCQ Header" | "Data" | "Text"),
            _ => false,
        };
        if !name_ok {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {}: unknown OLE2 directory entry name {name:?} for type {etype}",
                ole_base + slot_off
            )));
        }
        if e[67] > 1 {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {}: invalid OLE2 directory color {}",
                ole_base + slot_off + 67,
                e[67]
            )));
        }
        let left = read_ole_u32(e, 68);
        let right = read_ole_u32(e, 72);
        let child = read_ole_u32(e, 76);
        for (link_off, link) in [(68usize, left), (72, right), (76, child)] {
            if link != OLE_FREESECT && link >= max_dir {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {}: invalid OLE2 directory tree link 0x{link:x}",
                    ole_base + slot_off + link_off
                )));
            }
        }
        if etype == 5 && (left != OLE_FREESECT || right != OLE_FREESECT) {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {}: OLE2 Root Entry must have NOSTREAM sibling links",
                ole_base + slot_off + 68
            )));
        }
        if etype == 2 && child != OLE_FREESECT {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {}: OLE2 stream entry must have NOSTREAM child link",
                ole_base + slot_off + 76
            )));
        }
        if e[80..96].iter().any(|&b| b != 0) || read_ole_u32(e, 96) != 0 {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {}: non-zero OLE2 directory CLSID or state bits",
                ole_base + slot_off + 80
            )));
        }
        let ctime = read_ole_u64(e, 100);
        let mtime = read_ole_u64(e, 108);
        if etype == 2 {
            if ctime != 0 || mtime != 0 {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {}: non-zero OLE2 stream timestamps",
                    ole_base + slot_off + 100
                )));
            }
        } else {
            check_filetime(ctime, ole_base + slot_off + 100, "OLE2.ctime")?;
            check_filetime(mtime, ole_base + slot_off + 108, "OLE2.mtime")?;
            state.record_zero_masked(ole_base + slot_off + 100, ole_base + slot_off + 116);
        }
        let start_sec = read_ole_u32(e, 116);
        let size_lo = read_ole_u32(e, 120) as usize;
        if read_ole_u32(e, 124) != 0 {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {}: non-zero OLE2 directory size_hi",
                ole_base + slot_off + 124
            )));
        }
        dir_entries[slot_idx] = (etype, left, right, child, start_sec, size_lo);
        match etype {
            5 => {
                if size_lo == 0 {
                    if start_sec != OLE_ENDOFCHAIN || minifat_cnt != 0 {
                        return Err(InstrumentError::InvalidThermo(format!(
                            "byte {}: empty OLE2 Root Entry mini-stream has start 0x{start_sec:x}, minifat_cnt {minifat_cnt}",
                            ole_base + slot_off + 116
                        )));
                    }
                } else {
                    if start_sec >= total_secs_u32 {
                        return Err(InstrumentError::InvalidThermo(format!(
                            "byte {}: invalid OLE2 Root Entry start sector 0x{start_sec:x}",
                            ole_base + slot_off + 116
                        )));
                    }
                    let mut rs = start_sec;
                    while rs < total_secs_u32 && root_mini_secs.len() <= total_secs {
                        root_mini_secs.push(rs);
                        rs = fat[rs as usize];
                    }
                    let expected_secs = size_lo.div_ceil(sec_sz);
                    if rs != OLE_ENDOFCHAIN || root_mini_secs.len() != expected_secs {
                        return Err(InstrumentError::InvalidThermo(format!(
                            "byte {}: OLE2 Root Entry mini-stream chain length {} (end 0x{rs:x}) does not match size {size_lo}",
                            ole_base + slot_off + 116,
                            root_mini_secs.len()
                        )));
                    }
                }
            }
            1 => {
                if start_sec != 0 || size_lo != 0 {
                    return Err(InstrumentError::InvalidThermo(format!(
                        "byte {}: OLE2 storage entry must have zero start sector and size (got 0x{start_sec:x}, {size_lo})",
                        ole_base + slot_off + 116
                    )));
                }
            }
            2 if size_lo == 0 && !matches!(start_sec, 0 | OLE_ENDOFCHAIN) => {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {}: zero-size OLE2 stream has invalid start sector 0x{start_sec:x}",
                    ole_base + slot_off + 116
                )));
            }
            _ => {}
        }
    }

    validate_ole_tree(&dir_entries, ole_base)?;
    let minifat: Vec<u32> = minifat_secs
        .iter()
        .flat_map(|&ms| {
            let off = 512 + (ms as usize) * sec_sz;
            (0..entries_per_sec).map(move |k| read_ole_u32(ole, off + 4 * k))
        })
        .collect();
    validate_ole_minifat_ownership(&minifat, &dir_entries, mini_cutoff as usize, ole_base)?;

    let mut owned: HashSet<u32> = HashSet::with_capacity(total_secs);
    for &s in fat_secs
        .iter()
        .chain(dir_secs.iter())
        .chain(minifat_secs.iter())
        .chain(root_mini_secs.iter())
    {
        if !owned.insert(s) {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {ole_base}: OLE2 sector {s} belongs to more than one structural chain"
            )));
        }
    }
    for st in parsed.streams() {
        if st.size > 0 && st.size >= mini_cutoff as usize {
            for &(a, b) in &st.extents {
                if a < 512 || !(a - 512).is_multiple_of(sec_sz) {
                    return Err(InstrumentError::InvalidThermo(format!(
                        "byte {}: unaligned regular OLE2 stream extent {a}..{b}",
                        ole_base + a
                    )));
                }
                let mut cur_off = a;
                while cur_off < b {
                    let sec = u32::try_from((cur_off - 512) / sec_sz).unwrap_or(u32::MAX);
                    if !owned.insert(sec) {
                        return Err(InstrumentError::InvalidThermo(format!(
                            "byte {ole_base}: OLE2 regular stream sector {sec} overlaps another sector owner"
                        )));
                    }
                    cur_off = cur_off.saturating_add(sec_sz);
                }
            }
        }
    }
    for (sec_idx, &entry) in fat.iter().enumerate().take(total_secs) {
        let sec_u32 = u32::try_from(sec_idx).unwrap_or(u32::MAX);
        if !owned.contains(&sec_u32) && entry != OLE_FREESECT {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {ole_base}: unowned OLE2 sector {sec_idx} has non-free FAT entry 0x{entry:x}"
            )));
        }
    }
    Ok(())
}

/// Requires every used directory entry to sit in the Root Entry's red-black tree exactly once, so an entry no reader
/// walks to (and its start sector, size, and timestamps) cannot ride along unchecked.
fn validate_ole_tree(entries: &[(u8, u32, u32, u32, u32, usize)], ole_base: usize) -> Result<()> {
    let mut reached = vec![false; entries.len()];
    let mut stack = vec![0u32];
    while let Some(id) = stack.pop() {
        let i = id as usize;
        if i >= entries.len() || entries[i].0 == 0 || std::mem::replace(&mut reached[i], true) {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {ole_base}: OLE2 directory tree links to empty, missing, or repeated entry {id}"
            )));
        }
        let (_, left, right, child, _, _) = entries[i];
        stack.extend(
            [left, right, child]
                .into_iter()
                .filter(|&l| l != OLE_FREESECT),
        );
    }
    if let Some(i) = (0..entries.len()).find(|&i| entries[i].0 != 0 && !reached[i]) {
        return Err(InstrumentError::InvalidThermo(format!(
            "byte {ole_base}: OLE2 directory entry {i} is not in the directory tree"
        )));
    }
    Ok(())
}

/// Requires each mini stream's MiniFAT chain to be exactly as long as its size and every MiniFAT entry no stream owns
/// to be free, as the sector pass does for the FAT.
fn validate_ole_minifat_ownership(
    minifat: &[u32],
    entries: &[(u8, u32, u32, u32, u32, usize)],
    mini_cutoff: usize,
    ole_base: usize,
) -> Result<()> {
    let mut owned = vec![false; minifat.len()];
    for &(etype, _, _, _, start, size) in entries {
        if etype != 2 || size == 0 || size >= mini_cutoff {
            continue;
        }
        let mut at = start;
        for left in (0..size.div_ceil(64)).rev() {
            let i = at as usize;
            if i >= minifat.len() || std::mem::replace(&mut owned[i], true) {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {ole_base}: OLE2 mini stream chain reaches missing or shared mini sector {at}"
                )));
            }
            at = minifat[i];
            if (left == 0) != (at == OLE_ENDOFCHAIN) {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {ole_base}: OLE2 mini stream chain length does not match its size {size}"
                )));
            }
        }
    }
    if let Some(i) = (0..minifat.len()).find(|&i| !owned[i] && minifat[i] != OLE_FREESECT) {
        return Err(InstrumentError::InvalidThermo(format!(
            "byte {ole_base}: unowned OLE2 MiniFAT entry {i} is 0x{:x}, not free",
            minifat[i]
        )));
    }
    Ok(())
}

fn record_ole_span(
    extents: &[(usize, usize)],
    ole_base: usize,
    start: usize,
    end: usize,
    kind: FieldKind,
    state: &mut ParseState,
) {
    if start >= end {
        return;
    }
    for (a, b) in ole::place(extents, start, end) {
        state.record_span(ole_base + a, ole_base + b, kind);
    }
}

fn map_ole_extents(
    extents: &[(usize, usize)],
    ole_base: usize,
    start: usize,
    end: usize,
) -> Vec<(usize, usize)> {
    ole::place(extents, start, end)
        .into_iter()
        .map(|(a, b)| (ole_base + a, ole_base + b))
        .collect()
}

fn parse_ole_lcq_header(
    stream: &[u8],
    ole_base: usize,
    extents: &[(usize, usize)],
    state: &mut ParseState,
) -> Result<()> {
    if stream.len() != FILE_HEADER_LEN {
        return Err(InstrumentError::InvalidThermo(format!(
            "byte {ole_base}: OLE2 LCQ Header has {} bytes, expected {FILE_HEADER_LEN}",
            stream.len()
        )));
    }
    let mut sub_state = ParseState::default();
    let mut cur = Cursor::new(stream, 0, stream.len(), &mut sub_state);
    let _hdr = parse_file_header(&mut cur, FILE_TYPE_METHOD)?;
    for sp in sub_state.spans {
        record_ole_span(extents, ole_base, sp.start, sp.end, sp.kind, state);
    }
    for sf in sub_state.strings {
        let mut mapped = Vec::new();
        for (a, b) in sf.extents {
            mapped.extend(map_ole_extents(extents, ole_base, a, b));
        }
        state.record_string(StringField {
            extents: mapped,
            encoding: sf.encoding,
            role: sf.role,
            text: sf.text,
        });
    }
    for (a, b) in sub_state.zero_masked {
        for (oa, ob) in map_ole_extents(extents, ole_base, a, b) {
            state.record_zero_masked(oa, ob);
        }
    }
    Ok(())
}

const ALLOWED_XML_DECLS: &[&str] = &[
    "<?xml version=\"1.0\"?>",
    "<?xml version=\"1.0\" encoding=\"utf-8\"?>",
    "<?xml version=\"1.0\" encoding=\"UTF-8\"?>",
];
const XSD_NS_URI: &str = "http://www.w3.org/2001/XMLSchema";
const XSI_NS_URI: &str = "http://www.w3.org/2001/XMLSchema-instance";

/// Validates the optional leading XML declaration against a closed byte-exact set and refuses
/// every processing instruction, comment, CDATA section, or DOCTYPE anywhere in `xml_str`.
/// Returns the byte offset immediately after the leading declaration (or `0` when absent).
fn validate_xml_prolog_and_pis(xml_str: &str, ole_base: usize, stream_name: &str) -> Result<usize> {
    let decl_end = if let Some(rest) = xml_str.strip_prefix("<?") {
        let Some(end) = rest.find("?>") else {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {ole_base}: unterminated XML declaration in {stream_name}"
            )));
        };
        let decl = &xml_str[..2 + end + 2];
        if !ALLOWED_XML_DECLS.contains(&decl) {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {ole_base}: disallowed XML declaration {decl:?} in {stream_name}"
            )));
        }
        2 + end + 2
    } else {
        0
    };
    if memchr::memmem::find(&xml_str.as_bytes()[decl_end..], b"<?").is_some() {
        return Err(InstrumentError::InvalidThermo(format!(
            "byte {ole_base}: unexpected XML processing instruction in {stream_name}"
        )));
    }
    if memchr::memmem::find(xml_str.as_bytes(), b"<!").is_some() {
        return Err(InstrumentError::InvalidThermo(format!(
            "byte {ole_base}: unexpected XML comment, CDATA, or DOCTYPE in {stream_name}"
        )));
    }
    Ok(decl_end)
}

/// Parses UTF-8 XML in `SiiXcalibur/Data` strictly with `roxmltree`, typing every byte and
/// extracting every sensitive attribute or text span.
fn parse_ole_sii_xml(
    stream: &[u8],
    ole_base: usize,
    extents: &[(usize, usize)],
    state: &mut ParseState,
) -> Result<()> {
    let bom_len = if stream.starts_with(&[0xEF, 0xBB, 0xBF]) {
        3
    } else {
        0
    };
    let xml_str = std::str::from_utf8(&stream[bom_len..]).map_err(|e| {
        InstrumentError::InvalidThermo(format!(
            "byte {ole_base}: OLE2 SiiXcalibur/Data is not valid UTF-8: {e}"
        ))
    })?;
    let decl_end = validate_xml_prolog_and_pis(xml_str, ole_base, "OLE2 SiiXcalibur/Data")?;
    let doc = roxmltree::Document::parse(xml_str).map_err(|e| {
        InstrumentError::InvalidThermo(format!(
            "byte {ole_base}: OLE2 SiiXcalibur/Data is not valid XML: {e}"
        ))
    })?;
    for node in doc.descendants() {
        if node.is_comment() || node.is_pi() {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {ole_base}: unexpected XML comment or processing instruction in OLE2 SiiXcalibur/Data"
            )));
        }
        if node.is_element() {
            if node.namespaces().next().is_some() {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {ole_base}: unexpected XML namespace declaration in OLE2 SiiXcalibur/Data"
                )));
            }
            if node.tag_name().namespace().is_some() {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {ole_base}: unexpected namespaced XML element in OLE2 SiiXcalibur/Data"
                )));
            }
            let tag = node.tag_name().name();
            if SII_XML_TAGS.binary_search(&tag).is_err() {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {ole_base}: unknown XML element <{tag}> in OLE2 SiiXcalibur/Data"
                )));
            }
            for attr in node.attributes() {
                if attr.namespace().is_some() {
                    return Err(InstrumentError::InvalidThermo(format!(
                        "byte {ole_base}: unexpected namespaced XML attribute on <{tag}> in OLE2 SiiXcalibur/Data"
                    )));
                }
                let aname = attr.name();
                if SII_XML_ATTRS.binary_search(&aname).is_err() {
                    return Err(InstrumentError::InvalidThermo(format!(
                        "byte {ole_base}: unknown XML attribute {aname:?} on <{tag}> in OLE2 SiiXcalibur/Data"
                    )));
                }
            }
            if tag == "Property"
                && let Some(prop) = node.attribute("Name")
                && SII_XML_PROPERTIES.binary_search(&prop).is_err()
            {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {ole_base}: unknown Property Name {prop:?} in OLE2 SiiXcalibur/Data"
                )));
            }
        }
    }

    let mut sensitive: Vec<(usize, usize, StringRole, String)> = Vec::new();
    let bytes = xml_str.as_bytes();
    let mut i = decl_end;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            if bytes[i..].starts_with(b"<?") || bytes[i..].starts_with(b"<!") {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {ole_base}: unexpected XML prolog, PI, comment, or CDATA in OLE2 SiiXcalibur/Data"
                )));
            }
            if bytes[i..].starts_with(b"</") {
                if let Some(end) = memchr::memchr(b'>', &bytes[i + 2..]) {
                    let close_tag = trim_xml_space(&xml_str[i + 2..i + 2 + end]);
                    if close_tag.contains(':') || SII_XML_TAGS.binary_search(&close_tag).is_err() {
                        return Err(InstrumentError::InvalidThermo(format!(
                            "byte {ole_base}: unknown XML closing tag </{close_tag}> in OLE2 SiiXcalibur/Data"
                        )));
                    }
                    i += 2 + end + 1;
                    continue;
                }
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {ole_base}: unterminated XML closing tag in OLE2 SiiXcalibur/Data"
                )));
            }

            let tag_start = i + 1;
            let mut j = tag_start;
            while j < bytes.len() && !matches!(bytes[j], b' ' | b'\t' | b'\r' | b'\n' | b'/' | b'>')
            {
                j += 1;
            }
            let tag = &xml_str[tag_start..j];
            if tag.contains(':') || SII_XML_TAGS.binary_search(&tag).is_err() {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {ole_base}: unknown or prefixed XML element <{tag}> in OLE2 SiiXcalibur/Data"
                )));
            }

            let mut attrs: Vec<(&str, usize, usize, &str)> = Vec::new();
            while j < bytes.len() {
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j >= bytes.len() || bytes[j] == b'>' {
                    if j < bytes.len() {
                        j += 1;
                    }
                    break;
                }
                if bytes[j] == b'/' {
                    j += 1;
                    if j < bytes.len() && bytes[j] == b'>' {
                        j += 1;
                    }
                    break;
                }
                let attr_start = j;
                while j < bytes.len()
                    && !matches!(bytes[j], b'=' | b' ' | b'\t' | b'\r' | b'\n' | b'>')
                {
                    j += 1;
                }
                let attr_name = &xml_str[attr_start..j];
                if attr_name == "xmlns"
                    || attr_name.starts_with("xmlns:")
                    || attr_name.contains(':')
                    || SII_XML_ATTRS.binary_search(&attr_name).is_err()
                {
                    return Err(InstrumentError::InvalidThermo(format!(
                        "byte {ole_base}: disallowed XML attribute {attr_name:?} on <{tag}> in OLE2 SiiXcalibur/Data"
                    )));
                }
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b'=' {
                    j += 1;
                    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if j < bytes.len() && matches!(bytes[j], b'"' | b'\'') {
                        let quote = bytes[j];
                        j += 1;
                        let val_start = j;
                        if let Some(rel_end) = memchr::memchr(quote, &bytes[val_start..]) {
                            let val_end = val_start + rel_end;
                            attrs.push((
                                attr_name,
                                val_start,
                                val_end,
                                &xml_str[val_start..val_end],
                            ));
                            j = val_end + 1;
                        } else {
                            break;
                        }
                    }
                }
            }

            let prop_name = if tag == "Property" {
                attrs.iter().find(|&&(k, _, _, _)| k == "Name").map(|a| a.3)
            } else {
                None
            };
            for (attr_name, val_start, val_end, val) in attrs {
                if val.is_empty() {
                    continue;
                }
                if let Some(role) = classify_sii_xml_attr(tag, prop_name, attr_name, val) {
                    sensitive.push((bom_len + val_start, bom_len + val_end, role, val.to_owned()));
                }
            }
            i = j;
        } else {
            let text_start = i;
            let text_end = memchr::memchr(b'<', &bytes[i..]).map_or(bytes.len(), |rel| i + rel);
            let val = &xml_str[text_start..text_end];
            if !trim_xml_space(val).is_empty() && !is_safe_sii_xml_literal(trim_xml_space(val)) {
                sensitive.push((
                    bom_len + text_start,
                    bom_len + text_end,
                    StringRole::OleMethodXmlSensitive,
                    val.to_owned(),
                ));
            }
            i = text_end;
        }
    }

    sensitive.sort_unstable_by_key(|&(a, b, _, _)| (a, b));
    let mut cursor = 0usize;
    for (a, b, role, text) in sensitive {
        if a < cursor {
            continue;
        }
        if a > cursor {
            record_ole_span(extents, ole_base, cursor, a, FieldKind::Fixed, state);
        }
        record_ole_span(
            extents,
            ole_base,
            a,
            b,
            FieldKind::String(StringEncoding::Utf8, role),
            state,
        );
        state.record_string(StringField {
            extents: map_ole_extents(extents, ole_base, a, b),
            encoding: StringEncoding::Utf8,
            role,
            text,
        });
        cursor = b;
    }
    if cursor < stream.len() {
        record_ole_span(
            extents,
            ole_base,
            cursor,
            stream.len(),
            FieldKind::Fixed,
            state,
        );
    }
    Ok(())
}

/// Trims only the four XML whitespace characters, so a value of other Unicode spaces is not taken for empty.
fn trim_xml_space(s: &str) -> &str {
    s.trim_matches(|c| matches!(c, ' ' | '\t' | '\r' | '\n'))
}

fn is_safe_sii_xml_literal(val: &str) -> bool {
    if val.is_empty()
        || matches!(
            val,
            "True"
                | "False"
                | "true"
                | "false"
                | "New Instrument Method"
                | "Equilibration"
                | "Inject"
                | "InjectPreparation"
                | "InstrumentSetup"
                | "MassSpectrometerSync"
                | "PostRun"
                | "Run"
                | "StartRun"
                | "StopRun"
        )
    {
        return true;
    }
    pattern!(
        Regex,
        r"^(?:-?[0-9]+(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?|\{?[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\}?)$"
    )
    .is_match(val)
}

fn classify_sii_xml_attr(
    tag: &str,
    prop_name: Option<&str>,
    attr_name: &str,
    val: &str,
) -> Option<StringRole> {
    if tag == "Property"
        && attr_name == "Value"
        && let Some(name) = prop_name
        && matches!(
            name,
            "UserName" | "UserFullName" | "UserId" | "UserRoleId" | "UserRoleName" | "LastOperator"
        )
    {
        return Some(StringRole::OleMethodXmlPersonal);
    }
    if tag == "Server" && attr_name == "value" {
        return Some(StringRole::OleMethodXmlSensitive);
    }
    if is_safe_sii_xml_literal(val) {
        return None;
    }
    if tag == "Property" && attr_name == "Name" && SII_XML_PROPERTIES.binary_search(&val).is_ok() {
        return None;
    }
    Some(StringRole::OleMethodXmlSensitive)
}

/// Parses UTF-16LE method text streams (`SiiXcalibur/Text`, `TSQ8/Text`), strictly validating
/// UTF-16LE and typing every non-line-ending text span for UTF-16LE masking.
fn parse_ole_utf16_text(
    stream_name: &str,
    stream: &[u8],
    ole_base: usize,
    extents: &[(usize, usize)],
    state: &mut ParseState,
) -> Result<()> {
    let text = decode_strict_utf16le(stream).map_err(|msg| {
        InstrumentError::InvalidThermo(format!(
            "byte {ole_base}: invalid UTF-16LE in OLE2 stream {stream_name:?}: {msg}"
        ))
    })?;

    let mut sensitive: Vec<(usize, usize, String)> = Vec::new();
    let mut utf16_byte = 0usize;
    let mut run_start_u16: Option<usize> = None;
    let mut run_start_u8: usize = 0;

    for (idx, ch) in text.char_indices() {
        let u16_len = ch.len_utf16() * 2;
        if matches!(ch, '\u{FEFF}' | '\r' | '\n') {
            if let Some(start_u16) = run_start_u16.take() {
                sensitive.push((start_u16, utf16_byte, text[run_start_u8..idx].to_owned()));
            }
        } else if run_start_u16.is_none() {
            run_start_u16 = Some(utf16_byte);
            run_start_u8 = idx;
        }
        utf16_byte += u16_len;
    }
    if let Some(start_u16) = run_start_u16 {
        sensitive.push((start_u16, utf16_byte, text[run_start_u8..].to_owned()));
    }

    let mut cursor = 0usize;
    for (a, b, val_text) in sensitive {
        if a > cursor {
            record_ole_span(extents, ole_base, cursor, a, FieldKind::Fixed, state);
        }
        record_ole_span(
            extents,
            ole_base,
            a,
            b,
            FieldKind::String(StringEncoding::Utf16Le, StringRole::OleMethodTextSensitive),
            state,
        );
        state.record_string(StringField {
            extents: map_ole_extents(extents, ole_base, a, b),
            encoding: StringEncoding::Utf16Le,
            role: StringRole::OleMethodTextSensitive,
            text: val_text,
        });
        cursor = b;
    }
    if cursor < stream.len() {
        record_ole_span(
            extents,
            ole_base,
            cursor,
            stream.len(),
            FieldKind::Fixed,
            state,
        );
    }
    Ok(())
}

/// Inflates gzip-compressed `TSQ8/Data` XML, validates its XML syntax, and verifies fail-closed
/// that it carries only instrument acquisition parameters (no Han text, paths, or personal tags).
fn parse_ole_tsq_gzip_xml(
    stream: &[u8],
    ole_base: usize,
    extents: &[(usize, usize)],
    state: &mut ParseState,
) -> Result<()> {
    if stream.len() < 18 || !stream.starts_with(&[0x1F, 0x8B, 0x08]) {
        return Err(InstrumentError::InvalidThermo(format!(
            "byte {ole_base}: OLE2 TSQ8/Data is not a valid deflate gzip stream"
        )));
    }
    let flg = stream[3];
    let mtime = read_ole_u32(stream, 4);
    let xfl = stream[8];
    let os_byte = stream[9];
    if flg != 0
        || (mtime != 0 && !(UNIX_1990..=UNIX_2100).contains(&mtime))
        || !matches!(xfl, 0 | 2 | 4)
        || (os_byte > 13 && os_byte != 255)
    {
        return Err(InstrumentError::InvalidThermo(format!(
            "byte {ole_base}: unexpected gzip header in OLE2 TSQ8/Data (flg={flg}, mtime={mtime}, xfl={xfl}, os={os_byte})"
        )));
    }
    let mut reader = stream;
    let mut decoder = GzDecoder::new(&mut reader);
    let mut inflated = Vec::new();
    decoder.read_to_end(&mut inflated).map_err(|e| {
        InstrumentError::InvalidThermo(format!(
            "byte {ole_base}: corrupt gzip in OLE2 TSQ8/Data: {e}"
        ))
    })?;
    if !reader.is_empty() {
        return Err(InstrumentError::InvalidThermo(format!(
            "byte {ole_base}: OLE2 TSQ8/Data has {} trailing bytes after gzip member",
            reader.len()
        )));
    }
    let body = inflated
        .strip_prefix(&[0xEF, 0xBB, 0xBF])
        .unwrap_or(&inflated);
    let xml_str = std::str::from_utf8(body).map_err(|e| {
        InstrumentError::InvalidThermo(format!(
            "byte {ole_base}: inflated TSQ8/Data is not valid UTF-8: {e}"
        ))
    })?;
    let decl_end = validate_xml_prolog_and_pis(xml_str, ole_base, "compressed TSQ8/Data")?;
    let doc = roxmltree::Document::parse(xml_str).map_err(|e| {
        InstrumentError::InvalidThermo(format!(
            "byte {ole_base}: inflated TSQ8/Data is not valid XML: {e}"
        ))
    })?;

    for node in doc.descendants() {
        if node.is_comment() || node.is_pi() {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {ole_base}: unexpected XML comment or processing instruction in compressed TSQ8/Data"
            )));
        }
        if node.is_element() {
            for ns in node.namespaces() {
                let ns_ok = matches!(
                    (ns.name(), ns.uri()),
                    (Some("xsd"), XSD_NS_URI) | (Some("xsi"), XSI_NS_URI)
                );
                if !ns_ok {
                    return Err(InstrumentError::InvalidThermo(format!(
                        "byte {ole_base}: disallowed XML namespace {:?}={:?} in compressed TSQ8/Data",
                        ns.name(),
                        ns.uri()
                    )));
                }
            }
            if node.tag_name().namespace().is_some() {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {ole_base}: unexpected namespaced XML element in compressed TSQ8/Data"
                )));
            }
            let tag = node.tag_name().name();
            if TSQ8_XML_TAGS.binary_search(&tag).is_err() {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {ole_base}: unknown XML element <{tag}> in compressed TSQ8/Data"
                )));
            }
            for attr in node.attributes() {
                if attr.namespace() != Some(XSI_NS_URI) {
                    return Err(InstrumentError::InvalidThermo(format!(
                        "byte {ole_base}: unexpected XML attribute {:?} (ns {:?}) on <{tag}> in compressed TSQ8/Data",
                        attr.name(),
                        attr.namespace()
                    )));
                }
                let aname = attr.name();
                let val = attr.value();
                let attr_ok = match aname {
                    "nil" => matches!(val, "true" | "false"),
                    "type" => matches!(
                        val,
                        "TripleQuadMSFullScanEvent"
                            | "TripleQuadMSSIMEvent"
                            | "TripleQuadMSSRMEvent"
                            | "TripleQuadScanEvent"
                    ),
                    _ => false,
                };
                if !attr_ok {
                    return Err(InstrumentError::InvalidThermo(format!(
                        "byte {ole_base}: unexpected XML attribute xsi:{aname}={val:?} on <{tag}> in compressed TSQ8/Data"
                    )));
                }
            }
        } else if node.is_text()
            && let Some(raw_text) = node.text()
        {
            let v = trim_xml_space(raw_text);
            if !v.is_empty() && !is_safe_tsq_xml_value(v) {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {ole_base}: unexpected text value {v:?} in compressed TSQ8/Data"
                )));
            }
        }
    }
    validate_tsq_xml_lexical(&xml_str[decl_end..], ole_base)?;

    for (oa, ob) in map_ole_extents(extents, ole_base, 4, 8) {
        state.record_zero_masked(oa, ob);
    }
    record_ole_span(
        extents,
        ole_base,
        0,
        stream.len(),
        FieldKind::EmbeddedFile,
        state,
    );
    Ok(())
}

/// Lexically validates every raw element and attribute token in decompressed `TSQ8/Data` XML so
/// raw namespace declarations (`xmlns=""`, redundant prefixes) and raw qualified names cannot
/// evade semantic checks.
fn validate_tsq_xml_lexical(xml_body: &str, ole_base: usize) -> Result<()> {
    let bytes = xml_body.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let Some(rel) = memchr::memchr(b'<', &bytes[i..]) else {
            break;
        };
        i += rel;
        if bytes[i..].starts_with(b"<?") || bytes[i..].starts_with(b"<!") {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {ole_base}: unexpected XML PI, comment, CDATA, or DOCTYPE in compressed TSQ8/Data"
            )));
        }
        if bytes[i..].starts_with(b"</") {
            let Some(end) = memchr::memchr(b'>', &bytes[i + 2..]) else {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {ole_base}: unterminated closing tag in compressed TSQ8/Data"
                )));
            };
            let close_tag = trim_xml_space(&xml_body[i + 2..i + 2 + end]);
            if close_tag.contains(':') || TSQ8_XML_TAGS.binary_search(&close_tag).is_err() {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {ole_base}: unknown or prefixed closing tag </{close_tag}> in compressed TSQ8/Data"
                )));
            }
            i += 2 + end + 1;
            continue;
        }
        let tag_start = i + 1;
        let mut j = tag_start;
        while j < bytes.len() && !matches!(bytes[j], b' ' | b'\t' | b'\r' | b'\n' | b'/' | b'>') {
            j += 1;
        }
        let tag = &xml_body[tag_start..j];
        if tag.contains(':') || TSQ8_XML_TAGS.binary_search(&tag).is_err() {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {ole_base}: unknown or prefixed element <{tag}> in compressed TSQ8/Data"
            )));
        }
        while j < bytes.len() {
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= bytes.len() {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {ole_base}: unterminated start tag <{tag}> in compressed TSQ8/Data"
                )));
            }
            if bytes[j] == b'>' {
                j += 1;
                break;
            }
            if bytes[j] == b'/' {
                j += 1;
                if j < bytes.len() && bytes[j] == b'>' {
                    j += 1;
                    break;
                }
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {ole_base}: malformed self-closing tag <{tag}> in compressed TSQ8/Data"
                )));
            }
            let attr_start = j;
            while j < bytes.len() && !matches!(bytes[j], b'=' | b' ' | b'\t' | b'\r' | b'\n' | b'>')
            {
                j += 1;
            }
            let attr_name = &xml_body[attr_start..j];
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= bytes.len() || bytes[j] != b'=' {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {ole_base}: malformed attribute {attr_name:?} on <{tag}> in compressed TSQ8/Data"
                )));
            }
            j += 1;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= bytes.len() || !matches!(bytes[j], b'"' | b'\'') {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {ole_base}: unquoted attribute {attr_name:?} on <{tag}> in compressed TSQ8/Data"
                )));
            }
            let quote = bytes[j];
            j += 1;
            let val_start = j;
            let Some(rel_end) = memchr::memchr(quote, &bytes[val_start..]) else {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {ole_base}: unterminated attribute value for {attr_name:?} in compressed TSQ8/Data"
                )));
            };
            let val_end = val_start + rel_end;
            let val = &xml_body[val_start..val_end];
            let ok = match attr_name {
                "xmlns:xsd" => val == XSD_NS_URI,
                "xmlns:xsi" => val == XSI_NS_URI,
                "xsi:nil" => matches!(val, "true" | "false"),
                "xsi:type" => matches!(
                    val,
                    "TripleQuadMSFullScanEvent"
                        | "TripleQuadMSSIMEvent"
                        | "TripleQuadMSSRMEvent"
                        | "TripleQuadScanEvent"
                ),
                _ => false,
            };
            if !ok {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {ole_base}: disallowed XML attribute {attr_name}={val:?} on <{tag}> in compressed TSQ8/Data"
                )));
            }
            j = val_end + 1;
        }
        i = j;
    }
    Ok(())
}

fn is_safe_tsq_xml_value(val: &str) -> bool {
    if TSQ8_XML_ENUMS.binary_search(&val).is_ok() {
        return true;
    }
    pattern!(
        Regex,
        r"^(?:-?[0-9]+(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?|[0-9]+(?:\.[0-9]+)?-[0-9]+(?:\.[0-9]+)?|[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12})$"
    )
    .is_match(val)
}

/// Parses one controller (`kind == 0` MS or `kind == 5` auxiliary/status): its `RunHeader`,
/// `InstID`, `GenericDataHeader`s, `InstLog`, `ErrorLog`, and (for MS) `ScanEvents`, `TrailerGDH`,
/// `TuneGDH`, `TuneRecords`, `ScanIndex`, `ScanData`, `Trailer`, and `ScanParams`.
fn parse_controller(
    data: &[u8],
    kind: u32,
    number: u32,
    rh_off: usize,
    state: &mut ParseState,
) -> Result<ParsedController> {
    if !matches!(kind, 0 | 5) {
        return Err(InstrumentError::InvalidThermo(format!(
            "byte {rh_off}: unsupported controller kind {kind} (expected 0 for MS or 5 for auxiliary)"
        )));
    }
    let rh_end = rh_off
        .checked_add(RUN_HEADER_LEN)
        .filter(|&e| e <= data.len())
        .ok_or_else(|| {
            InstrumentError::InvalidThermo(format!(
                "byte {rh_off}: RunHeader runs past EOF ({})",
                data.len()
            ))
        })?;

    let mut cur = Cursor::new(data, rh_off, rh_end, state);

    let info = SampleInfo::read(&mut cur)?;
    let (si_unk0, si_unk1) = (info.version, info.flag);
    if si_unk0 > 10 || si_unk1 != 0 {
        return Err(cur.err(
            rh_off,
            format!("unexpected RunHeader SampleInfo version/flag ({si_unk0}, {si_unk1})"),
        ));
    }
    let ScanBounds {
        first: first_scan,
        last: last_scan,
    } = info.bounds;
    let inst_log_count = info.inst_log_len;
    let error_log_count = info.error_log_len;
    if info.reserved_18 != [0; 16] {
        return Err(cur.err(rh_off + 0x18, "non-zero RunHeader.SampleInfo.reserved_18"));
    }
    let unk_28 = info.unknown_28;
    if unk_28 != 0.0 {
        return Err(cur.err(
            rh_off + 0x28,
            format!("unexpected non-zero RunHeader.SampleInfo.unknown_28 {unk_28}"),
        ));
    }
    let max_ion_current = info.max_ion_current;
    let low_mz = info.low_mz;
    let high_mz = info.high_mz;
    let start_time = info.start_time;
    let end_time = info.end_time;
    if kind == 5 {
        let aux_ok = max_ion_current == 0.0
            && (low_mz == 0.0 || low_mz == f64::MAX)
            && high_mz == 0.0
            && (start_time == 0.0 || start_time == f64::MAX)
            && end_time == 0.0;
        if !aux_ok {
            return Err(cur.err(
                rh_off + 0x30,
                "out-of-range auxiliary RunHeader SampleInfo floats",
            ));
        }
    } else {
        domain::ION_CURRENT.check(max_ion_current, rh_off + 0x30, "RunHeader.max_ion_current")?;
        domain::MZ.check(low_mz, rh_off + 0x38, "RunHeader.low_mz")?;
        domain::MZ.check(high_mz, rh_off + 0x40, "RunHeader.high_mz")?;
        domain::MINUTES.check(start_time, rh_off + 0x48, "RunHeader.start_time")?;
        domain::MINUTES.check(end_time, rh_off + 0x50, "RunHeader.end_time")?;
        if low_mz > high_mz || start_time > end_time {
            return Err(cur.err(
                rh_off + 0x38,
                "inverted RunHeader m/z or retention time range",
            ));
        }
    }

    cur.fixed_zeros(0xD4 - 0x58, "RunHeader.reserved_58")?;
    let channel_tag = cur.fixed_utf16_slot(
        0x248 - 0xD4,
        StringRole::RunHeaderChannelTag,
        "RunHeader.channel_tag",
    )?;
    let flag_248 = cur.u32_fixed("RunHeader.flag_248")?;
    if flag_248 > 1 {
        return Err(cur.err(
            rh_off + 0x248,
            format!("unexpected RunHeader.flag_248 {flag_248}"),
        ));
    }
    cur.fixed_zeros(4, "RunHeader.reserved_24c")?;

    let mut paths = Vec::with_capacity(13);
    for _ in 0..6 {
        paths.push(cur.fixed_utf16_slot(
            RUN_HEADER_PATH_SLOT_BYTES,
            StringRole::RunHeaderPath,
            "RunHeader.path_slot",
        )?);
    }

    let param_e80 = cur.f64("RunHeader.param_e80")?;
    let param_e88 = cur.f64("RunHeader.param_e88")?;
    domain::RUN_HEADER_PARAMETER.check(param_e80, rh_off + 0xE80, "RunHeader.param_e80")?;
    domain::RUN_HEADER_PARAMETER.check(param_e88, rh_off + 0xE88, "RunHeader.param_e88")?;

    for _ in 0..7 {
        paths.push(cur.fixed_utf16_slot(
            RUN_HEADER_PATH_SLOT_BYTES,
            StringRole::RunHeaderPath,
            "RunHeader.path_slot_2",
        )?);
    }

    cur.fixed_zeros(12, "RunHeader.reserved_1cc8")?;
    let last_scan_dup = cur.u32("RunHeader.last_scan_dup")?;
    if last_scan_dup != last_scan {
        return Err(cur.err(
            rh_off + 0x1CD4,
            format!("RunHeader.last_scan_dup {last_scan_dup} does not match last_scan {last_scan}"),
        ));
    }
    let flag_1cd8 = cur.u32_fixed("RunHeader.flag_1cd8")?;
    if flag_1cd8 > 1 {
        return Err(cur.err(
            rh_off + 0x1CD8,
            format!("unexpected RunHeader.flag_1cd8 {flag_1cd8}"),
        ));
    }
    cur.fixed_zeros(12, "RunHeader.reserved_1cdc")?;

    let unk_1ce8 = cur.u32_fixed("RunHeader.unknown_1ce8")?;
    let unk_1cec = cur.u32_fixed("RunHeader.unknown_1cec")?;
    if unk_1ce8 > 16 || unk_1cec > 16 {
        return Err(cur.err(
            rh_off + 0x1CE8,
            format!("unexpected RunHeader pointer table flags ({unk_1ce8}, {unk_1cec})"),
        ));
    }
    if cur.pos != rh_off + RUN_HEADER_SCAN_POINTERS {
        return Err(cur.err(cur.pos, "RunHeader scan pointers are not at their offset"));
    }
    let pointers = ScanPointers::read(&mut cur)?;
    let scan_index_addr = to_usize(pointers.index_addr, rh_off + RUN_HEADER_SCAN_POINTERS)?;
    let data_addr = to_usize(pointers.data_addr, rh_off + RUN_HEADER_SCAN_POINTERS + 8)?;
    let inst_log_addr = to_usize(cur.u64_fixed("RunHeader.inst_log_addr")?, rh_off + 0x1D00)?;
    let error_log_addr = to_usize(cur.u64_fixed("RunHeader.error_log_addr")?, rh_off + 0x1D08)?;
    let tune_unused = cur.u64_fixed("RunHeader.tune_addr_unused")?;
    if tune_unused != 0 {
        return Err(cur.err(
            rh_off + 0x1D10,
            format!("unexpected non-zero RunHeader +0x1D10 pointer 0x{tune_unused:x}"),
        ));
    }
    let trailer_addr = to_usize(cur.u64_fixed("RunHeader.trailer_addr")?, rh_off + 0x1D18)?;
    let scan_params_addr = to_usize(
        cur.u64_fixed("RunHeader.scan_params_addr")?,
        rh_off + 0x1D20,
    )?;
    let rh_kind = cur.u32_fixed("RunHeader.controller_kind")?;
    let rh_num = cur.u32_fixed("RunHeader.controller_number")?;
    let self_addr = to_usize(cur.u64_fixed("RunHeader.self_addr")?, rh_off + 0x1D30)?;
    if rh_kind != kind || rh_num != number || self_addr != rh_off {
        return Err(cur.err(
            rh_off + 0x1D28,
            format!(
                "RunHeader identity mismatch: got kind={rh_kind} num={rh_num} self=0x{self_addr:x}, expected kind={kind} num={number} self=0x{rh_off:x}"
            ),
        ));
    }

    cur.fixed_zeros(RUN_HEADER_LEN - 0x1D38, "RunHeader.reserved_1d38")?;
    debug_assert_eq!(cur.pos, rh_end);

    if inst_log_addr < rh_end || inst_log_addr > data.len() {
        return Err(InstrumentError::InvalidThermo(format!(
            "byte {rh_end}: invalid inst_log_addr 0x{inst_log_addr:x}"
        )));
    }
    let mut cur = Cursor::new(data, rh_end, inst_log_addr, state);
    let inst_unk = cur.u32_fixed("InstID.unknown")?;
    let inst_kind = cur.u32_fixed("InstID.kind")?;
    let inst_flags = cur.u32_fixed("InstID.flags")?;
    if inst_unk > 16 || inst_kind > 16 || inst_flags > 16 {
        return Err(cur.err(
            rh_end,
            format!("unexpected InstID header ({inst_unk}, {inst_kind}, {inst_flags})"),
        ));
    }
    let inst_id = [
        cur.pascal_utf16(StringRole::InstIdName, "InstID.name")?,
        cur.pascal_utf16(StringRole::InstIdVendor, "InstID.model")?,
        cur.pascal_utf16(StringRole::InstIdVendor, "InstID.serial")?,
        cur.pascal_utf16(StringRole::InstIdVendor, "InstID.sw_version")?,
        cur.pascal_utf16(StringRole::InstIdVendor, "InstID.hw_version")?,
        cur.pascal_utf16(StringRole::InstIdVendor, "InstID.units1")?,
        cur.pascal_utf16(StringRole::InstIdVendor, "InstID.units2")?,
        cur.pascal_utf16(StringRole::InstIdVendor, "InstID.y_axis_label")?,
    ];

    if kind != 0 {
        let pre_gdh = parse_generic_data_header(&mut cur, "Aux.PreStatusGDH")?;
        if !pre_gdh.is_empty() {
            return Err(cur.err(
                cur.pos,
                format!(
                    "unexpected non-empty pre-status GenericDataHeader ({} fields)",
                    pre_gdh.len()
                ),
            ));
        }
    }
    let status_gdh = parse_generic_data_header(&mut cur, "StatusLogGDH")?;
    if cur.pos != inst_log_addr {
        return Err(cur.err(
            cur.pos,
            format!(
                "StatusLogGDH ended at 0x{:x}, expected inst_log_addr 0x{inst_log_addr:x}",
                cur.pos
            ),
        ));
    }

    if error_log_addr < inst_log_addr || error_log_addr > data.len() {
        return Err(InstrumentError::InvalidThermo(format!(
            "byte {inst_log_addr}: invalid error_log_addr 0x{error_log_addr:x}"
        )));
    }
    let mut cur = Cursor::new(data, inst_log_addr, error_log_addr, state);
    let mut status_log = Vec::with_capacity(inst_log_count.min(1 << 16) as usize);
    for _ in 0..inst_log_count {
        let rt_at = cur.pos;
        let rt = cur.f32("InstLog.rt")?;
        domain::MINUTES.check(f64::from(rt), rt_at, "InstLog.rt")?;
        status_log.push((rt, parse_generic_record(&mut cur, &status_gdh, true)?));
    }
    if cur.pos != error_log_addr {
        return Err(cur.err(
            cur.pos,
            format!(
                "InstLog ended at 0x{:x}, expected error_log_addr 0x{error_log_addr:x}",
                cur.pos
            ),
        ));
    }

    if scan_index_addr < error_log_addr || scan_index_addr > data.len() {
        return Err(InstrumentError::InvalidThermo(format!(
            "byte {error_log_addr}: invalid scan_index_addr 0x{scan_index_addr:x}"
        )));
    }
    let mut cur = Cursor::new(data, error_log_addr, scan_index_addr, state);
    let err_hdr = cur.u32_fixed("ErrorLog.header")?;
    if err_hdr != 0 {
        return Err(cur.err(
            error_log_addr,
            format!("unexpected non-zero ErrorLog header {err_hdr}"),
        ));
    }
    let mut error_log = Vec::with_capacity(error_log_count.min(1 << 16) as usize);
    for _ in 0..error_log_count {
        let rt_at = cur.pos;
        let rt = cur.f32("ErrorLog.rt")?;
        domain::MINUTES.check(f64::from(rt), rt_at, "ErrorLog.rt")?;
        error_log.push((
            rt,
            cur.pascal_utf16(StringRole::ErrorLogMessage, "ErrorLog.message")?,
        ));
    }

    let scan_count = scan_count(first_scan, last_scan);

    if kind == 5 {
        if scan_count != 0 {
            return Err(cur.err(
                rh_off + 8,
                format!("auxiliary controller kind=5 has unexpected scan_count {scan_count}"),
            ));
        }
        if cur.pos != scan_index_addr {
            return Err(cur.err(
                cur.pos,
                format!(
                    "auxiliary ErrorLog ended at 0x{:x}, expected scan_index_addr 0x{scan_index_addr:x}",
                    cur.pos
                ),
            ));
        }
        if trailer_addr != 0 || scan_params_addr != 0 {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {rh_off}: auxiliary controller has non-zero trailer/scan_params pointers"
            )));
        }
        if data_addr + 4 != rh_off {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {data_addr}: auxiliary controller data_addr 0x{data_addr:x} does not precede RunHeader 0x{rh_off:x} by 4 bytes"
            )));
        }
        let mut dcur = Cursor::new(data, data_addr, rh_off, state);
        dcur.fixed_zeros(4, "Aux.empty_data_sentinel")?;

        return Ok(ParsedController {
            kind,
            number,
            run_header_offset: rh_off,
            first_scan,
            last_scan,
            scan_count,
            inst_log_count,
            error_log_count,
            minutes: (start_time, end_time),
            low_mz,
            high_mz,
            max_ion_current,
            scan_index_offset: scan_index_addr,
            data_offset: data_addr,
            scans: Vec::new(),
            channel_tag,
            run_header_paths: paths,
            timing: (param_e80, param_e88),
            inst_id_words: [inst_unk, inst_kind, inst_flags],
            inst_id,
            status_fields: status_gdh,
            status_log,
            error_log,
            events: Vec::new(),
            trailer_fields: Vec::new(),
            tune_fields: Vec::new(),
            tune_records: Vec::new(),
            scan_records: Vec::new(),
            scan_params: Vec::new(),
        });
    }

    let n_segments = cur.u32_fixed("ScanEvents.segment_count")? as usize;
    if n_segments > 1024 {
        return Err(cur.err(
            cur.pos - 4,
            format!("unreasonable segment_count {n_segments}"),
        ));
    }
    let mut total_scan_events: u32 = 0;
    let mut events = Vec::new();
    for segment in 0..n_segments {
        let n_events = cur.u32_fixed("ScanEvents.event_count")? as usize;
        if n_events > 1024 {
            return Err(cur.err(cur.pos - 4, format!("unreasonable event_count {n_events}")));
        }
        total_scan_events = total_scan_events.saturating_add(n_events as u32);
        for _ in 0..n_events {
            let pre_at = cur.pos;
            let preamble = cur.fixed(136, "ScanEvent.preamble")?;
            for &word_idx in &SCAN_EVENT_ZERO_WORDS {
                let off = 4 * word_idx;
                if preamble[off..off + 4] != [0, 0, 0, 0] {
                    return Err(cur.err(
                        pre_at + off,
                        format!("non-zero reserved word {word_idx} in ScanEvent preamble"),
                    ));
                }
            }
            if let Some((bi, &byte)) = preamble
                .iter()
                .enumerate()
                .find(|&(_, &b)| b > 0x10 && b != 0xFF)
            {
                return Err(cur.err(
                    pre_at + bi,
                    format!("unexpected byte 0x{byte:02x} in ScanEvent preamble"),
                ));
            }
            let preamble = preamble.to_vec();
            let n_reactions = cur.u32_fixed("ScanEvent.reaction_count")? as usize;
            if n_reactions > 16 {
                return Err(cur.err(
                    cur.pos - 4,
                    format!("unreasonable ScanEvent.reaction_count {n_reactions}"),
                ));
            }
            let mut reactions = Vec::with_capacity(n_reactions);
            for _ in 0..n_reactions {
                let r_at = cur.pos;
                let precursor_mass = cur.f64("ScanEvent.Reaction.precursor_mass")?;
                let isolation_width = cur.f64("ScanEvent.Reaction.isolation_width")?;
                let collision_energy = cur.f64("ScanEvent.Reaction.collision_energy")?;
                let ce_valid = cur.u32_fixed("ScanEvent.Reaction.collision_energy_valid")?;
                domain::MZ.check(precursor_mass, r_at, "ScanEvent.Reaction.precursor_mass")?;
                domain::ISOLATION_WIDTH.check(
                    isolation_width,
                    r_at + 8,
                    "ScanEvent.Reaction.isolation_width",
                )?;
                domain::COLLISION_ENERGY.check(
                    collision_energy,
                    r_at + 16,
                    "ScanEvent.Reaction.collision_energy",
                )?;
                if ce_valid > 1 {
                    return Err(cur.err(
                        r_at + 24,
                        format!("invalid ScanEvent.Reaction.collision_energy_valid {ce_valid}"),
                    ));
                }
                cur.fixed_zeros(28, "ScanEvent.Reaction.reserved")?;
                reactions.push(ParsedReaction {
                    precursor_mz: precursor_mass,
                    isolation_width,
                    collision_energy,
                    collision_energy_valid: ce_valid == 1,
                });
            }
            let n_mass_ranges = cur.u32_fixed("ScanEvent.mass_range_count")? as usize;
            if n_mass_ranges > 1024 {
                return Err(cur.err(
                    cur.pos - 4,
                    format!("unreasonable mass_range_count {n_mass_ranges}"),
                ));
            }
            let mut mass_ranges = Vec::with_capacity(n_mass_ranges);
            for _ in 0..n_mass_ranges {
                let lo_at = cur.pos;
                let lo = cur.f64("ScanEvent.mass_range.low")?;
                let hi = cur.f64("ScanEvent.mass_range.high")?;
                domain::MZ.check(lo, lo_at, "ScanEvent.mass_range.low")?;
                domain::MZ.check(hi, lo_at + 8, "ScanEvent.mass_range.high")?;
                if lo > hi {
                    return Err(cur.err(lo_at, "inverted ScanEvent mass range"));
                }
                mass_ranges.push((lo, hi));
            }
            cur.fixed_zeros(12, "ScanEvent.post_mass_ranges_reserved")?;
            let name = cur.pascal_utf16(StringRole::ScanEventName, "ScanEvent.name")?;
            events.push(ParsedScanEvent {
                segment: segment as u32,
                preamble_at: pre_at,
                preamble,
                reactions,
                mass_ranges,
                name,
            });
        }
    }

    let trailer_gdh = parse_generic_data_header(&mut cur, "TrailerGDH")?;
    let tune_gdh = parse_generic_data_header(&mut cur, "TuneGDH")?;
    let tune_row_size = generic_row_size(&tune_gdh)?;
    let mut tune_records = Vec::new();
    if tune_row_size == 0 {
        if cur.pos != scan_index_addr {
            return Err(cur.err(
                cur.pos,
                format!(
                    "zero-size TuneGDH has {} trailing bytes before scan_index_addr",
                    scan_index_addr - cur.pos
                ),
            ));
        }
    } else {
        let rem = scan_index_addr - cur.pos;
        if !rem.is_multiple_of(tune_row_size) {
            return Err(cur.err(
                cur.pos,
                format!("TuneRecords region ({rem} bytes) is not a multiple of TuneGDH row size ({tune_row_size})"),
            ));
        }
        let n_tune = rem / tune_row_size;
        for _ in 0..n_tune {
            tune_records.push(parse_generic_record(&mut cur, &tune_gdh, false)?);
        }
    }
    debug_assert_eq!(cur.pos, scan_index_addr);

    let scan_count_usize = scan_count as usize;
    let index_bytes = scan_count_usize
        .checked_mul(SCAN_ENTRY_LEN)
        .ok_or_else(|| {
            InstrumentError::InvalidThermo("scan index byte size overflow".to_owned())
        })?;
    let index_end = scan_index_addr
        .checked_add(index_bytes)
        .filter(|&e| e <= data.len())
        .ok_or_else(|| {
            InstrumentError::InvalidThermo(format!(
                "byte {scan_index_addr}: ScanIndex ({index_bytes} bytes) runs past EOF ({})",
                data.len()
            ))
        })?;
    if trailer_addr != index_end {
        return Err(InstrumentError::InvalidThermo(format!(
            "byte {index_end}: ScanIndex ended at 0x{index_end:x}, expected trailer_addr 0x{trailer_addr:x}"
        )));
    }

    let mut cur = Cursor::new(data, scan_index_addr, index_end, state);
    let mut scan_entries = Vec::with_capacity(scan_count_usize);
    for scan_idx in 0..scan_count_usize {
        let entry_at = cur.pos;
        let entry = IndexEntry::read(&mut cur)?;
        let (off32, idx, ev, scan_num, pkt_sz, unk) = (
            entry.offset_32,
            entry.index,
            entry.scan_type,
            entry.scan_number,
            entry.packet_type,
            entry.packet_count,
        );
        let expected_scan_num =
            first_scan.saturating_add(u32::try_from(scan_idx).unwrap_or(u32::MAX));
        if off32 != 0
            || idx != 0
            || ev >= total_scan_events.max(1)
            || scan_num != expected_scan_num
            || pkt_sz > 64
            || unk > 16
        {
            return Err(cur.err(
                entry_at,
                format!("unexpected ScanIndex header fields ({off32}, {idx}, {ev}, {scan_num}, {pkt_sz}, {unk})"),
            ));
        }
        let (rt_min, tic, base_int, base_mz, s_low, s_high) = (
            entry.start_time_min,
            entry.total_ion_current,
            entry.base_peak_intensity,
            entry.base_peak_mz,
            entry.low_mz,
            entry.high_mz,
        );
        domain::MINUTES.check(rt_min, entry_at + 24, "ScanIndex.start_time_min")?;
        domain::SIGNED_ION_CURRENT.check(tic, entry_at + 32, "ScanIndex.total_ion_current")?;
        domain::SIGNED_ION_CURRENT.check(
            base_int,
            entry_at + 40,
            "ScanIndex.base_peak_intensity",
        )?;
        domain::MZ.check(base_mz, entry_at + 48, "ScanIndex.base_peak_mz")?;
        domain::MZ.check(s_low, entry_at + 56, "ScanIndex.low_mz")?;
        domain::MZ.check(s_high, entry_at + 64, "ScanIndex.high_mz")?;
        if s_low > s_high {
            return Err(cur.err(entry_at + 56, "inverted ScanIndex m/z range"));
        }
        let pkt_off = to_usize(entry.packet_offset, entry_at + 72)?;
        let tail = entry.tail;
        if tail != 0 {
            return Err(cur.err(
                entry_at + 80,
                format!("unexpected non-zero ScanIndex.tail 0x{tail:x}"),
            ));
        }
        scan_entries.push((pkt_off, entry));
    }
    debug_assert_eq!(cur.pos, index_end);

    let mut scans = Vec::with_capacity(scan_count_usize);
    let mut scan_records = Vec::with_capacity(scan_count_usize);
    for (pkt_off, entry) in scan_entries {
        let rec_abs = data_addr.checked_add(pkt_off).ok_or_else(|| {
            InstrumentError::InvalidThermo("scan packet offset overflow".to_owned())
        })?;
        let rec_end = rec_abs
            .checked_add(PEAK_RECORD_LEN)
            .filter(|&e| e <= data.len())
            .ok_or_else(|| {
                InstrumentError::InvalidThermo(format!(
                    "byte {rec_abs}: scan PacketHeader runs past EOF ({})",
                    data.len()
                ))
            })?;

        let mut rcur = Cursor::new(data, rec_abs, rec_end, state);
        let header = PacketHeader::read(&mut rcur)?;
        let profile_sz = header.profile_size;
        if profile_sz != 0 {
            return Err(rcur.err(
                rec_abs,
                format!("unsupported non-zero profile_size {profile_sz} in scan PacketHeader"),
            ));
        }
        let (p_low_mz, p_high_mz, p_unk_f64) = (header.low_mz, header.high_mz, header.value_0c);
        domain::MZ.check(f64::from(p_low_mz), rec_abs + 4, "PacketHeader.low_mz")?;
        domain::MZ.check(f64::from(p_high_mz), rec_abs + 8, "PacketHeader.high_mz")?;
        if p_low_mz > p_high_mz {
            return Err(rcur.err(rec_abs + 4, "inverted PacketHeader m/z range"));
        }
        domain::PACKET_VALUE.check(p_unk_f64, rec_abs + 12, "PacketHeader.unknown_0c")?;
        reserved_zeros(
            &header.reserved_18,
            rec_abs + 24,
            "PacketHeader.reserved_18",
        )?;
        let peaks_rel = header.peaks_start as usize;
        let peaks_bytes = header.peaks_bytes as usize;
        reserved_zeros(
            &header.reserved_34,
            rec_abs + 52,
            "PacketHeader.reserved_34",
        )?;

        if !peaks_bytes.is_multiple_of(8) {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {rec_abs}: PacketHeader.peaks_bytes ({peaks_bytes}) is not a multiple of 8"
            )));
        }
        let n_peaks = peaks_bytes / 8;
        let peaks_abs = data_addr.checked_add(peaks_rel).ok_or_else(|| {
            InstrumentError::InvalidThermo("scan peaks offset overflow".to_owned())
        })?;
        let expected_rec = peaks_abs
            .checked_add(peaks_bytes)
            .and_then(|x| x.checked_add(n_peaks))
            .ok_or_else(|| InstrumentError::InvalidThermo("scan peaks end overflow".to_owned()))?;
        if expected_rec != rec_abs {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {peaks_abs}: scan peaks ({peaks_bytes}B) + flags ({n_peaks}B) end at 0x{expected_rec:x}, expected PacketHeader at 0x{rec_abs:x}"
            )));
        }
        let (mut mz, mut intensity) = (Vec::new(), Vec::new());
        if peaks_bytes > 0 {
            let mut pcur = Cursor::new(data, peaks_abs, rec_abs, state);
            let peaks_raw = pcur.numeric_array(peaks_bytes, "ScanData.peaks")?;
            (mz, intensity) = peak_pairs(peaks_raw).ok_or_else(|| {
                InstrumentError::InvalidThermo(format!("byte {peaks_abs}: ragged peak pairs"))
            })?;
            for (k, (&mz, &inten)) in mz.iter().zip(&intensity).enumerate() {
                check_f32_range(
                    mz.abs(),
                    0.1,
                    1e5,
                    true,
                    peaks_abs + 8 * k,
                    "ScanData.peak.mz",
                )?;
                check_f32_range(
                    inten,
                    -1e15,
                    1e15,
                    true,
                    peaks_abs + 8 * k + 4,
                    "ScanData.peak.intensity",
                )?;
            }
            let flags = pcur.numeric_array(n_peaks, "ScanData.peak_flags")?;
            if let Some((fi, &flag)) = flags.iter().enumerate().find(|&(_, &b)| b != 0) {
                return Err(InstrumentError::InvalidThermo(format!(
                    "byte {}: unexpected non-zero ScanData peak flag 0x{flag:02x}",
                    peaks_abs + peaks_bytes + fi
                )));
            }
        }
        scans.push((
            entry.start_time_min,
            entry.total_ion_current,
            peaks_abs,
            peaks_bytes,
        ));
        scan_records.push(ParsedScan {
            scan_type: entry.scan_type,
            scan_number: entry.scan_number,
            packet_type: entry.packet_type,
            packet_count: entry.packet_count,
            start_time_min: entry.start_time_min,
            total_ion_current: entry.total_ion_current,
            base_peak_intensity: entry.base_peak_intensity,
            base_peak_mz: entry.base_peak_mz,
            low_mz: entry.low_mz,
            high_mz: entry.high_mz,
            packet_low_mz: p_low_mz,
            packet_high_mz: p_high_mz,
            packet_value_0c: p_unk_f64,
            mz,
            intensity,
        });
    }

    if scan_params_addr < trailer_addr || scan_params_addr > data.len() {
        return Err(InstrumentError::InvalidThermo(format!(
            "byte {trailer_addr}: invalid scan_params_addr 0x{scan_params_addr:x}"
        )));
    }
    let trailer_len = scan_params_addr - trailer_addr;
    match trailer_len {
        0 => {}
        4 => {
            let mut tcur = Cursor::new(data, trailer_addr, scan_params_addr, state);
            tcur.fixed_zeros(4, "Ms.Trailer.empty_sentinel")?;
        }
        other => {
            return Err(InstrumentError::InvalidThermo(format!(
                "byte {trailer_addr}: unsupported MS Trailer length {other} bytes"
            )));
        }
    }

    let trailer_row_size = generic_row_size(&trailer_gdh)?;
    let scan_params_bytes = scan_count_usize
        .checked_mul(trailer_row_size)
        .and_then(|n| n.checked_add(4))
        .ok_or_else(|| {
            InstrumentError::InvalidThermo("ScanParams byte size overflow".to_owned())
        })?;
    let scan_params_end = scan_params_addr
        .checked_add(scan_params_bytes)
        .filter(|&e| e <= data.len())
        .ok_or_else(|| {
            InstrumentError::InvalidThermo(format!(
                "byte {scan_params_addr}: ScanParams ({scan_params_bytes} bytes) runs past EOF ({})",
                data.len()
            ))
        })?;
    let mut scur = Cursor::new(data, scan_params_addr, scan_params_end, state);
    scur.fixed_zeros(4, "ScanParams.header")?;
    let mut scan_params = Vec::with_capacity(scan_count_usize);
    for _ in 0..scan_count_usize {
        scan_params.push(parse_generic_record(&mut scur, &trailer_gdh, false)?);
    }

    Ok(ParsedController {
        kind,
        number,
        run_header_offset: rh_off,
        first_scan,
        last_scan,
        scan_count,
        inst_log_count,
        error_log_count,
        minutes: (start_time, end_time),
        low_mz,
        high_mz,
        max_ion_current,
        scan_index_offset: scan_index_addr,
        data_offset: data_addr,
        scans,
        channel_tag,
        run_header_paths: paths,
        timing: (param_e80, param_e88),
        inst_id_words: [inst_unk, inst_kind, inst_flags],
        inst_id,
        status_fields: status_gdh,
        status_log,
        error_log,
        events,
        trailer_fields: trailer_gdh,
        tune_fields: tune_gdh,
        tune_records,
        scan_records,
        scan_params,
    })
}

fn parse_generic_data_header(cur: &mut Cursor<'_, '_>, what: &str) -> Result<Vec<GenericField>> {
    let count = cur.u32_fixed(what)? as usize;
    if count > 4096 {
        return Err(cur.err(
            cur.pos - 4,
            format!("unreasonable {what} field count {count}"),
        ));
    }
    let mut descs = Vec::with_capacity(count);
    for _ in 0..count {
        let dtype_at = cur.pos;
        let dtype = cur.u32_fixed("GenericDataDescriptor.type")?;
        if dtype > 13 {
            return Err(cur.err(
                dtype_at,
                format!("unsupported GenericDataDescriptor type {dtype} in {what}"),
            ));
        }
        let length_at = cur.pos;
        let length_u32 = cur.u32_fixed("GenericDataDescriptor.length")?;
        let length_ok = match dtype {
            0 => length_u32 == 0,
            1..=9 | 11 => length_u32 <= 1,
            10 => (length_u32 >> 16) <= 1 && (length_u32 & 0xFFFF) <= 8,
            12 | 13 => length_u32 <= MAX_GDH_STRING_LENGTH,
            _ => false,
        };
        if !length_ok {
            return Err(cur.err(
                length_at,
                format!("out-of-range GenericDataDescriptor.length {length_u32} for type {dtype} in {what}"),
            ));
        }
        let length = length_u32 as usize;
        let label = cur.pascal_utf16(
            StringRole::GenericHeaderLabel,
            "GenericDataDescriptor.label",
        )?;
        descs.push(GenericField {
            dtype,
            length,
            label,
        });
    }
    Ok(descs)
}

fn generic_row_size(descs: &[GenericField]) -> Result<usize> {
    let mut total = 0usize;
    for d in descs {
        let add = match d.dtype {
            0 => 0,
            1..=5 => 1,
            6 | 7 => 2,
            8..=10 => 4,
            11 => 8,
            12 => d.length,
            13 => d.length.checked_mul(2).ok_or_else(|| {
                InstrumentError::InvalidThermo("GDH UTF-16 length overflow".to_owned())
            })?,
            other => {
                return Err(InstrumentError::InvalidThermo(format!(
                    "unsupported GenericDataDescriptor type {other}"
                )));
            }
        };
        total = total
            .checked_add(add)
            .ok_or_else(|| InstrumentError::InvalidThermo("GDH row size overflow".to_owned()))?;
    }
    Ok(total)
}

fn parse_generic_record(
    cur: &mut Cursor<'_, '_>,
    descs: &[GenericField],
    is_status_log: bool,
) -> Result<Vec<GenericValue>> {
    let mut property_name = String::new();
    let mut values = Vec::with_capacity(descs.len());
    for d in descs {
        let value = match d.dtype {
            0 => GenericValue::Heading,
            1..=3 => {
                let at = cur.pos;
                let b = cur.u8_fixed("GenericRecord.flag")?;
                if b > 1 {
                    return Err(cur.err(at, format!("invalid GenericRecord boolean flag {b}")));
                }
                GenericValue::Flag(b == 1)
            }
            4 => GenericValue::Integer(i64::from(cur.u8("GenericRecord.byte")?.cast_signed())),
            5 => GenericValue::Integer(i64::from(cur.u8("GenericRecord.byte")?)),
            6 => GenericValue::Integer(i64::from(cur.i16("GenericRecord.i16")?)),
            7 => {
                let at = cur.pos;
                let v = cur.u16("GenericRecord.u16")?;
                if v > 4096 {
                    return Err(cur.err(at, format!("out-of-range GenericRecord u16 {v}")));
                }
                GenericValue::Integer(i64::from(v))
            }
            8 => GenericValue::Integer(i64::from(cur.i32("GenericRecord.i32")?)),
            9 => GenericValue::Integer(i64::from(cur.u32("GenericRecord.u32")?)),
            10 => {
                let at = cur.pos;
                let v = cur.f32("GenericRecord.f32")?;
                if v != 0.0 && (!v.is_finite() || v.abs() < 1e-8 || v.abs() > 1e9) {
                    return Err(cur.err(at, format!("out-of-range GenericRecord f32 {v}")));
                }
                GenericValue::Float(f64::from(v))
            }
            11 => {
                let at = cur.pos;
                let v = cur.f64("GenericRecord.f64")?;
                if v != 0.0 && (!v.is_finite() || v.abs() < 1e-12 || v.abs() > 1e12) {
                    return Err(cur.err(at, format!("out-of-range GenericRecord f64 {v}")));
                }
                GenericValue::Float(v)
            }
            12 => {
                let role = generic_string_role(&d.label, &property_name, is_status_log);
                let val = cur.fixed_ascii_slot(d.length, role, "GenericRecord.ascii")?;
                if is_status_log && d.label == "Property name" {
                    property_name.clone_from(&val);
                }
                GenericValue::Text(role, val)
            }
            13 => {
                let byte_len = d
                    .length
                    .checked_mul(2)
                    .ok_or_else(|| cur.err(cur.pos, "GenericRecord UTF-16 length overflow"))?;
                let role = generic_string_role(&d.label, &property_name, is_status_log);
                let val = cur.fixed_utf16_slot(byte_len, role, "GenericRecord.utf16")?;
                if is_status_log && d.label == "Property name" {
                    property_name.clone_from(&val);
                }
                GenericValue::Text(role, val)
            }
            other => {
                return Err(cur.err(
                    cur.pos,
                    format!("unsupported GenericDataDescriptor type {other}"),
                ));
            }
        };
        values.push(value);
    }
    Ok(values)
}

fn generic_string_role(label: &str, property_name: &str, is_status_log: bool) -> StringRole {
    if !is_status_log {
        return StringRole::StatusLogValue;
    }
    match label {
        "User" => StringRole::StatusLogUser,
        "Message" | "Text" => StringRole::StatusLogAuditText,
        "Property value" => match property_name {
            "UserName" | "UserFullName" | "UserId" | "UserRoleId" | "UserRoleName"
            | "LastOperator" => StringRole::StatusLogUser,
            "ComputerName" | "HomeDirectory" | "Comment" | "Description" | "URL" | "LocalURL" => {
                StringRole::StatusLogAuditText
            }
            _ => StringRole::StatusLogValue,
        },
        _ => StringRole::StatusLogValue,
    }
}

fn to_usize(v: u64, at: usize) -> Result<usize> {
    usize::try_from(v).map_err(|_| {
        InstrumentError::InvalidThermo(format!("byte {at}: 64-bit offset 0x{v:x} overflows usize"))
    })
}

/// Prefix metadata parsed from the leading sections of a Thermo `.raw` file (`FileHeader`,
/// `SeqRow`, `AutoSamplerInfo`, `RawFileInfo`, and optional MS `RunHeader`/`InstID` when present
/// in the buffer) so ranged-read callers share the exact same parser without duplicating code.
pub(crate) struct RunPrefix {
    pub first_ticks: u64,
    pub second_ticks: u64,
    pub logins: Vec<String>,
    pub row: ParsedSeqRow,
    pub ms_header_offset: Option<u64>,
    pub scans: u32,
    pub minutes: Option<(f64, f64)>,
    pub inst_name: Option<String>,
    pub inst_model: Option<String>,
}

/// Parses the prefix of a Thermo `.raw` buffer using the shared v66 section parsers.
pub(crate) fn parse_run_prefix(data: &[u8]) -> Result<RunPrefix> {
    let mut state = ParseState::default();
    let mut cur = Cursor::new(data, 0, data.len(), &mut state);
    let header = parse_file_header(&mut cur, FILE_TYPE_RAW)?;
    let row = parse_seq_row(&mut cur)?;
    let _as_text = parse_autosampler_info(&mut cur)?;
    let rfi = parse_raw_file_info(&mut cur)?;
    let ms_off = rfi
        .controllers
        .iter()
        .find(|&&(k, _, _)| k == 0)
        .map(|&(_, _, off)| off);

    let mut scans = 0u32;
    let mut minutes = None;
    let mut inst_name = None;
    let mut inst_model = None;

    if let Some(rh_off) = ms_off {
        if rh_off
            .checked_add(0x58)
            .is_some_and(|end| end <= data.len())
        {
            let mut info_state = ParseState::default();
            let info = SampleInfo::read(&mut Cursor::new(
                data,
                rh_off,
                rh_off + 0x58,
                &mut info_state,
            ))?;
            scans = info.bounds.count();
            minutes = Some((info.start_time, info.end_time));
        }
        if let Some(inst_start) = rh_off.checked_add(RUN_HEADER_LEN + 12)
            && inst_start < data.len()
        {
            let mut id_state = ParseState::default();
            let mut id_cur = Cursor::new(data, inst_start, data.len(), &mut id_state);
            if let Ok(name) = id_cur.pascal_utf16(StringRole::InstIdName, "InstID.name")
                && let Ok(model) = id_cur.pascal_utf16(StringRole::InstIdVendor, "InstID.model")
            {
                inst_name = Some(name);
                inst_model = Some(model);
            }
        }
    }

    Ok(RunPrefix {
        first_ticks: header.first_ticks,
        second_ticks: header.second_ticks,
        logins: header.logins,
        row,
        ms_header_offset: ms_off.map(|o| o as u64),
        scans,
        minutes,
        inst_name,
        inst_model,
    })
}

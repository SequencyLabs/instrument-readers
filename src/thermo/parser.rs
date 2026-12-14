use crate::error::Result;
use crate::thermo::cursor::{Cursor, ParseState};
use crate::thermo::types::{
    ControllerKind, FILE_HEADER_LEN, FILE_TYPE_RAW, FILE_TYPE_SLD, MAGIC, ParsedFileHeader,
    ParsedInjectionData, ParsedRaw, ParsedSeqRow, ParsedSld, ParsedThermo, RAW_FILE_INFO_FIXED_LEN,
    RUN_HEADER_LEN, SEQ_ROW_MID_WORD_BEFORE_STRING, SEQ_ROW_MIN_LEN, SEQ_ROW_STRING_COUNT,
    SampleInfo, VERSION,
};
use crate::thermo::{err, unsupported};

mod controller;
mod generic;
mod method;

use self::controller::parse_controller;
use self::method::parse_method_file;

const MAX_CONTROLLERS: usize = 64;
const LOGIN_SLOT_BYTES: usize = 50;
const FILE_HEADER_TAG_BYTES: usize = 1028;
const SLD_COLUMN_COUNT: usize = 21;
const RAW_FILE_INFO_CONTROLLER_COUNT_AT: usize = 0x1C;

pub(crate) fn parse_document(data: &[u8]) -> Result<ParsedThermo> {
    if data.len() < 0x28 || !data.starts_with(MAGIC) {
        return Err(err(0, "not a Thermo Finnigan file"));
    }
    let file_type = u16::from_le_bytes([data[0x22], data[0x23]]);
    match file_type {
        FILE_TYPE_RAW => parse_raw_document(data).map(|raw| ParsedThermo::Raw(Box::new(raw))),
        FILE_TYPE_SLD => parse_sld_document(data).map(|sld| ParsedThermo::Sld(Box::new(sld))),
        other => Err(unsupported(
            0x22,
            format!(
                "Finnigan file_type 0x{other:04x} (expected 0x{FILE_TYPE_RAW:04x} for .raw or 0x{FILE_TYPE_SLD:04x} for .sld)"
            ),
        )),
    }
}

pub(crate) fn parse_raw_document(data: &[u8]) -> Result<ParsedRaw> {
    let mut state = ParseState::default();
    let mut cur = Cursor::new(data, 0, data.len(), &mut state);
    let RawPrefix { header, row, info } = parse_raw_prefix(&mut cur)?;
    if info.method_file_present {
        parse_method_file(&mut cur)?;
    }
    let controllers = info
        .controllers
        .iter()
        .map(|slot| parse_controller(data, slot, &mut state))
        .collect::<Result<Vec<_>>>()?;
    Ok(ParsedRaw {
        header,
        row,
        controllers,
        persons: state.persons,
    })
}

pub(crate) fn parse_sld_document(data: &[u8]) -> Result<ParsedSld> {
    let mut state = ParseState::default();
    let mut cur = Cursor::new(data, 0, data.len(), &mut state);

    let header = parse_file_header(&mut cur, FILE_TYPE_SLD)?;
    cur.skip(4, "SequencePreamble.mode")?;
    let sld_version = cur.u32("SequencePreamble.version")?;
    if !matches!(sld_version, 2 | 4) {
        return Err(unsupported(
            FILE_HEADER_LEN + 4,
            format!(".sld sequence version {sld_version} (expected 2 or 4)"),
        ));
    }
    cur.skip(8 + 4 * SLD_COLUMN_COUNT, "SequencePreamble.columns")?;
    for _ in 0..5 {
        cur.skip_pascal("Sld.user_label_heading")?;
    }
    cur.skip(64, "Sld.pre_rows_reserved")?;
    let row_count = cur.u32("Sld.row_count")? as usize;
    if row_count > cur.rem() / SEQ_ROW_MIN_LEN {
        return Err(err(
            cur.pos,
            format!(
                "Sld.row_count {row_count} exceeds remaining {} bytes",
                cur.rem()
            ),
        ));
    }
    let rows = (0..row_count)
        .map(|_| parse_seq_row(&mut cur))
        .collect::<Result<Vec<_>>>()?;
    Ok(ParsedSld {
        header,
        rows,
        persons: state.persons,
    })
}

fn parse_file_header(
    cur: &mut Cursor<'_, '_>,
    expected_file_type: u16,
) -> Result<ParsedFileHeader> {
    let base = cur.pos;
    if cur.rem() < MAGIC.len() || &cur.data[base..base + MAGIC.len()] != MAGIC {
        return Err(err(base, "not a Thermo Finnigan file"));
    }
    cur.skip(MAGIC.len() + 16, "FileHeader.magic")?;
    let file_type = cur.u16("FileHeader.file_type")?;
    if file_type != expected_file_type {
        return Err(err(
            base + 0x22,
            format!(
                "unexpected Finnigan file_type 0x{file_type:04x}, expected 0x{expected_file_type:04x}"
            ),
        ));
    }
    let version = cur.u32("FileHeader.version")?;
    if version != VERSION {
        return Err(unsupported(
            base + 0x24,
            format!("Finnigan file version {version}, not {VERSION}"),
        ));
    }

    let first_ticks = cur.u64("FileHeader.audit1.time")?;
    let mut logins = vec![
        cur.login(LOGIN_SLOT_BYTES, "FileHeader.audit1.tag1")?,
        cur.login(LOGIN_SLOT_BYTES, "FileHeader.audit1.tag2")?,
    ];
    cur.skip(4, "FileHeader.audit1.value")?;
    let second_ticks = cur.u64("FileHeader.audit2.time")?;
    logins.push(cur.login(LOGIN_SLOT_BYTES, "FileHeader.audit2.tag1")?);
    logins.push(cur.login(LOGIN_SLOT_BYTES, "FileHeader.audit2.tag2")?);
    cur.skip(4 + 64 + FILE_HEADER_TAG_BYTES, "FileHeader.tag")?;

    debug_assert_eq!(cur.pos - base, FILE_HEADER_LEN);
    Ok(ParsedFileHeader {
        version,
        audit_first_ticks: first_ticks,
        audit_second_ticks: second_ticks,
        audit_logins: logins,
    })
}

fn parse_seq_row(cur: &mut Cursor<'_, '_>) -> Result<ParsedSeqRow> {
    cur.skip(4, "InjectionData.unknown1")?;
    let row_number = cur.u32("InjectionData.row_number")?;
    cur.skip(16, "InjectionData.vial")?;
    let injection = ParsedInjectionData {
        row_number,
        injection_volume: cur.f64("InjectionData.injection_volume")?,
        sample_weight: cur.f64("InjectionData.sample_weight")?,
        sample_volume: cur.f64("InjectionData.sample_volume")?,
        istd_amount: cur.f64("InjectionData.istd_amount")?,
        dilution_factor: cur.f64("InjectionData.dilution_factor")?,
    };
    let mut row = ParsedSeqRow {
        injection,
        sample_name: String::new(),
        sample_id: String::new(),
        instrument_method: String::new(),
        data_file: String::new(),
        vial: String::new(),
    };
    for i in 0..SEQ_ROW_STRING_COUNT {
        if i == SEQ_ROW_MID_WORD_BEFORE_STRING {
            cur.skip(4, "SeqRow.mid_u32")?;
        }
        let read = match i {
            1 => &mut row.sample_name,
            2 => &mut row.sample_id,
            9 => &mut row.instrument_method,
            11 => &mut row.data_file,
            13 => &mut row.vial,
            _ => {
                cur.skip_pascal("SeqRow.string")?;
                continue;
            }
        };
        *read = cur.pascal_utf16("SeqRow.string")?;
    }
    Ok(row)
}

struct RawPrefix {
    header: ParsedFileHeader,
    row: ParsedSeqRow,
    info: ParsedRawFileInfo,
}

fn parse_raw_prefix(cur: &mut Cursor<'_, '_>) -> Result<RawPrefix> {
    let header = parse_file_header(cur, FILE_TYPE_RAW)?;
    let row = parse_seq_row(cur)?;
    cur.skip(24, "AutoSamplerInfo.header")?;
    cur.skip_pascal("AutoSamplerInfo.text")?;
    Ok(RawPrefix {
        header,
        row,
        info: parse_raw_file_info(cur)?,
    })
}

struct ControllerSlot {
    kind: u32,
    number: u32,
    run_header_offset: usize,
}

struct ParsedRawFileInfo {
    method_file_present: bool,
    controllers: Vec<ControllerSlot>,
}

fn parse_raw_file_info(cur: &mut Cursor<'_, '_>) -> Result<ParsedRawFileInfo> {
    let base = cur.pos;
    let method_file_present = cur.u32("RawFileInfo.method_file_present")?;
    if method_file_present > 1 {
        return Err(err(
            base,
            format!("unexpected RawFileInfo.method_file_present {method_file_present}"),
        ));
    }
    cur.skip(
        RAW_FILE_INFO_CONTROLLER_COUNT_AT - 4,
        "RawFileInfo.creation_time",
    )?;
    let n_controllers = cur.u32("RawFileInfo.controller_count")? as usize;
    if n_controllers > MAX_CONTROLLERS {
        return Err(err(
            base + RAW_FILE_INFO_CONTROLLER_COUNT_AT,
            format!("invalid RawFileInfo controller count {n_controllers}"),
        ));
    }
    cur.skip(0x330 - 0x20, "RawFileInfo.reserved_20")?;
    let mut controllers = Vec::with_capacity(n_controllers);
    for i in 0..MAX_CONTROLLERS {
        let slot_at = cur.pos;
        if i < n_controllers {
            let kind = cur.u32("RawFileInfo.controller.kind")?;
            let number = cur.u32("RawFileInfo.controller.number")?;
            let addr_u64 = cur.u64("RawFileInfo.controller.run_header_addr")?;
            let addr = usize::try_from(addr_u64)
                .map_err(|_| err(slot_at + 8, "controller run_header_addr overflows usize"))?;
            controllers.push(ControllerSlot {
                kind,
                number,
                run_header_offset: addr,
            });
        } else {
            cur.skip(16, "RawFileInfo.unused_controller_slot")?;
        }
    }
    cur.skip(16, "RawFileInfo.reserved_730")?;
    debug_assert_eq!(cur.pos - base, RAW_FILE_INFO_FIXED_LEN);
    for _ in 0..6 {
        cur.skip_pascal("RawFileInfo.user_label_or_host")?;
    }
    Ok(ParsedRawFileInfo {
        method_file_present: method_file_present == 1,
        controllers,
    })
}

pub(crate) struct RunPrefix {
    pub first_ticks: u64,
    pub second_ticks: u64,
    pub logins: Vec<String>,
    pub row: ParsedSeqRow,
    pub ms_header_offset: Option<u64>,
    pub scans: u32,
    pub minutes: Option<(f64, f64)>,
    pub inst_id: Option<(String, String)>,
}

pub(crate) fn parse_run_prefix(data: &[u8]) -> Result<RunPrefix> {
    let mut state = ParseState::default();
    let RawPrefix { header, row, info } =
        parse_raw_prefix(&mut Cursor::new(data, 0, data.len(), &mut state))?;
    let ms_off = info
        .controllers
        .iter()
        .find(|slot| slot.kind == ControllerKind::MassSpectrometer.wire())
        .map(|slot| slot.run_header_offset);

    let mut scans = 0u32;
    let mut minutes = None;
    let mut inst_id = None;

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
            if let Ok(name) = id_cur.pascal_utf16("InstID.name")
                && let Ok(model) = id_cur.pascal_utf16("InstID.model")
            {
                inst_id = Some((name, model));
            }
        }
    }

    Ok(RunPrefix {
        first_ticks: header.audit_first_ticks,
        second_ticks: header.audit_second_ticks,
        logins: header.audit_logins,
        row,
        ms_header_offset: ms_off.map(|o| o as u64),
        scans,
        minutes,
        inst_id,
    })
}

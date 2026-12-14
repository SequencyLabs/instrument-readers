use super::ControllerSlot;
use super::generic::{check_records_fit, locate_persons_in_record, parse_generic_data_header};
use crate::error::Result;
use crate::thermo::cursor::{Cursor, ParseState};
use crate::thermo::types::{
    ControllerKind, IndexEntry, PEAK_RECORD_LEN, PacketHeader, ParsedController, ParsedMs,
    ParsedScan, RUN_HEADER_LEN, RUN_HEADER_SCAN_POINTERS, SCAN_ENTRY_LEN, SampleInfo, ScanPointers,
    peak_pairs, scan_count,
};
use crate::thermo::{err, overflow, unsupported, within};

fn region_end(start: usize, addr: usize, data: &[u8], what: &'static str) -> Result<usize> {
    if addr < start || addr > data.len() {
        return Err(err(start, format!("invalid {what} 0x{addr:x}")));
    }
    Ok(addr)
}

struct RunHeader {
    end: usize,
    info: SampleInfo,
    scan_index_addr: usize,
    data_addr: usize,
    inst_log_addr: usize,
    error_log_addr: usize,
}

pub(super) fn parse_controller(
    data: &[u8],
    slot: &ControllerSlot,
    state: &mut ParseState,
) -> Result<ParsedController> {
    let &ControllerSlot {
        kind,
        number,
        run_header_offset: rh_off,
    } = slot;
    let kind = ControllerKind::from_wire(kind).ok_or_else(|| {
        unsupported(
            rh_off,
            format!("controller kind {kind} (expected 0 for MS or 5 for auxiliary)"),
        )
    })?;
    let rh = parse_run_header(data, kind, number, rh_off, state)?;

    let inst_log_addr = region_end(rh.end, rh.inst_log_addr, data, "inst_log_addr")?;
    let mut cur = Cursor::new(data, rh.end, inst_log_addr, state);
    let inst_id = parse_inst_id(&mut cur)?;
    if kind == ControllerKind::Auxiliary {
        parse_generic_data_header(&mut cur, "Aux.PreStatusGDH")?;
    }
    let status_fields = parse_generic_data_header(&mut cur, "StatusLogGDH")?;
    expect_end(&cur, "StatusLogGDH", "inst_log_addr")?;

    let error_log_addr = region_end(inst_log_addr, rh.error_log_addr, data, "error_log_addr")?;
    let mut cur = Cursor::new(data, inst_log_addr, error_log_addr, state);
    let records = rh.info.inst_log_len as usize;
    check_records_fit(&cur, records, &status_fields, "InstLog")?;
    for _ in 0..records {
        cur.skip(4, "InstLog.rt")?;
        locate_persons_in_record(&mut cur, &status_fields)?;
    }
    expect_end(&cur, "InstLog", "error_log_addr")?;

    let ms = match kind {
        ControllerKind::Auxiliary => None,
        ControllerKind::MassSpectrometer => Some(ParsedMs {
            scans: parse_scans(data, &rh, state)?,
        }),
    };
    let SampleInfo {
        bounds,
        max_ion_current,
        low_mz,
        high_mz,
        start_time,
        end_time,
        ..
    } = rh.info;
    Ok(ParsedController {
        number,
        run_header_offset: rh_off,
        first_scan: bounds.first,
        last_scan: bounds.last,
        minutes: (start_time, end_time),
        low_mz,
        high_mz,
        max_ion_current,
        inst_id,
        ms,
    })
}

fn expect_end(cur: &Cursor<'_, '_>, what: &'static str, addr: &'static str) -> Result<()> {
    if cur.pos != cur.end {
        return Err(err(
            cur.pos,
            format!(
                "{what} ended at 0x{:x}, expected {addr} 0x{:x}",
                cur.pos, cur.end
            ),
        ));
    }
    Ok(())
}

fn parse_run_header(
    data: &[u8],
    kind: ControllerKind,
    number: u32,
    rh_off: usize,
    state: &mut ParseState,
) -> Result<RunHeader> {
    let rh_end = within(rh_off, RUN_HEADER_LEN, data.len())?;
    let mut cur = Cursor::new(data, rh_off, rh_end, state);
    let info = SampleInfo::read(&mut cur)?;
    cur.skip(
        RUN_HEADER_SCAN_POINTERS - 0x58,
        "RunHeader.text_and_parameters",
    )?;
    let pointers = ScanPointers::read(&mut cur)?;
    let scan_index_addr = to_usize(pointers.index_addr, rh_off + RUN_HEADER_SCAN_POINTERS)?;
    let data_addr = to_usize(pointers.data_addr, rh_off + RUN_HEADER_SCAN_POINTERS + 8)?;
    let inst_log_addr = to_usize(cur.u64("RunHeader.inst_log_addr")?, rh_off + 0x1D00)?;
    let error_log_addr = to_usize(cur.u64("RunHeader.error_log_addr")?, rh_off + 0x1D08)?;
    cur.skip(0x1D28 - 0x1D10, "RunHeader.trailer_pointers")?;
    let rh_kind = cur.u32("RunHeader.controller_kind")?;
    let rh_num = cur.u32("RunHeader.controller_number")?;
    let self_addr = to_usize(cur.u64("RunHeader.self_addr")?, rh_off + 0x1D30)?;
    let kind = kind.wire();
    if rh_kind != kind || rh_num != number || self_addr != rh_off {
        return Err(err(
            rh_off + 0x1D28,
            format!(
                "RunHeader identity mismatch: got kind={rh_kind} num={rh_num} self=0x{self_addr:x}, expected kind={kind} num={number} self=0x{rh_off:x}"
            ),
        ));
    }
    Ok(RunHeader {
        end: rh_end,
        info,
        scan_index_addr,
        data_addr,
        inst_log_addr,
        error_log_addr,
    })
}

fn parse_inst_id(cur: &mut Cursor<'_, '_>) -> Result<(String, String)> {
    cur.skip(12, "InstID.header")?;
    let name = cur.pascal_utf16("InstID.name")?;
    let model = cur.pascal_utf16("InstID.model")?;
    for what in [
        "InstID.serial",
        "InstID.sw_version",
        "InstID.hw_version",
        "InstID.units1",
        "InstID.units2",
        "InstID.y_axis_label",
    ] {
        cur.skip_pascal(what)?;
    }
    Ok((name, model))
}

fn parse_scans(data: &[u8], rh: &RunHeader, state: &mut ParseState) -> Result<Vec<ParsedScan>> {
    let index_bytes = (scan_count(rh.info.bounds.first, rh.info.bounds.last) as usize)
        .checked_mul(SCAN_ENTRY_LEN)
        .ok_or_else(|| overflow("scan index byte size"))?;
    let index_end = within(rh.scan_index_addr, index_bytes, data.len())?;
    let mut cur = Cursor::new(data, rh.scan_index_addr, index_end, state);
    let entries = (0..index_bytes / SCAN_ENTRY_LEN)
        .map(|_| {
            let entry_at = cur.pos;
            let entry = IndexEntry::read(&mut cur)?;
            Ok((to_usize(entry.packet_offset, entry_at + 72)?, entry))
        })
        .collect::<Result<Vec<_>>>()?;
    entries
        .into_iter()
        .map(|(pkt_off, entry)| parse_scan_packet(data, rh.data_addr, pkt_off, entry, state))
        .collect()
}

fn parse_scan_packet(
    data: &[u8],
    data_addr: usize,
    pkt_off: usize,
    entry: IndexEntry,
    state: &mut ParseState,
) -> Result<ParsedScan> {
    let rec_abs = data_addr
        .checked_add(pkt_off)
        .ok_or_else(|| overflow("scan packet offset"))?;
    let rec_end = within(rec_abs, PEAK_RECORD_LEN, data.len())?;
    let header = PacketHeader::read(&mut Cursor::new(data, rec_abs, rec_end, state))?;
    if header.profile_size != 0 {
        return Err(err(
            rec_abs,
            format!(
                "unsupported non-zero profile_size {} in scan PacketHeader",
                header.profile_size
            ),
        ));
    }
    let peaks_bytes = header.peaks_bytes as usize;
    let peaks_abs = data_addr
        .checked_add(header.peaks_start as usize)
        .ok_or_else(|| overflow("scan peaks offset"))?;
    let peaks_raw =
        Cursor::new(data, peaks_abs, data.len(), state).bytes(peaks_bytes, "ScanData.peaks")?;
    let (mz, intensity) = peak_pairs(peaks_raw).ok_or_else(|| {
        err(
            rec_abs,
            format!("PacketHeader.peaks_bytes ({peaks_bytes}) is not a multiple of 8"),
        )
    })?;
    Ok(ParsedScan {
        packet_type: entry.packet_type,
        start_time_min: entry.start_time_min,
        total_ion_current: entry.total_ion_current,
        peaks_at: peaks_abs,
        mz,
        intensity,
    })
}

fn to_usize(v: u64, at: usize) -> Result<usize> {
    usize::try_from(v).map_err(|_| err(at, format!("64-bit offset 0x{v:x} overflows usize")))
}

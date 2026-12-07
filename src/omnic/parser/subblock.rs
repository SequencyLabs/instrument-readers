//! Peak labels (key 104) and the typed sub-blocks of key 130: the experiment, the system status and the report table.

use super::{Builder, WordRule, err};
use crate::binary::{read_f32_le, read_u16_le, read_u32_le};
use crate::error::Result;
use crate::omnic::types::{FieldKind, NumberRole, NumberType, StringEncoding, StringRole};

const SUBTAG_EXPERIMENT: u16 = 0x0079;
const SUBTAG_SYSTEM_STATUS: u16 = 0x009e;
const SUBTAG_REPORT_TABLE: u16 = 0x00ab;

const EXP_OPTICAL_RULES: [WordRule; 39] = [
    WordRule::U32Max(0x0100_0000),
    WordRule::U32Max(0x0100_0000),
    WordRule::Zero,
    WordRule::Zero,
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::U32Max(100_000),
    WordRule::U32Max(100_000),
    WordRule::U32Max(100_000),
    WordRule::U32Max(100_000),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::U32Max(100_000),
    WordRule::U32Max(100_000),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::Zero,
    WordRule::Zero,
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::MaskZeroMiddle,
    WordRule::U32Max(100),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
    WordRule::F32Range(0.0, 1_000.0),
];

pub(super) fn parse_peak_labels(b: &mut Builder<'_>, start: usize, end: usize) -> Result<()> {
    if end - start < 4 {
        return Err(err(start, "truncated OMNIC key 104 peak label count"));
    }
    let count = read_u32_le(b.data, start).ok_or_else(|| err(start, "truncated peak count"))?;
    b.push_number(start, NumberType::U32, NumberRole::PeakCount);
    let mut pos = start + 4;
    for _ in 0..count {
        if pos + 14 > end {
            return Err(err(pos, "truncated OMNIC key 104 peak record"));
        }
        let tag = read_u16_le(b.data, pos).ok_or_else(|| err(pos, "truncated peak tag"))?;
        if tag != 0x1008 {
            return Err(err(
                pos,
                format!("unexpected OMNIC key 104 peak tag 0x{tag:04x}"),
            ));
        }
        b.push(pos, pos + 2, FieldKind::Fixed);
        let c0 = read_f32_le(b.data, pos + 2).ok_or_else(|| err(pos + 2, "truncated peak x1"))?;
        let c1 = read_f32_le(b.data, pos + 6).ok_or_else(|| err(pos + 6, "truncated peak x2"))?;
        let c2 = read_f32_le(b.data, pos + 10).ok_or_else(|| err(pos + 10, "truncated peak y"))?;
        if !c0.is_finite() || !(-1_000.0..=100_000.0).contains(&c0) {
            return Err(err(
                pos + 2,
                format!("out-of-range peak x1 coordinate {c0}"),
            ));
        }
        if !c1.is_finite() || !(-1_000.0..=100_000.0).contains(&c1) {
            return Err(err(
                pos + 6,
                format!("out-of-range peak x2 coordinate {c1}"),
            ));
        }
        if !c2.is_finite() || !(-1.0e15..=1.0e15).contains(&c2) {
            return Err(err(
                pos + 10,
                format!("out-of-range peak y coordinate {c2}"),
            ));
        }
        b.push_number(pos + 2, NumberType::F32, NumberRole::PeakPosition);
        b.push_number(pos + 6, NumberType::F32, NumberRole::PeakPosition);
        b.push_number(pos + 10, NumberType::F32, NumberRole::PeakPosition);
        pos += 14;
        let label = b.push_terminated(
            pos,
            end,
            None,
            StringEncoding::Gbk,
            StringRole::PeakLabel,
            "OMNIC key 104 peak label",
        )?;
        if !label.terminated {
            return Err(err(pos, "unterminated OMNIC key 104 peak label"));
        }
        pos = label.end;
    }
    b.push_zeros(pos, end, "OMNIC key 104 trailing padding")?;
    Ok(())
}

pub(super) fn parse_subblock(b: &mut Builder<'_>, start: usize, end: usize) -> Result<()> {
    let len = end - start;
    if len < 6 {
        return Err(err(start, "truncated OMNIC key 130 sub-block header"));
    }
    let tag = read_u16_le(b.data, start).ok_or_else(|| err(start, "truncated sub-block tag"))?;
    let declared_len = read_u32_le(b.data, start + 2)
        .ok_or_else(|| err(start + 2, "truncated sub-block len"))? as usize;
    b.push(start, start + 2, FieldKind::Fixed);
    b.push_number(start + 2, NumberType::U32, NumberRole::SubblockLength);

    match tag {
        SUBTAG_EXPERIMENT => parse_experiment_subblock(b, start, end, declared_len),
        SUBTAG_SYSTEM_STATUS => parse_system_status_subblock(b, start, end, declared_len),
        SUBTAG_REPORT_TABLE => parse_report_table_subblock(b, start, end, declared_len),
        _ => Err(err(
            start,
            format!("unknown OMNIC key 130 sub-block tag 0x{tag:04x}"),
        )),
    }
}

fn parse_experiment_subblock(
    b: &mut Builder<'_>,
    start: usize,
    end: usize,
    declared_len: usize,
) -> Result<()> {
    if end - start != 932 || declared_len != 925 {
        return Err(err(
            start,
            format!(
                "unexpected OMNIC 0x0079 experiment sub-block size {} (declared {declared_len})",
                end - start
            ),
        ));
    }
    let exp_ver =
        read_u32_le(b.data, start + 6).ok_or_else(|| err(start + 6, "truncated 0x0079 version"))?;
    if exp_ver > 0x0010_0000 {
        return Err(err(
            start + 6,
            format!("out-of-range OMNIC 0x0079 version 0x{exp_ver:08x}"),
        ));
    }
    b.push_number(start + 6, NumberType::U32, NumberRole::ExperimentVersion);
    b.push_padded(
        start + 10,
        start + 90,
        StringEncoding::Gbk,
        StringRole::ExperimentPath,
        "experiment short path",
    )?;
    b.push_padded(
        start + 90,
        start + 154,
        StringEncoding::Gbk,
        StringRole::ExperimentName,
        "experiment name",
    )?;
    b.push_padded(
        start + 154,
        start + 409,
        StringEncoding::Gbk,
        StringRole::ExperimentDescription,
        "experiment description",
    )?;
    let acc_code0 = read_u16_le(b.data, start + 409)
        .ok_or_else(|| err(start + 409, "truncated 0x0079 accessory code 0"))?;
    let acc_code1 = read_u16_le(b.data, start + 411)
        .ok_or_else(|| err(start + 411, "truncated 0x0079 accessory code 1"))?;
    if acc_code0 > 1_000 || acc_code1 > 1_000 {
        return Err(err(
            start + 409,
            format!("out-of-range OMNIC 0x0079 accessory codes {acc_code0}/{acc_code1}"),
        ));
    }
    b.push_number(start + 409, NumberType::U16, NumberRole::AccessoryCode);
    b.push_number(start + 411, NumberType::U16, NumberRole::AccessoryCode);
    b.push_padded(
        start + 413,
        start + 477,
        StringEncoding::Gbk,
        StringRole::AccessoryName,
        "accessory name",
    )?;
    b.push_zeros(start + 477, start + 515, "experiment reserved zeros")?;
    b.push_word_rules(
        start + 515,
        &EXP_OPTICAL_RULES,
        |_| NumberRole::Optical,
        "experiment optical parameters",
    )?;
    b.push_padded(
        start + 671,
        start + 931,
        StringEncoding::Gbk,
        StringRole::ExperimentPath,
        "experiment long path",
    )?;
    b.push_zeros(start + 931, start + 932, "experiment alignment pad")?;
    Ok(())
}

fn parse_system_status_subblock(
    b: &mut Builder<'_>,
    start: usize,
    end: usize,
    declared_len: usize,
) -> Result<()> {
    let len = end - start;
    let aligned = declared_len
        .checked_add(6)
        .map(|n| n.next_multiple_of(4))
        .ok_or_else(|| err(start + 2, "system status length overflow"))?;
    if aligned != len || len < 8 {
        return Err(err(
            start + 2,
            format!(
                "OMNIC 0x009e system status declared length {declared_len} does not match block length {len}"
            ),
        ));
    }
    let count =
        read_u16_le(b.data, start + 6).ok_or_else(|| err(start + 6, "truncated string count"))?;
    if count != 2 {
        return Err(err(
            start + 6,
            format!("unexpected OMNIC 0x009e string count {count} (expected 2)"),
        ));
    }
    b.push_number(start + 6, NumberType::U16, NumberRole::StringCount);
    let payload_end = start + 6 + declared_len;
    let mut pos = start + 8;
    for (idx, role) in [StringRole::SystemStatusRtf, StringRole::SystemStatusText]
        .into_iter()
        .enumerate()
    {
        let slen = usize::from(
            read_u16_le(b.data, pos)
                .ok_or_else(|| err(pos, format!("truncated 0x009e string {idx} length")))?,
        );
        b.push_number(pos, NumberType::U16, NumberRole::StringLength);
        pos += 2;
        if pos + slen > payload_end {
            return Err(err(
                pos,
                format!("OMNIC 0x009e string {idx} length {slen} out of bounds"),
            ));
        }
        pos = b
            .push_terminated(
                pos,
                payload_end,
                Some(slen),
                StringEncoding::Gbk,
                role,
                &format!("OMNIC 0x009e string {idx}"),
            )?
            .end;
    }
    b.push_zeros(pos, end, "OMNIC 0x009e trailing zero pad")?;
    Ok(())
}

fn parse_report_table_subblock(
    b: &mut Builder<'_>,
    start: usize,
    end: usize,
    declared_len: usize,
) -> Result<()> {
    let len = end - start;
    if declared_len != 526 || len < 536 {
        return Err(err(
            start + 2,
            format!("unexpected OMNIC 0x00ab header length {declared_len} or block length {len}"),
        ));
    }
    let kind =
        read_u16_le(b.data, start + 6).ok_or_else(|| err(start + 6, "truncated table kind"))?;
    if !matches!(kind, 1 | 2) {
        return Err(err(
            start + 6,
            format!("unexpected OMNIC 0x00ab report format kind {kind}"),
        ));
    }
    b.push(start + 6, start + 8, FieldKind::Fixed);

    let slot = &b.data[start + 8..start + 520];
    let name_len = slot
        .iter()
        .position(|&x| x == 0)
        .ok_or_else(|| err(start + 8, "unterminated OMNIC 0x00ab table name"))?;
    let name = &slot[..name_len];
    let role = match (name, kind) {
        (b"PEAKTABLE", 1) => StringRole::PeakTableText,
        (b"PEAKTABLE", 2) => StringRole::PeakTableRtf,
        (b"SEARCHTABLE", 1) => StringRole::SearchTableText,
        (b"SEARCHTABLE", 2) => StringRole::SearchTableRtf,
        _ => {
            return Err(err(
                start + 8,
                format!(
                    "unknown OMNIC 0x00ab table {:?} (kind {kind})",
                    String::from_utf8_lossy(name)
                ),
            ));
        }
    };

    b.push(start + 8, start + 9 + name_len, FieldKind::Fixed);
    b.push_zeros(
        start + 9 + name_len,
        start + 520,
        "OMNIC 0x00ab table name zero padding",
    )?;

    let handle = read_u32_le(b.data, start + 520)
        .ok_or_else(|| err(start + 520, "truncated 0x00ab handle"))?;
    if handle >= 0x2000_0000 {
        return Err(err(
            start + 520,
            format!("out-of-range OMNIC 0x00ab handle 0x{handle:08x}"),
        ));
    }
    b.push_number(start + 520, NumberType::U32, NumberRole::ReportHandle);
    b.push_zeros(start + 524, start + 532, "OMNIC 0x00ab reserved zeros")?;

    let body_len = read_u32_le(b.data, start + 532)
        .ok_or_else(|| err(start + 532, "truncated body len"))? as usize;
    let body_end = 532usize
        .checked_add(body_len)
        .ok_or_else(|| err(start + 532, "0x00ab body length overflow"))?;
    if body_len < 5 || body_end.next_multiple_of(4) != len {
        return Err(err(
            start + 532,
            format!("OMNIC 0x00ab body length {body_len} does not match block length {len}"),
        ));
    }
    b.push_number(start + 532, NumberType::U32, NumberRole::BodyLength);

    let body = b.push_terminated(
        start + 536,
        end,
        Some(body_len - 4),
        StringEncoding::Gbk,
        role,
        "OMNIC 0x00ab text",
    )?;
    b.push_zeros(body.end, end, "OMNIC 0x00ab trailing alignment pad")?;
    Ok(())
}

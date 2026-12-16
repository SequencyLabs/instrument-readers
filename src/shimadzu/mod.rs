mod method;
mod trace;

use std::collections::BTreeMap;

use encoding_rs::GB18030;

use crate::binary::{
    FILETIME_UNIX_EPOCH_SECS, decode_hex, file_name, format_unix_timestamp, latin_1,
};
use crate::error::{Error, Kind, Result};
use crate::ole::{CompoundFile, StreamInfo};
use crate::types::{InstrumentMethod, InstrumentReading, Technique, Trace, VendorFormat};

#[cfg(test)]
use method::{UpdType, parse_gumm_xml, parse_inj_vol};
use method::{parse_instrument, parse_method};
pub(crate) use trace::chromatograms_ranged;
#[cfg(test)]
use trace::{TRACE_HEADER_LEN, decode_deltas, parse_peak_table, parse_trace};
use trace::{chromatograms, read_best_peaks};

const RUN_STORAGES: [&str; 4] = [
    "LSS Raw Data/",
    "PDA 3D Raw Data/",
    "LSS Data Processing/",
    "LSS Data Processing Original/",
];
const GUMM_PREFIX: &str = "GUMM_Information/";
const METHOD_PROCESSING_PREFIX: &str = "LSS Data Processing-";
const FILE_PROPERTY_STREAM: &str = "File Property";

pub(crate) fn classify(ole: &CompoundFile<'_>) -> Option<VendorFormat> {
    let names = || stream_names(ole.streams());
    if names().any(|path| RUN_STORAGES.iter().any(|s| path.starts_with(s))) {
        return Some(VendorFormat::ShimadzuLcd);
    }
    if names().any(|p| p.starts_with(GUMM_PREFIX) || p.starts_with(METHOD_PROCESSING_PREFIX)) {
        let props = read_optional_properties(ole);
        return Some(
            if props.contains_key("smpl_name") || props.contains_key("datafile") {
                VendorFormat::ShimadzuLcd
            } else {
                VendorFormat::ShimadzuLcm
            },
        );
    }
    ole.stream(FILE_PROPERTY_STREAM)
        .map(|_| VendorFormat::ShimadzuLcd)
}

pub(crate) fn read_lcm(data: &[u8]) -> Result<InstrumentReading> {
    let ole = CompoundFile::parse(data)?;
    if !stream_names(ole.streams()).any(|name| name.starts_with(GUMM_PREFIX)) {
        return Err(Error::invalid(
            VendorFormat::ShimadzuLcm,
            Kind::missing("GUMM_Information method streams"),
        ));
    }
    Ok(InstrumentReading {
        technique: Technique::Hplc,
        vendor_format: VendorFormat::ShimadzuLcm,
        instrument: Some(parse_instrument(&ole)),
        method: parse_method(&ole, &read_optional_properties(&ole)),
        ..InstrumentReading::default()
    })
}

pub(crate) fn read_lcd(data: &[u8]) -> Result<InstrumentReading> {
    let ole = CompoundFile::parse(data)?;
    Ok(reading(&ole, chromatograms(&ole).unwrap_or_default()))
}

pub(crate) fn read_lcd_strict(data: &[u8]) -> Result<InstrumentReading> {
    let ole = CompoundFile::parse(data)?;
    Ok(reading(&ole, chromatograms(&ole)?))
}

fn reading(ole: &CompoundFile<'_>, traces: Vec<Trace>) -> InstrumentReading {
    let props = read_optional_properties(ole);
    let file_prop = |key: &str| {
        props
            .get(key)
            .map(|s| file_name(s))
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
    };
    InstrumentReading {
        technique: Technique::Hplc,
        vendor_format: VendorFormat::ShimadzuLcd,
        acquired_at: parse_filetime(
            props.get("dwLowDateTime").map(String::as_str),
            props.get("dwHighDateTime").map(String::as_str),
        ),
        sample_name: props
            .get("smpl_name")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty() && !is_masked(s))
            .map(ToOwned::to_owned),
        instrument: Some(parse_instrument(ole)),
        method: InstrumentMethod {
            name: file_prop("methodfile"),
            ..parse_method(ole, &props)
        },
        peaks: read_best_peaks(ole),
        traces,
        data_file: file_prop("datafile"),
        ..InstrumentReading::default()
    }
}

fn stream_names(streams: &[StreamInfo]) -> impl Iterator<Item = &str> {
    streams.iter().map(|s| s.name.as_str())
}

fn read_optional_properties(ole: &CompoundFile<'_>) -> BTreeMap<String, String> {
    ole.stream(FILE_PROPERTY_STREAM)
        .map(|bytes| parse_properties(&bytes))
        .unwrap_or_default()
}

fn parse_properties(stream: &[u8]) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    let mut i = 0usize;
    while i < stream.len() {
        if stream[i] != b'<' {
            i += 1;
            continue;
        }
        let tag_start = i + 1;
        let mut tag_end = tag_start;
        while tag_end < stream.len() && is_word_byte(stream[tag_end]) {
            tag_end += 1;
        }
        if tag_end == tag_start || tag_end >= stream.len() || stream[tag_end] != b'>' {
            i += 1;
            continue;
        }
        let tag = &stream[tag_start..tag_end];
        let val_start = tag_end + 1;
        let mut val_end = val_start;
        while val_end < stream.len() && stream[val_end] != b'<' {
            val_end += 1;
        }
        let close_len = 2 + tag.len() + 1;
        if val_end + close_len <= stream.len()
            && stream[val_end] == b'<'
            && stream[val_end + 1] == b'/'
            && &stream[val_end + 2..val_end + 2 + tag.len()] == tag
            && stream[val_end + 2 + tag.len()] == b'>'
        {
            if let Ok(key) = std::str::from_utf8(tag) {
                let raw_val = &stream[val_start..val_end];
                found
                    .entry(key.to_owned())
                    .or_insert_with(|| decode_property_value(raw_val));
            }
            i = val_end + close_len;
        } else {
            i = tag_end + 1;
        }
    }
    found
}

fn decode_property_value(raw: &[u8]) -> String {
    if let Some(hex_part) = raw.strip_prefix(b"@StoX@")
        && let Some(bytes) = decode_hex(hex_part)
    {
        let (cow, _) = GB18030.decode_without_bom_handling(&bytes);
        return cow.into_owned();
    }
    latin_1(raw)
}

fn parse_filetime(low: Option<&str>, high: Option<&str>) -> Option<String> {
    let lo_str = low?.trim();
    let lo_u32 = lo_str
        .parse::<u32>()
        .or_else(|_| lo_str.parse::<i32>().map(|v| v as u32))
        .ok()?;
    let hi_i32: i32 = high?.trim().parse().ok()?;
    if hi_i32 <= 0 {
        return None;
    }
    let ticks = ((hi_i32 as u64) << 32) | u64::from(lo_u32);
    let micros = ticks / 10;
    let total_secs = i64::try_from(micros / 1_000_000).ok()?;
    let subsec_us = micros % 1_000_000;

    let fraction = if subsec_us == 0 {
        String::new()
    } else {
        format!(".{subsec_us:06}")
    };
    Some(format_unix_timestamp(
        total_secs - FILETIME_UNIX_EPOCH_SECS,
        0,
        'T',
        &format!("{fraction}+00:00"),
    ))
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_masked(s: &str) -> bool {
    let trimmed = s.trim();
    !trimmed.is_empty() && trimmed.bytes().all(|b| b == b'X')
}

#[cfg(test)]
mod tests;

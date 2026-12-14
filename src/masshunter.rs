use std::borrow::Cow;

use crate::Polarity;
use crate::binary::file_name;
use crate::error::{Error, Kind, Result};
use crate::span::{self, CoverageGap, MaskedField};
use crate::types::{InstrumentMethod, InstrumentReading, Technique, Trace, VendorFormat};

mod binner;
mod masscal;
mod msscan;
mod profile;
mod qual_result;
mod run;
mod xml_fields;

pub use binner::{MassHunterBinner, MassHunterTraces};
pub use msscan::{MassHunterScan, parse_profile_scans};
pub(crate) use profile::decode_profile_spectrum;
pub(crate) use qual_result::parse_qual_result;
pub(crate) use run::{MassHunterRun, parse_run, read_worklist};
pub(crate) use xml_fields::parse_xml_file;

pub(crate) type FieldKind = span::FieldKind<()>;
pub(crate) type ByteSpan = span::ByteSpan<FieldKind>;

#[derive(Debug, Clone)]
pub(crate) struct ParsedFile {
    pub len: usize,
    pub spans: Vec<ByteSpan>,
    pub mask_spans: Vec<MaskedField>,
}

const AGILENT_HEADER_LEN: usize = 68;
const MSSCAN_TYPE: [u8; 2] = [0x01, 0x01];

pub(crate) fn read_bundle(files: &[(&str, &[u8])]) -> Result<InstrumentReading> {
    let find = |want: &str| {
        files
            .iter()
            .find(|(p, _)| file_name(p).eq_ignore_ascii_case(want))
            .map(|(_, b)| *b)
    };
    let scans = match (find("MSScan.bin"), find("MSScan.xsd")) {
        (Some(bin), Some(xsd)) => parse_profile_scans(
            bin,
            xsd,
            find("MSTS.xml"),
            find("MSMassCal.bin"),
            find("DefaultMassCal.xml"),
        )?,
        _ => Vec::new(),
    };

    let traces = [Polarity::Positive, Polarity::Negative]
        .into_iter()
        .filter_map(|polarity| {
            let points: Vec<(f64, f64)> = scans
                .iter()
                .filter(|s| s.polarity == polarity && s.minutes.is_finite() && s.tic.is_finite())
                .map(|s| (s.minutes, s.tic))
                .collect();
            (!points.is_empty()).then(|| Trace {
                label: format!("TIC ({})", polarity.as_str()),
                x_unit: "min".to_owned(),
                y_unit: "counts".to_owned(),
                points,
                ..Trace::default()
            })
        })
        .collect();

    let meta = parse_run(
        find("sample_info.xml"),
        find("Contents.xml"),
        find("Devices.xml"),
        find("MSTS.xml"),
        find("AcqMethod.xml"),
    )?;

    Ok(InstrumentReading {
        technique: Technique::LcMs,
        vendor_format: VendorFormat::AgilentMassHunter,
        sample_name: meta.sample_name,
        instrument: meta.instrument,
        method: InstrumentMethod {
            polarity: meta.polarity,
            scans: u32::try_from(meta.scans).ok(),
            ..InstrumentMethod::default()
        },
        acquired_at: meta.acquired,
        traces,
        sample_type: meta.sample_type,
        logins: Some(meta.operator)
            .filter(|o| !o.is_empty())
            .into_iter()
            .collect(),
        ..InstrumentReading::default()
    })
}

fn bad(kind: Kind) -> Error {
    Error::invalid(VendorFormat::AgilentMassHunter, kind)
}

fn malformed(text: impl Into<Cow<'static, str>>) -> Error {
    bad(Kind::malformed(text))
}

fn truncated(need: usize, len: usize, at: usize) -> Error {
    bad(Kind::Truncated {
        need,
        have: len.saturating_sub(at),
    })
    .at(at)
}

fn uncovered(gap: CoverageGap) -> Error {
    malformed(format!("bytes the parse does not account for: {gap}"))
}

fn seven_bit_len(data: &[u8], at: usize) -> Result<(usize, usize)> {
    let mut len = 0usize;
    for (read, shift) in (1..=5).zip((0..).step_by(7)) {
        let &byte = data
            .get(at + read - 1)
            .ok_or_else(|| truncated(read, data.len(), at))?;
        len |= usize::from(byte & 0x7F) << shift;
        if byte < 0x80 {
            return Ok((len, read));
        }
    }
    Err(malformed("string length prefix longer than 5 bytes").at(at))
}

fn check_agilent_header(data: &[u8], type_code: [u8; 2]) -> Result<()> {
    let header = data
        .get(..AGILENT_HEADER_LEN)
        .ok_or_else(|| truncated(AGILENT_HEADER_LEN, data.len(), 0))?;
    let found = [header[0], header[1]];
    if found != type_code {
        return Err(malformed(format!("type code {found:02x?}, expected {type_code:02x?}")).at(0));
    }
    if let Some(at) = header[2..].iter().position(|&b| b != 0) {
        return Err(malformed("non-zero header byte").at(at + 2));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agilent_header_needs_its_type_code_and_66_zero_bytes() {
        let other = [0x00, 0x02];
        let mut header = [0u8; AGILENT_HEADER_LEN];
        header[..2].copy_from_slice(&other);
        check_agilent_header(&header, other).unwrap();
        assert_eq!(
            check_agilent_header(&header, MSSCAN_TYPE)
                .unwrap_err()
                .to_string(),
            "invalid Agilent MassHunter data at byte 0: type code [00, 02], expected [01, 01]"
        );
        assert!(matches!(
            check_agilent_header(&header[..67], other)
                .unwrap_err()
                .kind(),
            Some(Kind::Truncated { need: 68, have: 67 })
        ));
        header[67] = 1;
        assert!(matches!(
            check_agilent_header(&header, other).unwrap_err(),
            Error::Invalid { at: Some(67), .. }
        ));
    }

    #[test]
    fn a_seven_bit_length_takes_one_to_five_bytes() {
        assert_eq!(seven_bit_len(&[0x05], 0).unwrap(), (5, 1));
        assert_eq!(seven_bit_len(&[9, 0x80, 0x01], 1).unwrap(), (128, 2));
        assert!(matches!(
            seven_bit_len(&[0x80], 0).unwrap_err().kind(),
            Some(Kind::Truncated { need: 2, have: 1 })
        ));
        assert!(matches!(
            seven_bit_len(&[0x80; 6], 0).unwrap_err().kind(),
            Some(Kind::Malformed(_))
        ));
    }
}

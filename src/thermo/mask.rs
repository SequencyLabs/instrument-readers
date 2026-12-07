//! By-field mask span selection for Thermo Finnigan v66 `.raw` and `.sld` files.
//!
//! Selects every sensitive typed string field and non-zero OLE2 unallocated slack span so the
//! shared `written::Cleaner` masks them in place using their wire encoding (`MaskEncoding::Utf16Le`
//! for UTF-16LE strings, `MaskEncoding::Bytes` for 8-bit text, and `MaskEncoding::Zero` for
//! unallocated OLE2 slack), preserving exact byte lengths so all container offsets, Pascal string
//! lengths, and OLE2 sector chains stay valid.
//!
//! Policy: keep a string only when it byte-matches a closed vendor set or a strict typed number,
//! timestamp, or version format; mask everything else.

use std::collections::HashSet;

use regex::Regex;

use crate::thermo::schema::GDH_STATIC_LABELS;
use crate::thermo::types::{ParsedThermo, StringEncoding, StringField, StringRole};
use crate::written::pattern;
use crate::written::{Encoding, Kept, Kind};

/// One byte span in the outer Thermo file selected for in-place by-field masking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaskedField {
    pub start: usize,
    pub end: usize,
    pub encoding: StringEncoding,
    pub personal: bool,
    pub reason: &'static str,
}

fn is_safe_vendor_device_name(text: &str) -> bool {
    matches!(
        text,
        "Thermo Scientific SII for Xcalibur" | "SiiXcalibur" | "Thermo TSQ Series" | "TSQ8"
    )
}

fn is_safe_channel_tag(text: &str) -> bool {
    text.is_empty() || pattern!(Regex, r"^C#[0-9]{3}$").is_match(text)
}

fn is_safe_inst_id_name(text: &str) -> bool {
    matches!(text, "" | "None" | "Thermo TSQ Series")
}

fn is_safe_inst_id_vendor(text: &str) -> bool {
    text.is_empty()
        || matches!(text, "None" | "Relative Abundance")
        || pattern!(Regex, r"^(?:TSQ [0-9]{3,5}|[0-9]+(?:\.[0-9]+){0,3})$").is_match(text)
}

fn is_safe_error_log_message(text: &str) -> bool {
    matches!(
        text,
        "" | "Segments at the start of the run have been skipped"
            | "Segments at the start of the run have been delayed"
            | "Filament is blown or missing."
            | "The connection to the instrument was lost."
    )
}

fn is_safe_scan_event_name(text: &str) -> bool {
    matches!(text, "" | "Scan" | "Full Scan" | "FullScan")
}

fn is_safe_status_log_value(text: &str) -> bool {
    if text.is_empty() {
        return true;
    }
    if matches!(
        text,
        "Off"
            | "On"
            | "None"
            | "Unknown"
            | "HeaderOnly"
            | "Gauge not present"
            | "GC"
            | "GC.FrontInlet"
            | "Sampler"
            | "System"
            | "Ready"
            | "NotReady"
            | "Idle"
            | "Running"
            | "Acquiring"
            | "True"
            | "False"
            | "ml/min"
            | "°C"
            | "µl"
            | "Flow.Nominal"
            | "Inject"
            | "Position"
            | "RunState"
            | "Temperature.Nominal"
            | "UserName"
            | "UserFullName"
            | "UserId"
            | "UserRoleId"
            | "UserRoleName"
            | "LastOperator"
            | "ComputerName"
            | "HomeDirectory"
            | "Comment"
            | "Description"
            | "URL"
            | "LocalURL"
    ) {
        return true;
    }
    if pattern!(Regex, r"^-?[0-9]+(?:\.[0-9]+)?$").is_match(text) {
        return true;
    }
    pattern!(
        Regex,
        r"^[0-9]{1,2}/[0-9]{1,2}/[0-9]{4} [0-9]{1,2}:[0-9]{2}:[0-9]{2} (?:AM|PM) [+-][0-9]{2}:[0-9]{2}$"
    )
    .is_match(text)
}

fn is_safe_generic_header_label(text: &str) -> bool {
    if text.is_empty() || GDH_STATIC_LABELS.binary_search(&text).is_ok() {
        return true;
    }
    pattern!(
        Regex,
        r"^(?:(?:Saved On )?[0-9]{1,2}/[0-9]{1,2}/[0-9]{4} [0-9]{1,2}:[0-9]{2}:[0-9]{2} (?:AM|PM)|    Mass [0-9]+(?:\.[0-9]+)?:|AutoTune_(?:AEI|EI)_[0-9]{4}-[0-9]{2}-[0-9]{2}-[0-9]{2}-[0-9]{2}-[0-9]{2})$"
    )
    .is_match(text)
}

/// Whether the masker masks `sf`, and if so whether it is personal and why: always for a role a lab writes, and
/// otherwise unless its text is in the role's closed vendor set or strict number, date or version grammar.
fn decision(sf: &StringField) -> Option<(bool, &'static str)> {
    match sf.role {
        StringRole::AuditLogin => Some((true, "FileHeader audit login")),
        StringRole::StatusLogUser => Some((true, "InstLog user login")),
        StringRole::OleMethodXmlPersonal => Some((true, "OLE2 SiiXcalibur personal property")),
        StringRole::SeqRowSampleName => Some((false, "SeqRow sample name")),
        StringRole::SeqRowSampleId => Some((false, "SeqRow sample ID")),
        StringRole::SeqRowComment => Some((false, "SeqRow comment")),
        StringRole::SeqRowUserLabel => Some((false, "SeqRow user label")),
        StringRole::SeqRowPath => Some((false, "SeqRow path/file")),
        StringRole::SeqRowVial => Some((false, "SeqRow vial")),
        StringRole::SeqRowExtra => Some((false, "SeqRow extra field")),
        StringRole::UserLabelHeading => Some((false, "user label heading")),
        StringRole::AutoSamplerText => Some((false, "AutoSamplerInfo text")),
        StringRole::RawFileInfoHost => Some((false, "RawFileInfo host")),
        StringRole::MethodPath => Some((false, "MethodFile original path")),
        StringRole::RunHeaderPath => Some((false, "RunHeader file path slot")),
        StringRole::StatusLogAuditText => Some((false, "InstLog audit message/text")),
        StringRole::OleMethodXmlSensitive => Some((false, "OLE2 SiiXcalibur sensitive XML value")),
        StringRole::OleMethodTextSensitive => Some((false, "OLE2 method text sensitive value")),
        StringRole::FileHeaderTag => {
            if sf.text != "New Method" {
                Some((false, "FileHeader tag"))
            } else {
                None
            }
        }
        StringRole::MethodDeviceName => {
            if !is_safe_vendor_device_name(&sf.text) {
                Some((false, "MethodFile non-vendor device name"))
            } else {
                None
            }
        }
        StringRole::RunHeaderChannelTag => {
            if !is_safe_channel_tag(&sf.text) {
                Some((false, "RunHeader non-standard channel tag"))
            } else {
                None
            }
        }
        StringRole::InstIdName => {
            if !is_safe_inst_id_name(&sf.text) {
                Some((false, "InstID name"))
            } else {
                None
            }
        }
        StringRole::InstIdVendor => {
            if !is_safe_inst_id_vendor(&sf.text) {
                Some((false, "InstID non-vendor field"))
            } else {
                None
            }
        }
        StringRole::GenericHeaderLabel => {
            if !is_safe_generic_header_label(&sf.text) {
                Some((false, "non-standard GenericDataHeader label"))
            } else {
                None
            }
        }
        StringRole::StatusLogValue => {
            if !is_safe_status_log_value(&sf.text) {
                Some((false, "non-standard InstLog value"))
            } else {
                None
            }
        }
        StringRole::ErrorLogMessage => {
            if !is_safe_error_log_message(&sf.text) {
                Some((false, "ErrorLog message"))
            } else {
                None
            }
        }
        StringRole::ScanEventName => {
            if !is_safe_scan_event_name(&sf.text) {
                Some((false, "ScanEvent non-standard label"))
            } else {
                None
            }
        }
    }
}

/// What each string of a parsed Thermo file is, for the cleaner's check of the strings it keeps
/// (`written::kept`): masked where `decision` masks it, and otherwise a vendor constant, as `decision` keeps only
/// text in a closed set or a strict grammar.
#[must_use]
pub fn classify_strings(doc: &ParsedThermo) -> Vec<Kept> {
    doc.strings
        .iter()
        .filter(|sf| !sf.extents.is_empty())
        .map(|sf| {
            let encoding = match sf.encoding {
                StringEncoding::Utf16Le => Encoding::Utf16Le,
                StringEncoding::Utf8 | StringEncoding::Ascii | StringEncoding::Zero => {
                    Encoding::Utf8
                }
            };
            let kind = if !sf.text.is_empty() && decision(sf).is_some() {
                Kind::Masked
            } else {
                Kind::Constant
            };
            Kept {
                field: format!("{:?}", sf.role),
                pieces: sf.extents.clone(),
                encoding,
                xml: false,
                kind,
            }
        })
        .collect()
}

/// Selects every outer-file byte span that should be masked for a parsed Thermo `.raw` or `.sld`.
#[must_use]
pub fn select_fields_to_mask(data: &[u8], doc: &ParsedThermo) -> Vec<MaskedField> {
    let mut out = Vec::new();
    let mut seen: HashSet<(usize, usize)> = HashSet::new();

    let mut push = |start: usize,
                    end: usize,
                    encoding: StringEncoding,
                    personal: bool,
                    reason: &'static str| {
        if start < end && end <= data.len() && seen.insert((start, end)) {
            out.push(MaskedField {
                start,
                end,
                encoding,
                personal,
                reason,
            });
        }
    };

    for sf in &doc.strings {
        if sf.extents.is_empty() || sf.text.is_empty() {
            continue;
        }

        let decision = decision(sf);

        if let Some((personal, reason)) = decision {
            for &(a, b) in &sf.extents {
                push(a, b, sf.encoding, personal, reason);
            }
        }
    }

    for &(a, b) in &doc.zero_masked {
        if a < b && b <= data.len() && data[a..b].iter().any(|&byte| byte != 0) {
            push(
                a,
                b,
                StringEncoding::Zero,
                false,
                "zero-masked binary field",
            );
        }
    }

    if let Some(mf) = &doc.method_file {
        for &(a, b) in &mf.ole_unallocated {
            if a < b && b <= data.len() && data[a..b].iter().any(|&byte| byte != 0) {
                push(a, b, StringEncoding::Zero, false, "OLE2 unallocated slack");
            }
        }
    }

    out.sort_unstable_by_key(|f| (f.start, f.end));
    out
}

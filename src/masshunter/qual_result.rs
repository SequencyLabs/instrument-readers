//! Byte-complete, fail-closed MS-NRBF reader and key-aware masker for Agilent MassHunter
//! `QualResult.bin` files.
//!
//! A `QualResult.bin` holds a sequence of .NET `BinaryFormatter` (MS-NRBF) streams (11 in every
//! observed MassHunter 10.0.10305.x file), optionally followed by stale trailing bytes left over
//! when a shorter save overwrote a longer file without truncating (`StringRole::TrailingSlack`).
//!
//! Unlike a flat member-name walk, this reader builds each stream's object graph to follow
//! `MemberReference` links and assign roles to strings inside generic containers
//! (`ResultAttributeValueDictionary`, `DataItem.m_xmlAttrKeyValueKey`/`Value`,
//! `StringParameter`, `StringCollectionParameter`/`CoreList<string>`/`List<string>`, and
//! `KeyValuePair<K, V>`). Every byte in `[0..data.len())` is assigned to a typed [`ByteSpan`],
//! and any unknown assembly, unknown class/member string owner, unknown container key, unowned
//! string, or unexpected localized/path text in a vendor field fails closed.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use super::qual_tables::{
    KNOWN_ALG_NAMES, KNOWN_ALG_VARIATIONS, KNOWN_ALG_VERSIONS, KNOWN_CLASS_MEMBERS, KNOWN_CLASSES,
    KNOWN_DELEGATE_ASSEMBLIES, KNOWN_DELEGATE_METHODS, KNOWN_DELEGATE_TARGET_ASSEMBLIES,
    KNOWN_DELEGATE_TARGET_TYPES, KNOWN_DELEGATE_TARGETS, KNOWN_DELEGATE_TYPES,
    KNOWN_MEMBERINFO_ASSEMBLIES, KNOWN_MEMBERINFO_CLASSES, KNOWN_MEMBERINFO_NAMES,
    KNOWN_MEMBERINFO_SIGNATURES, KNOWN_MEMBERINFO_SIGNATURES2, KNOWN_QUAL_USAGE_KEYS,
    KNOWN_SYSTEM_TYPES, KNOWN_TYPES, KNOWN_UNITY_ASSEMBLIES, KNOWN_UNITY_DATA,
};
use super::types::{
    ByteSpan, FieldKind, MaskSpan, ParsedFile, StringEncoding, StringRole, contains_windows_path,
};
use crate::error::{InstrumentError, Result};

/// Maximum inline object nesting depth so a damaged stream cannot exhaust the stack.
const MAX_DEPTH: usize = 256;

/// MS-NRBF `SerializedStreamHeader` (record 0, root 1, header -1, version 1.0).
const STREAM_HEADER: [u8; 17] = [
    0, 1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 1, 0, 0, 0, 0, 0, 0, 0,
];

const MESSAGE_END: u8 = 11;
const OBJECT_NULL_MULTIPLE_256: u8 = 13;
const OBJECT_NULL_MULTIPLE: u8 = 14;

/// Closed allowlist of .NET assemblies referenced in MassHunter 10.0.10305.x `QualResult.bin` streams.
const KNOWN_LIBRARIES: &[&str] = &[
    "BaseCommon, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null",
    "BaseDataAccess, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null",
    "CoreAgileIntegrator, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null",
    "CoreAnnotation, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null",
    "CoreDefinitions, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null",
    "CoreTypes, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null",
    "QualAppLogic, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null",
    "QualDefinitions, Version=10.0.10305.10, Culture=neutral, PublicKeyToken=null",
    "System.Drawing, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b03f5f7f11d50a3a",
];

/// Closed set of safe `DataItem.m_xmlAttrKeyValueKey` attribute keys (other than `DI_ATTR_ANALYSIS_PATH`).
const SAFE_DATAITEM_ATTR_KEYS: &[&str] = &[
    "DI_ATTR_CHECK_MARK_STATE",
    "DI_ATTR_DATA_SOURCE_ID",
    "DI_ATTR_FindCompoundsResult",
    "DI_ATTR_GROUP",
    "DI_ATTR_ID",
    "DI_ATTR_IS_EXHIBIT_ON",
    "DI_ATTR_IS_HIGHLIGHTED",
    "DI_ATTR_IS_LEAF",
    "DI_ATTR_IS_VISIBLE",
    "DI_ATTR_PEAKS_HIGHLIGHTED",
    "DI_ATTR_PLOT_ANCHORED",
    "DI_ATTR_PROFILE_MASS_SPECTRUM",
    "DI_ATTR_RPT_SOURCE_ITEM_ID",
    "DI_ATTR_SAVE_NEEDED",
    "DI_ATTR_SOURCE_ITEM_ID",
    "DI_ATTR_SOURCE_SUB_ID",
    "DI_ATTR_TYPE",
    "EmptyPlot",
    "MSData",
    "ManufacturedPlot",
    "SpecType",
    "SupportsSpectrumExtraction",
    "TOFSpectrum",
];

const RAVD_CLASS: &str = "Agilent.MassSpectrometry.DataAnalysis.ResultAttributeValueDictionary";
const DATAITEM_CLASS: &str = "Agilent.MassSpectrometry.DataAnalysis.Qualitative.DataItem";
const STRING_PARAM_CLASS: &str = "Agilent.MassSpectrometry.DataAnalysis.StringParameter";
const STRING_COLL_PARAM_CLASS: &str =
    "Agilent.MassSpectrometry.DataAnalysis.StringCollectionParameter";
const CORELIST_STRING_CLASS: &str = "Agilent.MassSpectrometry.DataAnalysis.CoreList`1[[System.String, mscorlib, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b77a5c561934e089]]";
const LIST_STRING_CLASS: &str = "System.Collections.Generic.List`1[[System.String, mscorlib, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b77a5c561934e089]]";
const KVP_DATAVIEW_STRING: &str = "System.Collections.Generic.KeyValuePair`2[[Agilent.MassSpectrometry.DataAnalysis.DataView, CoreDefinitions, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null],[System.String, mscorlib, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b77a5c561934e089]]";
const KVP_STRING_IPARAM: &str = "System.Collections.Generic.KeyValuePair`2[[System.String, mscorlib, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b77a5c561934e089],[Agilent.MassSpectrometry.DataAnalysis.IParameter, CoreDefinitions, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]";
const KVP_STRING_INT32: &str = "System.Collections.Generic.KeyValuePair`2[[System.String, mscorlib, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b77a5c561934e089],[System.Int32, mscorlib, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b77a5c561934e089]]";

/// Known Agilent `Parameter` and `PSet*` classes that carry `m_displayName`, `m_usageKey`,
/// `m_recommendedFormat`, or `m_validationMessage` (either directly or inherited via `Parameter+`
/// / `ParameterSet+` / `PSetSmoothing+`).
const KNOWN_PARAM_AND_PSET_CLASSES: &[&str] = &[
    "Agilent.MassSpectrometry.DataAnalysis.BoolParameter",
    "Agilent.MassSpectrometry.DataAnalysis.CollectionParameter`1[[Agilent.MassSpectrometry.DataAnalysis.PSetIntegrationEvent, CoreTypes, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]",
    "Agilent.MassSpectrometry.DataAnalysis.DeviceDelayInfoParameter",
    "Agilent.MassSpectrometry.DataAnalysis.DoubleListParameter",
    "Agilent.MassSpectrometry.DataAnalysis.DoubleParameter",
    "Agilent.MassSpectrometry.DataAnalysis.EnumParameter`1[[Agilent.MassSpectrometry.DataAnalysis.BaselineCorrectionType, CoreDefinitions, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]",
    "Agilent.MassSpectrometry.DataAnalysis.EnumParameter`1[[Agilent.MassSpectrometry.DataAnalysis.BaselinePreferenceType, CoreDefinitions, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]",
    "Agilent.MassSpectrometry.DataAnalysis.EnumParameter`1[[Agilent.MassSpectrometry.DataAnalysis.CpdDbSearchFields, CoreDefinitions, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]",
    "Agilent.MassSpectrometry.DataAnalysis.EnumParameter`1[[Agilent.MassSpectrometry.DataAnalysis.CpdMiningAlgorithm, CoreDefinitions, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]",
    "Agilent.MassSpectrometry.DataAnalysis.EnumParameter`1[[Agilent.MassSpectrometry.DataAnalysis.DataUnit, BaseCommon, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]",
    "Agilent.MassSpectrometry.DataAnalysis.EnumParameter`1[[Agilent.MassSpectrometry.DataAnalysis.DetectionFilteringType, CoreDefinitions, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]",
    "Agilent.MassSpectrometry.DataAnalysis.EnumParameter`1[[Agilent.MassSpectrometry.DataAnalysis.FormulaSource, CoreDefinitions, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]",
    "Agilent.MassSpectrometry.DataAnalysis.EnumParameter`1[[Agilent.MassSpectrometry.DataAnalysis.IonPolarity, BaseCommon, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]",
    "Agilent.MassSpectrometry.DataAnalysis.EnumParameter`1[[Agilent.MassSpectrometry.DataAnalysis.LinePreference, CoreDefinitions, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]",
    "Agilent.MassSpectrometry.DataAnalysis.EnumParameter`1[[Agilent.MassSpectrometry.DataAnalysis.MultipleLibrarySearchType, CoreDefinitions, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]",
    "Agilent.MassSpectrometry.DataAnalysis.EnumParameter`1[[Agilent.MassSpectrometry.DataAnalysis.OverallIDScoreChoice, CoreDefinitions, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]",
    "Agilent.MassSpectrometry.DataAnalysis.EnumParameter`1[[Agilent.MassSpectrometry.DataAnalysis.PeakFilterType, CoreDefinitions, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]",
    "Agilent.MassSpectrometry.DataAnalysis.EnumParameter`1[[Agilent.MassSpectrometry.DataAnalysis.PeakLocationType, CoreDefinitions, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]",
    "Agilent.MassSpectrometry.DataAnalysis.EnumParameter`1[[Agilent.MassSpectrometry.DataAnalysis.QualWorkflows, CoreDefinitions, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]",
    "Agilent.MassSpectrometry.DataAnalysis.EnumParameter`1[[Agilent.MassSpectrometry.DataAnalysis.ShoulderModeType, CoreDefinitions, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]",
    "Agilent.MassSpectrometry.DataAnalysis.EnumParameter`1[[Agilent.MassSpectrometry.DataAnalysis.SingleMzExpansionMode, CoreDefinitions, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]",
    "Agilent.MassSpectrometry.DataAnalysis.EnumParameter`1[[Agilent.MassSpectrometry.DataAnalysis.SmoothingFunctionType, BaseCommon, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]",
    "Agilent.MassSpectrometry.DataAnalysis.EnumParameter`1[[Agilent.MassSpectrometry.DataAnalysis.TangentSkimModeType, CoreDefinitions, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]",
    "Agilent.MassSpectrometry.DataAnalysis.EnumParameter`1[[Agilent.MassSpectrometry.DataAnalysis.TofCalibrationFormula, BaseCommon, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]",
    "Agilent.MassSpectrometry.DataAnalysis.EnumParameter`1[[Agilent.MassSpectrometry.DataAnalysis.TofCalibrationTechnique, BaseCommon, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]",
    "Agilent.MassSpectrometry.DataAnalysis.EnumParameter`1[[System.Drawing.FontStyle, System.Drawing, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b03f5f7f11d50a3a]]",
    "Agilent.MassSpectrometry.DataAnalysis.IntegrationEventParameter",
    "Agilent.MassSpectrometry.DataAnalysis.LineDefinitionParameter",
    "Agilent.MassSpectrometry.DataAnalysis.LongParameter",
    "Agilent.MassSpectrometry.DataAnalysis.PSetChemStationIntegratorSettings",
    "Agilent.MassSpectrometry.DataAnalysis.PSetChromPeakFilter",
    "Agilent.MassSpectrometry.DataAnalysis.PSetCoreAgile",
    "Agilent.MassSpectrometry.DataAnalysis.PSetDeviceDelayInfo",
    "Agilent.MassSpectrometry.DataAnalysis.PSetExcludeMass",
    "Agilent.MassSpectrometry.DataAnalysis.PSetExtractChromLw",
    "Agilent.MassSpectrometry.DataAnalysis.PSetIntegrationEvent",
    "Agilent.MassSpectrometry.DataAnalysis.PSetLineDefinitions",
    "Agilent.MassSpectrometry.DataAnalysis.PSetManualIntegration",
    "Agilent.MassSpectrometry.DataAnalysis.PSetPolynomialTofCalStep",
    "Agilent.MassSpectrometry.DataAnalysis.PSetPrecision",
    "Agilent.MassSpectrometry.DataAnalysis.PSetRTEIntegrator",
    "Agilent.MassSpectrometry.DataAnalysis.PSetTimeRangeCollection",
    "Agilent.MassSpectrometry.DataAnalysis.PSetTofCalibration",
    "Agilent.MassSpectrometry.DataAnalysis.PSetTraditionalTofCalStep",
    "Agilent.MassSpectrometry.DataAnalysis.PSetUnits",
    "Agilent.MassSpectrometry.DataAnalysis.PrecisionParameter",
    "Agilent.MassSpectrometry.DataAnalysis.Qualitative.PSetQualSmoothChromatogram",
    "Agilent.MassSpectrometry.DataAnalysis.Qualitative.PSetQualWorkflowSettings",
    "Agilent.MassSpectrometry.DataAnalysis.RangeCollectionParameter",
    "Agilent.MassSpectrometry.DataAnalysis.StringCollectionParameter",
    "Agilent.MassSpectrometry.DataAnalysis.StringParameter",
];

fn invalid(at: usize, what: impl std::fmt::Display) -> InstrumentError {
    InstrumentError::InvalidMassHunter(format!("QualResult.bin at byte {at}: {what}"))
}

#[derive(Debug)]
struct ClassDef {
    name: Rc<str>,
    members: Vec<Rc<str>>,
    types: Option<Vec<(u8, u8)>>,
}

#[derive(Debug)]
enum ValueNode {
    Ref(i32),
    StringIdx(usize),
    Int32(i32),
    Other,
}

#[derive(Debug)]
struct ObjNode {
    class_name: Rc<str>,
    fields: Vec<(Rc<str>, ValueNode)>,
}

impl ObjNode {
    fn get(&self, member: &str) -> Option<&ValueNode> {
        self.fields
            .iter()
            .find(|(m, _)| m.as_ref() == member)
            .map(|(_, v)| v)
    }
}

#[derive(Debug)]
struct RecordedString {
    text: Range<usize>,
    span_idx: usize,
    direct_owner: Option<(Rc<str>, Rc<str>)>,
}

#[derive(Default)]
struct StreamGraph {
    classes: HashMap<i32, Rc<ClassDef>>,
    objects: HashMap<i32, ObjNode>,
    arrays: HashMap<i32, Vec<ValueNode>>,
    byte_arrays: HashMap<i32, Range<usize>>,
    str_objs: HashMap<i32, usize>,
    strings: Vec<RecordedString>,
}

struct Parser<'a> {
    data: &'a [u8],
    at: usize,
    spans: Vec<ByteSpan>,
    mask_spans: Vec<MaskSpan>,
    stream: StreamGraph,
}

/// Parses a MassHunter `QualResult.bin` file byte-for-byte, resolving every string's semantic
/// role via the MS-NRBF object graph and selecting all sensitive fields (and any trailing
/// overwrite slack) for masking.
pub fn parse_qual_result(data: &[u8]) -> Result<ParsedFile> {
    let mut p = Parser {
        data,
        at: 0,
        spans: Vec::new(),
        mask_spans: Vec::new(),
        stream: StreamGraph::default(),
    };

    let mut stream_count = 0usize;
    let mut prev_ended_cleanly = false;

    while p.at < data.len() {
        if !data[p.at..].starts_with(&STREAM_HEADER) {
            if stream_count == 0 {
                return Err(invalid(0, "does not start with an MS-NRBF stream header"));
            }
            if !prev_ended_cleanly {
                return Err(invalid(
                    p.at,
                    "trailing bytes follow a stream that did not end with MessageEnd",
                ));
            }
            let start = p.at;
            let end = data.len();
            p.spans.push(ByteSpan {
                start,
                end,
                kind: FieldKind::String(StringEncoding::RawBytes, StringRole::TrailingSlack),
            });
            p.mask_spans.push(MaskSpan {
                start,
                end,
                personal: false,
            });
            p.at = end;
            break;
        }

        p.stream = StreamGraph::default();
        stream_count += 1;
        prev_ended_cleanly = false;
        while p.at < data.len() {
            let (kind, _) = p.record(0, None)?;
            if kind == MESSAGE_END {
                prev_ended_cleanly = true;
                break;
            }
        }
        if !prev_ended_cleanly {
            return Err(invalid(
                p.at,
                "truncated MS-NRBF stream (missing MessageEnd)",
            ));
        }
        p.resolve_stream_strings()?;
    }

    if stream_count == 0 {
        return Err(invalid(0, "empty QualResult.bin"));
    }

    let parsed = ParsedFile {
        len: data.len(),
        spans: p.spans,
        mask_spans: p.mask_spans,
        text_spans: Vec::new(),
    };
    parsed.verify_full_coverage()?;
    Ok(parsed)
}

impl<'a> Parser<'a> {
    fn push_span(&mut self, start: usize, end: usize, kind: FieldKind) -> usize {
        if start < end {
            if let Some(last) = self.spans.last_mut()
                && last.end == start
                && last.kind == kind
                && matches!(kind, FieldKind::Fixed | FieldKind::Number)
            {
                last.end = end;
                return self.spans.len() - 1;
            }
            self.spans.push(ByteSpan { start, end, kind });
            self.spans.len() - 1
        } else {
            usize::MAX
        }
    }

    fn take(&mut self, n: usize, kind: FieldKind) -> Result<Range<usize>> {
        let end = self
            .at
            .checked_add(n)
            .filter(|&e| e <= self.data.len())
            .ok_or_else(|| invalid(self.at, "unexpected EOF inside record"))?;
        let r = self.at..end;
        self.at = end;
        self.push_span(r.start, r.end, kind);
        Ok(r)
    }

    fn u8(&mut self, kind: FieldKind) -> Result<u8> {
        let r = self.take(1, kind)?;
        Ok(self.data[r.start])
    }

    fn i32(&mut self, kind: FieldKind) -> Result<i32> {
        let r = self.take(4, kind)?;
        let mut b = [0u8; 4];
        b.copy_from_slice(&self.data[r]);
        Ok(i32::from_le_bytes(b))
    }

    fn count(&mut self) -> Result<usize> {
        let at = self.at;
        usize::try_from(self.i32(FieldKind::Fixed)?)
            .map_err(|_| invalid(at, "negative MS-NRBF count"))
    }

    /// Reads an MS-NRBF 7-bit length-prefixed UTF-8 string, recording its length prefix as
    /// [`FieldKind::Fixed`] and its text payload with `role`.
    fn lps(&mut self, role: StringRole) -> Result<(Range<usize>, usize, &'a str)> {
        let len_start = self.at;
        let mut n = 0usize;
        let mut done = false;
        for shift in (0..35).step_by(7) {
            let b = self.u8(FieldKind::Fixed)?;
            n |= usize::from(b & 0x7f) << shift;
            if b < 0x80 {
                done = true;
                break;
            }
        }
        if !done {
            return Err(invalid(
                len_start,
                "string length prefix exceeds five bytes",
            ));
        }
        let end = self
            .at
            .checked_add(n)
            .filter(|&e| e <= self.data.len())
            .ok_or_else(|| invalid(self.at, "string extends past EOF"))?;
        let text_range = self.at..end;
        self.at = end;
        let text = std::str::from_utf8(&self.data[text_range.clone()])
            .map_err(|e| invalid(text_range.start, format!("invalid UTF-8 string: {e}")))?;
        let span_idx = if text_range.is_empty() {
            usize::MAX
        } else {
            self.spans.push(ByteSpan {
                start: text_range.start,
                end: text_range.end,
                kind: FieldKind::String(StringEncoding::Utf8, role),
            });
            self.spans.len() - 1
        };
        Ok((text_range, span_idx, text))
    }

    fn meta_text(&mut self, role: StringRole) -> Result<Rc<str>> {
        let (r, _, s) = self.lps(role)?;
        if crate::document::contains_han(s) || contains_windows_path(s) {
            return Err(invalid(
                r.start,
                format!("unexpected localized or path text in metadata string {s:?}"),
            ));
        }
        Ok(Rc::from(s))
    }

    fn primitive(&mut self, kind: u8, owner: Option<(Rc<str>, Rc<str>)>) -> Result<ValueNode> {
        match kind {
            1 => {
                let r = self.take(1, FieldKind::Number)?;
                if self.data[r.start] > 1 {
                    return Err(invalid(r.start, "Boolean primitive is neither 0 nor 1"));
                }
                Ok(ValueNode::Other)
            }
            2 | 10 => {
                self.take(1, FieldKind::Number)?;
                Ok(ValueNode::Other)
            }
            7 | 14 => {
                self.take(2, FieldKind::Number)?;
                Ok(ValueNode::Other)
            }
            8 => {
                let v = self.i32(FieldKind::Number)?;
                Ok(ValueNode::Int32(v))
            }
            11 | 15 => {
                self.take(4, FieldKind::Number)?;
                Ok(ValueNode::Other)
            }
            6 | 9 | 12 | 13 | 16 => {
                self.take(8, FieldKind::Number)?;
                Ok(ValueNode::Other)
            }
            17 => Ok(ValueNode::Other),
            3 => Err(invalid(
                self.at,
                "unexpected Char primitive in QualResult.bin",
            )),
            5 | 18 => {
                let (text, span_idx, _) = self.lps(StringRole::VendorCode)?;
                let idx = self.stream.strings.len();
                self.stream.strings.push(RecordedString {
                    text,
                    span_idx,
                    direct_owner: owner,
                });
                Ok(ValueNode::StringIdx(idx))
            }
            _ => Err(invalid(self.at, format!("unknown primitive type {kind}"))),
        }
    }

    fn additional(&mut self, binary: u8) -> Result<u8> {
        match binary {
            0 | 7 => self.u8(FieldKind::Fixed),
            3 => {
                self.type_name(KNOWN_SYSTEM_TYPES)?;
                Ok(0)
            }
            4 => {
                self.type_name(KNOWN_TYPES)?;
                self.i32(FieldKind::Fixed)?;
                Ok(0)
            }
            1 | 2 | 5 | 6 => Ok(0),
            _ => Err(invalid(self.at, format!("unknown binary type {binary}"))),
        }
    }

    /// The class name a member's type names (binary type 3 or 4), which must be one of `known`, as a file that
    /// names any other is not read, and the cleaner types the name as a closed constant.
    fn type_name(&mut self, known: &[&str]) -> Result<()> {
        let at = self.at;
        let name = self.meta_text(StringRole::ClassName)?;
        if known.binary_search(&name.as_ref()).is_err() {
            return Err(invalid(at, "unknown QualResult.bin member type"));
        }
        Ok(())
    }

    fn read_class(&mut self, typed: bool, has_lib: bool) -> Result<(i32, Rc<ClassDef>)> {
        let id = self.i32(FieldKind::Fixed)?;
        let name = self.meta_text(StringRole::ClassName)?;
        if KNOWN_CLASSES.binary_search(&name.as_ref()).is_err() {
            return Err(invalid(
                self.at,
                format!("unknown QualResult.bin class {name:?}"),
            ));
        }
        let n = self.count()?;
        if n > self.data.len() - self.at {
            return Err(invalid(
                self.at,
                "class declares more members than bytes left",
            ));
        }
        let mut members = Vec::with_capacity(n);
        for _ in 0..n {
            let at = self.at;
            let member = self.meta_text(StringRole::MemberName)?;
            if !is_known_member(&name, &member) {
                return Err(invalid(
                    at,
                    format!("unknown member of QualResult.bin class {name:?}"),
                ));
            }
            members.push(member);
        }
        let types = if typed {
            let mut bts = Vec::with_capacity(n);
            for _ in 0..n {
                bts.push(self.u8(FieldKind::Fixed)?);
            }
            let mut full = Vec::with_capacity(n);
            for b in bts {
                full.push((b, self.additional(b)?));
            }
            Some(full)
        } else {
            None
        };
        if has_lib {
            self.i32(FieldKind::Fixed)?;
        }
        Ok((
            id,
            Rc::new(ClassDef {
                name,
                members,
                types,
            }),
        ))
    }

    fn read_values(
        &mut self,
        class: &Rc<ClassDef>,
        depth: usize,
    ) -> Result<Vec<(Rc<str>, ValueNode)>> {
        let mut fields = Vec::with_capacity(class.members.len());
        for (i, member) in class.members.iter().enumerate() {
            let val = match class.types.as_ref().map(|t| t[i]) {
                Some((0, kind)) => {
                    self.primitive(kind, Some((class.name.clone(), member.clone())))?
                }
                _ => {
                    let (_, node) =
                        self.record(depth + 1, Some((class.name.clone(), member.clone())))?;
                    node
                }
            };
            fields.push((member.clone(), val));
        }
        Ok(fields)
    }

    fn read_items(
        &mut self,
        arr_id: i32,
        n: usize,
        binary: u8,
        prim: u8,
        depth: usize,
    ) -> Result<Option<Vec<ValueNode>>> {
        if binary == 0 {
            if matches!(prim, 3 | 10 | 17) {
                return Err(invalid(
                    self.at,
                    format!("unexpected primitive array element type {prim}"),
                ));
            }
            if prim == 2 {
                let r = self.take(n, FieldKind::NumericArray)?;
                self.stream.byte_arrays.insert(arr_id, r);
                return Ok(None);
            }
            if let Some(elem_sz) = fixed_primitive_size(prim) {
                let total = n
                    .checked_mul(elem_sz)
                    .ok_or_else(|| invalid(self.at, "numeric array byte size overflow"))?;
                let r = self.take(total, FieldKind::NumericArray)?;
                if prim == 1 && self.data[r.clone()].iter().any(|&b| b > 1) {
                    return Err(invalid(r.start, "Boolean[] element is neither 0 nor 1"));
                }
                return Ok(None);
            }
            for _ in 0..n {
                self.primitive(prim, None)?;
            }
            return Ok(None);
        }

        let mut items = Vec::with_capacity(n.min(4096));
        let mut k = 0usize;
        while k < n {
            let at = self.at;
            let (kind, node) = self.record(depth + 1, None)?;
            match kind {
                OBJECT_NULL_MULTIPLE_256 => {
                    let nulls = usize::from(self.data[at + 1]);
                    items.resize_with(items.len() + nulls, || ValueNode::Other);
                    k += nulls;
                }
                OBJECT_NULL_MULTIPLE => {
                    let mut b = [0u8; 4];
                    b.copy_from_slice(&self.data[at + 1..at + 5]);
                    let nulls = usize::try_from(i32::from_le_bytes(b))
                        .map_err(|_| invalid(at, "negative ObjectNullMultiple count"))?;
                    items.resize_with(items.len() + nulls, || ValueNode::Other);
                    k += nulls;
                }
                _ => {
                    items.push(node);
                    k += 1;
                }
            }
        }
        Ok(Some(items))
    }

    fn record(
        &mut self,
        depth: usize,
        direct_owner: Option<(Rc<str>, Rc<str>)>,
    ) -> Result<(u8, ValueNode)> {
        if depth > MAX_DEPTH {
            return Err(invalid(self.at, "MS-NRBF nesting depth exceeded"));
        }
        let at = self.at;
        let kind = self.u8(FieldKind::Fixed)?;
        let node = match kind {
            0 => {
                self.take(16, FieldKind::Fixed)?;
                ValueNode::Other
            }
            1 => {
                let id = self.i32(FieldKind::Fixed)?;
                let of = self.i32(FieldKind::Fixed)?;
                let class = self.stream.classes.get(&of).cloned().ok_or_else(|| {
                    invalid(at, format!("ClassWithId references unknown metadata {of}"))
                })?;
                self.stream.classes.insert(id, class.clone());
                let fields = self.read_values(&class, depth)?;
                self.stream.objects.insert(
                    id,
                    ObjNode {
                        class_name: class.name.clone(),
                        fields,
                    },
                );
                ValueNode::Ref(id)
            }
            2..=5 => {
                let (id, class) = self.read_class(kind >= 4, kind == 3 || kind == 5)?;
                self.stream.classes.insert(id, class.clone());
                let fields = self.read_values(&class, depth)?;
                self.stream.objects.insert(
                    id,
                    ObjNode {
                        class_name: class.name.clone(),
                        fields,
                    },
                );
                ValueNode::Ref(id)
            }
            6 => {
                let id = self.i32(FieldKind::Fixed)?;
                let (text, span_idx, _) = self.lps(StringRole::VendorCode)?;
                let idx = self.stream.strings.len();
                self.stream.strings.push(RecordedString {
                    text,
                    span_idx,
                    direct_owner,
                });
                self.stream.str_objs.insert(id, idx);
                ValueNode::StringIdx(idx)
            }
            7 => {
                let id = self.i32(FieldKind::Fixed)?;
                let shape = self.u8(FieldKind::Fixed)?;
                let rank = self.count()?;
                if rank > 32 {
                    return Err(invalid(at, "BinaryArray rank exceeds 32"));
                }
                let mut n = 1usize;
                for _ in 0..rank {
                    n = n
                        .checked_mul(self.count()?)
                        .ok_or_else(|| invalid(at, "BinaryArray element count overflow"))?;
                }
                if matches!(shape, 3..=5) {
                    self.take(4 * rank, FieldKind::Fixed)?;
                }
                let binary = self.u8(FieldKind::Fixed)?;
                let prim = self.additional(binary)?;
                if let Some(items) = self.read_items(id, n, binary, prim, depth)? {
                    self.stream.arrays.insert(id, items);
                }
                ValueNode::Ref(id)
            }
            8 => {
                let prim = self.u8(FieldKind::Fixed)?;
                self.primitive(prim, direct_owner)?
            }
            9 => {
                let id_ref = self.i32(FieldKind::Fixed)?;
                ValueNode::Ref(id_ref)
            }
            10 | MESSAGE_END => ValueNode::Other,
            12 => {
                self.i32(FieldKind::Fixed)?;
                let (r, _, lib_name) = self.lps(StringRole::AssemblyName)?;
                if KNOWN_LIBRARIES.binary_search(&lib_name).is_err() {
                    return Err(invalid(
                        r.start,
                        format!("unknown MS-NRBF BinaryLibrary assembly {lib_name:?}"),
                    ));
                }
                ValueNode::Other
            }
            OBJECT_NULL_MULTIPLE_256 => {
                self.u8(FieldKind::Fixed)?;
                ValueNode::Other
            }
            OBJECT_NULL_MULTIPLE => {
                self.count()?;
                ValueNode::Other
            }
            15 => {
                let id = self.i32(FieldKind::Fixed)?;
                let n = self.count()?;
                let prim = self.u8(FieldKind::Fixed)?;
                if let Some(items) = self.read_items(id, n, 0, prim, depth)? {
                    self.stream.arrays.insert(id, items);
                }
                ValueNode::Ref(id)
            }
            16 | 17 => {
                let id = self.i32(FieldKind::Fixed)?;
                let n = self.count()?;
                if let Some(items) = self.read_items(id, n, 2, 0, depth)? {
                    self.stream.arrays.insert(id, items);
                }
                ValueNode::Ref(id)
            }
            _ => return Err(invalid(at, format!("unknown MS-NRBF record type {kind}"))),
        };
        Ok((kind, node))
    }

    /// Resolves every string in `self.stream` through the object graph and key-aware containers,
    /// updates its `ByteSpan` role, validates vendor/numeric invariants, and emits `MaskSpan`s.
    fn resolve_stream_strings(&mut self) -> Result<()> {
        let mut roles: Vec<Option<StringRole>> = vec![None; self.stream.strings.len()];
        let mut vendor_owners: Vec<Vec<(Rc<str>, Rc<str>)>> =
            vec![Vec::new(); self.stream.strings.len()];
        let mut unit_dict_arrays: HashSet<i32> = HashSet::new();
        let assign = |roles: &mut [Option<StringRole>], idx: usize, role: StringRole| {
            roles[idx] = Some(match roles[idx] {
                Some(prev) => prev.max(role),
                None => role,
            });
        };

        fn resolve_str(v: &ValueNode, stream: &StreamGraph) -> Option<usize> {
            match v {
                ValueNode::StringIdx(i) => Some(*i),
                ValueNode::Ref(id) => stream.str_objs.get(id).copied(),
                _ => None,
            }
        }
        fn resolve_str_text<'b>(
            v: &ValueNode,
            stream: &StreamGraph,
            data: &'b [u8],
        ) -> Option<&'b str> {
            let idx = resolve_str(v, stream)?;
            std::str::from_utf8(&data[stream.strings[idx].text.clone()]).ok()
        }
        fn resolve_obj<'b>(v: &ValueNode, stream: &'b StreamGraph) -> Option<&'b ObjNode> {
            match v {
                ValueNode::Ref(id) => stream.objects.get(id),
                _ => None,
            }
        }
        fn resolve_arr<'b>(v: &ValueNode, stream: &'b StreamGraph) -> Option<&'b [ValueNode]> {
            match v {
                ValueNode::Ref(id) => stream.arrays.get(id).map(Vec::as_slice),
                _ => None,
            }
        }

        for obj in self.stream.objects.values() {
            let cname = obj.class_name.as_ref();

            if cname == "Agilent.MassSpectrometry.DataAnalysis.UnitDictionary"
                && let Some(ValueNode::Ref(arr_id)) = obj.get("data")
            {
                unit_dict_arrays.insert(*arr_id);
            }

            if cname == RAVD_CLASS {
                for (m, v) in &obj.fields {
                    if let Some(suffix) = m.strip_prefix("ResultAttributeValueDictionaryKey") {
                        let val_member = format!("ResultAttributeValueDictionaryValue{suffix}");
                        let Some(vnode) = obj.get(&val_member) else {
                            continue;
                        };
                        let Some(str_idx) = resolve_str(vnode, &self.stream) else {
                            continue;
                        };
                        let attr_id = resolve_obj(v, &self.stream)
                            .and_then(|kobj| kobj.get("value__"))
                            .and_then(|val| match val {
                                ValueNode::Int32(n) => Some(*n),
                                _ => None,
                            })
                            .ok_or_else(|| {
                                invalid(
                                    self.stream.strings[str_idx].text.start,
                                    "ResultAttributeValueDictionary string key is not an enum int32",
                                )
                            })?;
                        let role = match attr_id {
                            23 => StringRole::LabTyped,
                            2 => {
                                let val_text = std::str::from_utf8(
                                    &self.data[self.stream.strings[str_idx].text.clone()],
                                )
                                .unwrap_or("");
                                if !matches!(
                                    val_text,
                                    "" | "Spectrum Extraction"
                                        | "FindByFormula"
                                        | "FindByAutoMSMS"
                                        | "FindByMolecularFeature"
                                        | "FindByTargetedMSMS"
                                ) {
                                    return Err(invalid(
                                        self.stream.strings[str_idx].text.start,
                                        format!(
                                            "unknown ResultAttributeValueDictionary algorithm {val_text:?}"
                                        ),
                                    ));
                                }
                                StringRole::VendorCode
                            }
                            138 => StringRole::NumericLabel,
                            _ => {
                                return Err(invalid(
                                    self.stream.strings[str_idx].text.start,
                                    format!(
                                        "unknown ResultAttributeValueDictionary string key {attr_id}"
                                    ),
                                ));
                            }
                        };
                        assign(&mut roles, str_idx, role);
                    }
                }
                continue;
            }

            if cname == DATAITEM_CLASS
                && let (Some(k_arr), Some(v_arr)) = (
                    obj.get("m_xmlAttrKeyValueKey")
                        .and_then(|v| resolve_arr(v, &self.stream)),
                    obj.get("m_xmlAttrKeyValueValue")
                        .and_then(|v| resolve_arr(v, &self.stream)),
                )
            {
                if k_arr.len() != v_arr.len() {
                    return Err(invalid(
                        self.at,
                        "DataItem m_xmlAttrKeyValueKey/Value length mismatch",
                    ));
                }
                for (k_node, v_node) in k_arr.iter().zip(v_arr) {
                    let key_opt = resolve_str_text(k_node, &self.stream, self.data);
                    if let Some(k_idx) = resolve_str(k_node, &self.stream) {
                        let key = key_opt.unwrap_or("");
                        if key != "DI_ATTR_ANALYSIS_PATH"
                            && SAFE_DATAITEM_ATTR_KEYS.binary_search(&key).is_err()
                        {
                            return Err(invalid(
                                self.stream.strings[k_idx].text.start,
                                format!("unknown DataItem xmlAttr key {key:?}"),
                            ));
                        }
                        assign(&mut roles, k_idx, StringRole::VendorCode);
                    }
                    if let Some(v_idx) = resolve_str(v_node, &self.stream) {
                        let key = key_opt.ok_or_else(|| {
                            invalid(
                                self.stream.strings[v_idx].text.start,
                                "DataItem xmlAttr value has non-string key",
                            )
                        })?;
                        let role = if key == "DI_ATTR_ANALYSIS_PATH" {
                            StringRole::Path
                        } else if SAFE_DATAITEM_ATTR_KEYS.binary_search(&key).is_ok() {
                            let val_text = std::str::from_utf8(
                                &self.data[self.stream.strings[v_idx].text.clone()],
                            )
                            .unwrap_or("");
                            if !is_valid_dataitem_safe_value(key, val_text) {
                                return Err(invalid(
                                    self.stream.strings[v_idx].text.start,
                                    format!(
                                        "unexpected value {val_text:?} for DataItem xmlAttr key {key:?}"
                                    ),
                                ));
                            }
                            StringRole::VendorCode
                        } else {
                            return Err(invalid(
                                self.stream.strings[v_idx].text.start,
                                format!("unknown DataItem xmlAttr key {key:?}"),
                            ));
                        };
                        assign(&mut roles, v_idx, role);
                    }
                }
            }

            if cname == STRING_PARAM_CLASS {
                let usage_key = obj
                    .get("m_usageKey")
                    .or_else(|| obj.get("Parameter+m_usageKey"))
                    .and_then(|v| resolve_str_text(v, &self.stream, self.data))
                    .unwrap_or("");
                let role = match usage_key {
                    "CefPath" | "DatabasePath" | "RTToRICalibrationFile" => StringRole::Path,
                    _ => {
                        return Err(invalid(
                            self.at,
                            format!("unknown StringParameter usageKey {usage_key:?}"),
                        ));
                    }
                };
                for member in ["m_value", "m_defaultValue"] {
                    if let Some(idx) = obj.get(member).and_then(|v| resolve_str(v, &self.stream)) {
                        assign(&mut roles, idx, role);
                    }
                }
            }

            if cname == STRING_COLL_PARAM_CLASS {
                let usage_key = obj
                    .get("m_usageKey")
                    .or_else(|| obj.get("Parameter+m_usageKey"))
                    .and_then(|v| resolve_str_text(v, &self.stream, self.data))
                    .unwrap_or("");
                let role = match usage_key {
                    "LibraryPaths" | "TargetSource" => StringRole::Path,
                    "AutomationScripts" | "SpecifiedFormulas" => StringRole::LabTyped,
                    _ => {
                        return Err(invalid(
                            self.at,
                            format!("unknown StringCollectionParameter usageKey {usage_key:?}"),
                        ));
                    }
                };
                for member in ["m_value", "m_defaultValue"] {
                    let Some(core_list) = obj
                        .get(member)
                        .and_then(|v| resolve_obj(v, &self.stream))
                        .filter(|o| o.class_name.as_ref() == CORELIST_STRING_CLASS)
                    else {
                        continue;
                    };
                    let Some(list_obj) = core_list
                        .get("CoreList<T>+m_list")
                        .and_then(|v| resolve_obj(v, &self.stream))
                        .filter(|o| o.class_name.as_ref() == LIST_STRING_CLASS)
                    else {
                        continue;
                    };
                    let Some(items) = list_obj
                        .get("_items")
                        .and_then(|v| resolve_arr(v, &self.stream))
                    else {
                        continue;
                    };
                    for item in items {
                        if let Some(idx) = resolve_str(item, &self.stream) {
                            assign(&mut roles, idx, role);
                        }
                    }
                }
            }

            for (m, v) in &obj.fields {
                let member = m.as_ref();
                if cname == STRING_PARAM_CLASS && matches!(member, "m_value" | "m_defaultValue") {
                    continue;
                }
                let Some(idx) = resolve_str(v, &self.stream) else {
                    continue;
                };
                let Some(role) = direct_member_role(cname, member) else {
                    return Err(invalid(
                        self.stream.strings[idx].text.start,
                        format!("unknown QualResult.bin string field {cname}::{member}"),
                    ));
                };
                if role == StringRole::VendorCode {
                    vendor_owners[idx].push((obj.class_name.clone(), m.clone()));
                }
                assign(&mut roles, idx, role);
            }
        }

        for (&arr_id, range) in &self.stream.byte_arrays {
            if !unit_dict_arrays.contains(&arr_id) {
                return Err(invalid(
                    range.start,
                    "unexpected byte[] outside UnitDictionary::data in QualResult.bin",
                ));
            }
            if range.len() > 32 {
                return Err(invalid(
                    range.start,
                    "UnitDictionary::data byte[] exceeds 32 bytes in QualResult.bin",
                ));
            }
            if self.data[range.clone()].iter().any(|&b| b >= 0x30) {
                return Err(invalid(
                    range.start,
                    "unexpected byte value in UnitDictionary::data in QualResult.bin",
                ));
            }
        }

        for (idx, s) in self.stream.strings.iter().enumerate() {
            if roles[idx].is_none()
                && let Some((ref cname, ref member)) = s.direct_owner
                && let Some(role) = direct_member_role(cname, member)
            {
                if role == StringRole::VendorCode {
                    vendor_owners[idx].push((cname.clone(), member.clone()));
                }
                assign(&mut roles, idx, role);
            }
        }

        for (idx, s) in self.stream.strings.iter().enumerate() {
            let role = roles[idx].ok_or_else(|| {
                invalid(
                    s.text.start,
                    "unowned string in QualResult.bin MS-NRBF stream",
                )
            })?;
            if s.span_idx != usize::MAX {
                self.spans[s.span_idx].kind = FieldKind::String(StringEncoding::Utf8, role);
            }
            if s.text.is_empty() {
                continue;
            }
            let text = std::str::from_utf8(&self.data[s.text.clone()])
                .map_err(|e| invalid(s.text.start, format!("invalid UTF-8 string: {e}")))?;
            match role {
                StringRole::VendorCode => {
                    if crate::document::contains_han(text) || contains_windows_path(text) {
                        return Err(invalid(
                            s.text.start,
                            "unexpected localized or path text in vendor QualResult.bin string",
                        ));
                    }
                    for (owner_class, owner_member) in &vendor_owners[idx] {
                        if !is_valid_qual_vendor_value(owner_class, owner_member, text) {
                            return Err(invalid(
                                s.text.start,
                                format!(
                                    "unexpected vendor value {text:?} in {owner_class}::{owner_member}"
                                ),
                            ));
                        }
                    }
                }
                StringRole::NumericLabel => {
                    if !is_numeric_peak_label(text) {
                        return Err(invalid(
                            s.text.start,
                            "unexpected non-numeric text in ResultAttribute peak label",
                        ));
                    }
                }
                StringRole::LocalizedVendor => {
                    return Err(invalid(
                        s.text.start,
                        "unexpected LocalizedVendor role in QualResult.bin",
                    ));
                }
                _ => {}
            }
            if role.should_mask(text) {
                self.mask_spans.push(MaskSpan {
                    start: s.text.start,
                    end: s.text.end,
                    personal: role.is_personal(),
                });
            }
        }
        Ok(())
    }
}

/// Whether `class` declares a member `member` in a MassHunter `QualResult.bin`: one in `KNOWN_CLASS_MEMBERS`, or
/// a `ResultAttributeValueDictionary` entry's numbered key or value. A member name is the vendor's .NET field name,
/// so the cleaner types it as a closed constant, and a file that declares any other is not read.
fn is_known_member(class: &str, member: &str) -> bool {
    if class == "Agilent.MassSpectrometry.DataAnalysis.ResultAttributeValueDictionary"
        && crate::written::pattern!(
            regex::Regex,
            r"^ResultAttributeValueDictionary(?:Key|Value)(?:0|[1-9][0-9]{0,5})$"
        )
        .is_match(member)
    {
        return true;
    }
    KNOWN_CLASS_MEMBERS
        .binary_search_by(|(c, _)| (*c).cmp(class))
        .is_ok_and(|i| KNOWN_CLASS_MEMBERS[i].1.binary_search(&member).is_ok())
}

fn fixed_primitive_size(kind: u8) -> Option<usize> {
    match kind {
        1 | 2 | 10 => Some(1),
        7 | 14 => Some(2),
        8 | 11 | 15 => Some(4),
        6 | 9 | 12 | 13 | 16 => Some(8),
        _ => None,
    }
}

/// Validates formatted numeric peak labels stored in `ResultAttributeValueDictionary` under key 138
/// (for example `"192.9861"`, `"1.645"`, `"* 12.400"`).
fn is_numeric_peak_label(s: &str) -> bool {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return true;
    }
    let body = trimmed.strip_prefix('*').map_or(trimmed, str::trim_start);
    !body.is_empty()
        && body
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'+' | b'-' | b'e' | b'E' | b','))
}

/// Validates values stored under safe `DataItem.m_xmlAttrKeyValueKey` entries against their closed
/// enum, boolean, or signed-integer domains.
fn is_valid_dataitem_safe_value(key: &str, value: &str) -> bool {
    if value.is_empty() {
        return true;
    }
    match key {
        "DI_ATTR_FindCompoundsResult"
        | "DI_ATTR_IS_EXHIBIT_ON"
        | "DI_ATTR_IS_HIGHLIGHTED"
        | "DI_ATTR_IS_LEAF"
        | "DI_ATTR_IS_VISIBLE"
        | "DI_ATTR_PEAKS_HIGHLIGHTED"
        | "DI_ATTR_PLOT_ANCHORED"
        | "DI_ATTR_PROFILE_MASS_SPECTRUM"
        | "DI_ATTR_SAVE_NEEDED"
        | "EmptyPlot"
        | "MSData"
        | "ManufacturedPlot"
        | "SupportsSpectrumExtraction"
        | "TOFSpectrum" => matches!(value, "True" | "False" | "true" | "false"),
        "DI_ATTR_DATA_SOURCE_ID"
        | "DI_ATTR_ID"
        | "DI_ATTR_RPT_SOURCE_ITEM_ID"
        | "DI_ATTR_SOURCE_ITEM_ID"
        | "DI_ATTR_SOURCE_SUB_ID" => value.parse::<i64>().is_ok(),
        "DI_ATTR_CHECK_MARK_STATE" => matches!(value, "Checked" | "None" | "Unchecked"),
        "DI_ATTR_GROUP" => matches!(
            value,
            "Analyses"
                | "BackgroundSpectrum"
                | "Compounds"
                | "Temporary"
                | "UserChromatogram"
                | "UserSpectrum"
        ),
        "DI_ATTR_TYPE" => matches!(
            value,
            "Analysis" | "Category" | "Chromatogram" | "Compound" | "Spectrum"
        ),
        "SpecType" => matches!(
            value,
            "TofMassSpectrum" | "MassSpectrum" | "UvSpectrum" | "EicSpectrum"
        ),
        _ => false,
    }
}

/// Closed table mapping `(class_name, member_name)` to its semantic [`StringRole`] for every
/// directly owned string member in MassHunter `QualResult.bin`.
fn direct_member_role(class: &str, member: &str) -> Option<StringRole> {
    if class == KVP_DATAVIEW_STRING && member == "value" {
        return Some(StringRole::LabTyped);
    }
    if (class == KVP_STRING_IPARAM || class == KVP_STRING_INT32) && member == "key" {
        return Some(StringRole::VendorCode);
    }

    if KNOWN_PARAM_AND_PSET_CLASSES.binary_search(&class).is_ok() {
        let bare = member
            .strip_prefix("Parameter+")
            .or_else(|| member.strip_prefix("ParameterSet+"))
            .or_else(|| member.strip_prefix("PSetSmoothing+"))
            .unwrap_or(member);
        match bare {
            "m_displayName" | "m_validationMessage" => return Some(StringRole::LabTyped),
            "m_usageKey" | "m_recommendedFormat" => return Some(StringRole::VendorCode),
            _ => {}
        }
    }

    match (class, member) {
        (
            "Agilent.MassSpectrometry.DataAnalysis.XYProcessingHistory",
            "m_userName" | "m_operator" | "m_analyst" | "m_login",
        ) => Some(StringRole::Person),

        ("Agilent.MassSpectrometry.DataAnalysis.AcqDataSource", "DataSource+m_sourcePath")
        | (
            "Agilent.MassSpectrometry.DataAnalysis.Qualitative.QualAnalysisResult",
            "m_lastUsedMethod",
        )
        | (
            "Agilent.MassSpectrometry.DataAnalysis.Qualitative.PSetQualWorkflowSettings",
            "<LastUsedCalibrationPath>k__BackingField" | "<LastUsedLibPath>k__BackingField",
        ) => Some(StringRole::Path),

        (
            "Agilent.MassSpectrometry.DataAnalysis.AcqDataSource",
            "m_dataDirName"
            | "m_batchDirName"
            | "DataSource+m_sourceName"
            | "DataSource+m_sourceTitle",
        )
        | ("Agilent.MassSpectrometry.DataAnalysis.Qualitative.DataItem", "Description")
        | (
            "Agilent.MassSpectrometry.DataAnalysis.Qualitative.QualFXData",
            "m_compoundLabel" | "m_shortTitle",
        )
        | (
            "Agilent.MassSpectrometry.DataAnalysis.MSChromatogram"
            | "Agilent.MassSpectrometry.DataAnalysis.Chromatogram"
            | "Agilent.MassSpectrometry.DataAnalysis.TofSpectrum",
            "XYDataBase+m_title"
            | "XYDataBase+m_compoundLabel"
            | "XYDataBase+m_shortTitle"
            | "XYDataBase+m_subYValueLabel",
        )
        | ("Agilent.MassSpectrometry.DataAnalysis.TofSpectrum", "m_SpeciesForProductIonSpectra")
        | ("Agilent.MassSpectrometry.DataAnalysis.TextAnnotation", "m_text")
        | (
            "Agilent.MassSpectrometry.DataAnalysis.PlotPreferences",
            "m_xAxisLabel" | "m_yAxisLabel" | "m_xAxisUnitLabel" | "m_yAxisUnitLabel",
        )
        | (
            "Agilent.MassSpectrometry.DataAnalysis.BDAChromFilter",
            "m_description" | "m_SignalName" | "m_SignalDescription",
        )
        | (
            "Agilent.MassSpectrometry.DataAnalysis.ChromDescription",
            "m_signalName" | "m_signalDescription",
        )
        | (
            "Agilent.MassSpectrometry.DataAnalysis.MSChromDescription",
            "ChromDescription+m_signalName" | "ChromDescription+m_signalDescription",
        )
        | (
            "Agilent.MassSpectrometry.DataAnalysis.ChromPeakList`1[[Agilent.MassSpectrometry.DataAnalysis.ChromPeak, CoreTypes, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]"
            | "Agilent.MassSpectrometry.DataAnalysis.ChromPeakList`1[[Agilent.MassSpectrometry.DataAnalysis.MsChromPeak, CoreTypes, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]",
            "ChromPeakList+m_lastErrorMessage",
        ) => Some(StringRole::LabTyped),

        ("Agilent.MassSpectrometry.DataAnalysis.AcqDataSource", "m_deviceName")
        | (
            "Agilent.MassSpectrometry.DataAnalysis.AlgorithmInfo",
            "m_Author" | "m_Name" | "m_VariationName" | "m_Version",
        )
        | ("Agilent.MassSpectrometry.DataAnalysis.BDAChromFilter", "m_DeviceName")
        | ("Agilent.MassSpectrometry.DataAnalysis.BDASpecFilter", "m_DeviceName")
        | ("System.Drawing.Font", "Name")
        | ("System.UnitySerializationHolder", "Data" | "AssemblyName")
        | (
            "System.DelegateSerializationHolder+DelegateEntry",
            "type" | "assembly" | "target" | "targetTypeAssembly" | "targetTypeName" | "methodName",
        )
        | (
            "System.Reflection.MemberInfoSerializationHolder",
            "Name" | "AssemblyName" | "ClassName" | "Signature" | "Signature2",
        ) => Some(StringRole::VendorCode),

        _ => None,
    }
}

/// Validates a non-empty `StringRole::VendorCode` string in `QualResult.bin` against the closed
/// vendor vocabulary for `(class, member)`. Defaults to `false` (fail closed).
fn is_valid_qual_vendor_value(class: &str, member: &str, value: &str) -> bool {
    if class == KVP_STRING_IPARAM && member == "key" {
        return KNOWN_QUAL_USAGE_KEYS.binary_search(&value).is_ok();
    }
    if class == KVP_STRING_INT32 && member == "key" {
        return matches!(
            value,
            "Analyses" | "Chromatogram" | "CmdSetRandomDisplayColor" | "Spectrum"
        );
    }
    if KNOWN_PARAM_AND_PSET_CLASSES.binary_search(&class).is_ok() {
        let bare = member
            .strip_prefix("Parameter+")
            .or_else(|| member.strip_prefix("ParameterSet+"))
            .or_else(|| member.strip_prefix("PSetSmoothing+"))
            .unwrap_or(member);
        return match bare {
            "m_usageKey" => KNOWN_QUAL_USAGE_KEYS.binary_search(&value).is_ok(),
            "m_recommendedFormat" => matches!(value, "{0}" | "{0}: {1}"),
            _ => false,
        };
    }
    match (class, member) {
        ("Agilent.MassSpectrometry.DataAnalysis.AcqDataSource", "m_deviceName")
        | ("Agilent.MassSpectrometry.DataAnalysis.BDAChromFilter", "m_DeviceName")
        | ("Agilent.MassSpectrometry.DataAnalysis.BDASpecFilter", "m_DeviceName") => matches!(
            value,
            "QTOF" | "VWD" | "TOF" | "MS" | "DAD" | "FLD" | "RID" | "ELSD"
        ),
        ("Agilent.MassSpectrometry.DataAnalysis.AlgorithmInfo", "m_Author") => {
            value == "Agilent Technologies, Inc."
        }
        ("Agilent.MassSpectrometry.DataAnalysis.AlgorithmInfo", "m_Name") => {
            KNOWN_ALG_NAMES.binary_search(&value).is_ok()
        }
        ("Agilent.MassSpectrometry.DataAnalysis.AlgorithmInfo", "m_VariationName") => {
            KNOWN_ALG_VARIATIONS.binary_search(&value).is_ok()
        }
        ("Agilent.MassSpectrometry.DataAnalysis.AlgorithmInfo", "m_Version") => {
            KNOWN_ALG_VERSIONS.binary_search(&value).is_ok()
        }
        ("System.Drawing.Font", "Name") => matches!(
            value,
            "Arial" | "Microsoft Sans Serif" | "Tahoma" | "Segoe UI" | "Calibri"
        ),
        ("System.UnitySerializationHolder", "Data") => {
            KNOWN_UNITY_DATA.binary_search(&value).is_ok()
        }
        ("System.UnitySerializationHolder", "AssemblyName") => {
            KNOWN_UNITY_ASSEMBLIES.binary_search(&value).is_ok()
        }
        ("System.DelegateSerializationHolder+DelegateEntry", "type") => {
            KNOWN_DELEGATE_TYPES.binary_search(&value).is_ok()
        }
        ("System.DelegateSerializationHolder+DelegateEntry", "assembly") => {
            KNOWN_DELEGATE_ASSEMBLIES.binary_search(&value).is_ok()
        }
        ("System.DelegateSerializationHolder+DelegateEntry", "target") => {
            KNOWN_DELEGATE_TARGETS.binary_search(&value).is_ok()
        }
        ("System.DelegateSerializationHolder+DelegateEntry", "targetTypeAssembly") => {
            KNOWN_DELEGATE_TARGET_ASSEMBLIES
                .binary_search(&value)
                .is_ok()
        }
        ("System.DelegateSerializationHolder+DelegateEntry", "targetTypeName") => {
            KNOWN_DELEGATE_TARGET_TYPES.binary_search(&value).is_ok()
        }
        ("System.DelegateSerializationHolder+DelegateEntry", "methodName") => {
            KNOWN_DELEGATE_METHODS.binary_search(&value).is_ok()
        }
        ("System.Reflection.MemberInfoSerializationHolder", "Name") => {
            KNOWN_MEMBERINFO_NAMES.binary_search(&value).is_ok()
        }
        ("System.Reflection.MemberInfoSerializationHolder", "AssemblyName") => {
            KNOWN_MEMBERINFO_ASSEMBLIES.binary_search(&value).is_ok()
        }
        ("System.Reflection.MemberInfoSerializationHolder", "ClassName") => {
            KNOWN_MEMBERINFO_CLASSES.binary_search(&value).is_ok()
        }
        ("System.Reflection.MemberInfoSerializationHolder", "Signature") => {
            KNOWN_MEMBERINFO_SIGNATURES.binary_search(&value).is_ok()
        }
        ("System.Reflection.MemberInfoSerializationHolder", "Signature2") => {
            KNOWN_MEMBERINFO_SIGNATURES2.binary_search(&value).is_ok()
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_member_is_known_only_from_its_class_table_or_a_dictionary_entry_grammar() {
        let history = "Agilent.MassSpectrometry.DataAnalysis.XYProcessingHistory";
        let dictionary = "Agilent.MassSpectrometry.DataAnalysis.ResultAttributeValueDictionary";
        assert!(is_known_member(history, "m_userName"));
        assert!(!is_known_member(history, "m_note"));
        assert!(!is_known_member(history, "m_userName "));
        assert!(!is_known_member("Agilent.Unknown", "m_userName"));
        assert!(is_known_member(
            dictionary,
            "ResultAttributeValueDictionaryKey0"
        ));
        assert!(is_known_member(
            dictionary,
            "ResultAttributeValueDictionaryValue31"
        ));
        assert!(!is_known_member(
            dictionary,
            "ResultAttributeValueDictionaryKey01"
        ));
        assert!(!is_known_member(
            dictionary,
            "ResultAttributeValueDictionaryKeyX"
        ));
        assert!(!is_known_member(
            history,
            "ResultAttributeValueDictionaryKey0"
        ));
        assert!(KNOWN_CLASS_MEMBERS.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(
            KNOWN_CLASS_MEMBERS
                .iter()
                .all(|(c, m)| KNOWN_CLASSES.binary_search(c).is_ok()
                    && m.windows(2).all(|w| w[0] < w[1]))
        );
    }
}

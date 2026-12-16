use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use roxmltree::Node;

use crate::binary::{decode_hex, decode_utf16le, file_name, round_digits};
use crate::ole::CompoundFile;
use crate::types::{GradientStep, InstrumentMethod, VendorFormat};
use crate::xml::{elements, parse_xml, text_content, trimmed_text};

use super::is_masked;

const GUM_CONFIG_STREAM: &str = "GUMM_Information/ShimadzuLC.1/GUM.CONFIG";
const LC_METHOD_STREAM: &str = "GUMM_Information/ShimadzuLC.1/GUC.1.METHOD";
const PDA_METHOD_STREAM: &str = "GUMM_Information/ShimadzuPDA.1/PDA.1.METHOD";

pub(super) fn parse_inj_vol(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    if let Some(hex) = trimmed.strip_prefix("@FtoX@") {
        let val = f64::from(f32::from_be_bytes(hex_array(hex)?));
        return (val.is_finite() && val >= 0.0).then(|| round_digits(val, 4));
    }
    let val: f64 = trimmed.parse().ok()?;
    (val.is_finite() && val >= 0.0).then_some(val)
}

pub(super) fn parse_instrument(ole: &CompoundFile<'_>) -> String {
    ole.stream(GUM_CONFIG_STREAM)
        .and_then(|config| parse_gumm_xml(&decode_utf16le(&config)).model_name)
        .filter(|model| !is_masked(model))
        .map_or_else(
            || "Shimadzu".to_owned(),
            |model| format!("Shimadzu {model}"),
        )
}

pub(super) fn parse_method(
    ole: &CompoundFile<'_>,
    props: &BTreeMap<String, String>,
) -> InstrumentMethod {
    let mut method = InstrumentMethod::default();

    if let Some(lc_bytes) = ole.stream(LC_METHOD_STREAM) {
        let lc = parse_gumm_xml(&decode_utf16le(&lc_bytes));
        method.flow_rate_ml_min = ["PumpA_Flow", "LPGE$tflow", "ISO$aflow", "Flow"]
            .into_iter()
            .find_map(|key| lc.float(key).filter(|&f| f > 0.0))
            .map(|f| round_digits(f, 4));

        if lc.float("OVEN$use").is_none_or(|u| u > 0.0) {
            method.column_temp_c = lc
                .float("OVEN$ovent")
                .filter(|&t| t > 0.0)
                .map(|t| round_digits(t, 4));
        }

        method.wavelength_nm = lc.wavelength();

        let initial = [
            ("PumpA_BConc", "LPGE$bconc"),
            ("PumpA_CConc", "LPGE$cconc"),
            ("PumpA_DConc", "LPGE$dconc"),
        ]
        .map(|(pump, lpge)| lc.float(pump).or_else(|| lc.float(lpge)));
        method.gradient = build_gradient(initial, &lc.events);
        method.solvents = solvents(&lc, &method.gradient);
    }

    if let Some(pda_bytes) = ole.stream(PDA_METHOD_STREAM) {
        let pda = parse_gumm_xml(&decode_utf16le(&pda_bytes));
        if let Some(wl) = pda.wavelength() {
            method.wavelength_nm = Some(wl);
        }
    }

    method.name = props
        .get("methodfile")
        .map(|s| file_name(s))
        .filter(|s| !s.is_empty() && !is_masked(s))
        .map(ToOwned::to_owned);
    method.injection_volume_ul = props.get("inj_vol").and_then(|v| parse_inj_vol(v));

    method
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum UpdType {
    Decimal,
    HexF32,
    HexF64,
    Other,
}

impl UpdType {
    fn of(code: &str) -> Self {
        match code {
            "0" | "1" | "2" | "3" => Self::Decimal,
            "4" => Self::HexF32,
            "5" => Self::HexF64,
            _ => Self::Other,
        }
    }
}

pub(super) struct Upd {
    pub(super) val: String,
    pub(super) kind: Option<UpdType>,
}

impl Upd {
    fn of(node: Node<'_, '_>) -> Self {
        Self {
            val: child_text(node, "Val").unwrap_or_default().into_owned(),
            kind: child_text(node, "Type")
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(UpdType::of),
        }
    }

    fn float(&self) -> Option<f64> {
        decode_upd_float(&self.val, self.kind)
    }
}

#[derive(Clone, Copy)]
enum Pump {
    B,
    C,
    D,
}

enum Action {
    Set(Pump, f64),
    Stop,
    Other,
}

struct TimeEvent {
    time_min: f64,
    action: Action,
}

#[derive(Default)]
pub(super) struct GummData {
    pub(super) model_name: Option<String>,
    pub(super) params: BTreeMap<String, Upd>,
    events: Vec<TimeEvent>,
}

impl GummData {
    fn float(&self, key: &str) -> Option<f64> {
        self.params.get(key)?.float()
    }

    fn wavelength(&self) -> Option<f64> {
        [
            "2DCH_Wavelength#1",
            "PDA$wavelen1",
            "SPD$wavelen1",
            "DetectorA_Wavelength1",
        ]
        .into_iter()
        .find_map(|k| self.float(k))
        .filter(|&w| w > 0.0)
        .map(normalize_wavelength_nm)
    }
}

pub(super) fn parse_gumm_xml(xml: &str) -> GummData {
    let Ok(doc) = parse_xml(xml, VendorFormat::ShimadzuLcd) else {
        return GummData::default();
    };

    let model_name = elements(doc.root(), "ModelName").find_map(trimmed_text);

    let mut params = BTreeMap::new();
    for node in doc.descendants().filter(|n| {
        n.is_element() && matches!(n.tag_name().name(), "UPD" | "TPD") && !in_scl_timeprog_tpld(*n)
    }) {
        let upd = Upd::of(node);
        if upd.val.is_empty() && upd.kind.is_none() {
            continue;
        }
        let id = node.attribute("ID").unwrap_or("").to_owned();
        params.entry(id).or_insert(upd);
    }

    let events = elements(doc.root(), "TP")
        .filter(|n| n.attribute("PgN") == Some("SCL$TIMEPROG"))
        .flat_map(|tp| elements(tp, "TPLD"))
        .filter_map(parse_tpld_event)
        .collect();

    GummData {
        model_name,
        params,
        events,
    }
}

fn child_text<'a>(node: Node<'a, 'a>, tag: &str) -> Option<Cow<'a, str>> {
    node.children()
        .find(|c| c.is_element() && c.tag_name().name() == tag)
        .map(text_content)
}

fn in_scl_timeprog_tpld(node: Node<'_, '_>) -> bool {
    let Some(tpld) = node
        .ancestors()
        .skip(1)
        .find(|a| a.tag_name().name() == "TPLD")
    else {
        return false;
    };
    tpld.ancestors()
        .skip(1)
        .any(|a| a.tag_name().name() == "TP" && a.attribute("PgN") == Some("SCL$TIMEPROG"))
}

fn parse_tpld_event(tpld: Node<'_, '_>) -> Option<TimeEvent> {
    let field = |want: &str| {
        tpld.descendants()
            .rfind(|n| {
                n.is_element()
                    && matches!(n.tag_name().name(), "UPD" | "TPD")
                    && n.attribute("ID") == Some(want)
            })
            .map(Upd::of)
    };
    let time_min = field("TMPGtime")?.float()?;
    let code = field("TMPGcode")?.val.trim().parse::<i32>().ok()?;
    let value = || field("TMPGdata").and_then(|upd| upd.float()).unwrap_or(0.0);
    let action = match code {
        5 => Action::Set(Pump::B, value()),
        6 => Action::Set(Pump::C, value()),
        7 => Action::Set(Pump::D, value()),
        97 => Action::Stop,
        _ => Action::Other,
    };
    Some(TimeEvent { time_min, action })
}

fn solvents(lc: &GummData, gradient: &[GradientStep]) -> Vec<String> {
    let labels: [Option<String>; 4] = [1, 2, 3, 4].map(|n| {
        lc.params
            .get(&format!("PumpA_MobilePhaseName#{n}A"))
            .map(|upd| upd.val.trim())
            .filter(|s| !s.is_empty() && !is_masked(s))
            .map(str::to_owned)
    });
    let mut active = [false; 4];
    for step in gradient {
        let percentages = [step.a_pct(), step.b_pct, step.c_pct, step.d_pct];
        for (used, pct) in active.iter_mut().zip(percentages) {
            *used |= pct > 1e-6;
        }
    }
    let any_labeled = labels
        .iter()
        .zip(active)
        .any(|(name, used)| used && name.is_some());
    let mut seen = BTreeSet::new();
    labels
        .into_iter()
        .zip(active)
        .filter(|(_, used)| !any_labeled || *used)
        .filter_map(|(name, _)| name)
        .filter(|name| seen.insert(name.to_lowercase()))
        .collect()
}

fn build_gradient(initial: [Option<f64>; 3], events: &[TimeEvent]) -> Vec<GradientStep> {
    let is_set = |e: &TimeEvent| matches!(e.action, Action::Set(..));
    let has_conc_events = events.iter().any(is_set);
    if !has_conc_events && initial.iter().all(Option::is_none) {
        return Vec::new();
    }

    let mut pct = initial.map(|v| round_digits(v.unwrap_or(0.0), 3));
    let step = |time_min, [b_pct, c_pct, d_pct]: [f64; 3]| GradientStep {
        time_min,
        b_pct,
        c_pct,
        d_pct,
    };

    let mut steps: Vec<GradientStep> = Vec::new();
    if !events
        .first()
        .is_some_and(|e| e.time_min == 0.0 && is_set(e))
    {
        steps.push(step(0.0, pct));
    }

    for event in events {
        let time_min = round_digits(event.time_min, 3);
        match event.action {
            Action::Set(pump, value) => pct[pump as usize] = round_digits(value, 3),
            Action::Stop if has_conc_events => {
                if steps.last().is_some_and(|last| time_min > last.time_min) {
                    steps.push(step(time_min, pct));
                }
                continue;
            }
            Action::Stop | Action::Other => continue,
        }

        match steps.last_mut() {
            Some(last) if (last.time_min - time_min).abs() < 1e-6 => {
                *last = step(last.time_min, pct);
            }
            _ => steps.push(step(time_min, pct)),
        }
    }

    steps
}

fn normalize_wavelength_nm(raw: f64) -> f64 {
    if raw >= 1000.0 {
        round_digits(raw / 100.0, 2)
    } else {
        round_digits(raw, 2)
    }
}

fn decode_upd_float(val: &str, kind: Option<UpdType>) -> Option<f64> {
    let trimmed = val.trim();
    if trimmed.is_empty() {
        return None;
    }
    match kind {
        Some(UpdType::HexF32) => le_hex_f32(trimmed).or_else(|| trimmed.parse().ok()),
        Some(UpdType::HexF64) => le_hex_f64(trimmed).or_else(|| trimmed.parse().ok()),
        Some(UpdType::Decimal) => trimmed.parse().ok(),
        None | Some(UpdType::Other) => match trimmed.len() {
            8 if looks_like_hex_float(trimmed) => le_hex_f32(trimmed),
            16 if looks_like_hex_float(trimmed) => le_hex_f64(trimmed),
            _ => trimmed.parse().ok(),
        },
    }
    .filter(|v| v.is_finite())
}

fn looks_like_hex_float(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_hexdigit())
        && (s.bytes().any(|b| b.is_ascii_alphabetic()) || s.starts_with("0000"))
}

fn hex_array<const N: usize>(s: &str) -> Option<[u8; N]> {
    decode_hex(s.as_bytes())?.try_into().ok()
}

fn le_hex_f32(s: &str) -> Option<f64> {
    hex_array(s).map(f32::from_le_bytes).map(f64::from)
}

fn le_hex_f64(s: &str) -> Option<f64> {
    hex_array(s).map(f64::from_le_bytes)
}

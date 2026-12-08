//! Integration tests for the pure-Rust ANDI Chromatography netCDF-3 (`.cdf`) reader.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use sequency_instruments::andi::document::{self, AndiDocument, Data, Numbers, Values};
use sequency_instruments::andi::{NcType, NetCdfVersion, parse_cdf, read_cdf};
use sequency_instruments::document::Source;
use sequency_instruments::{InstrumentError, Technique, VendorFormat, detect, read, read_files};

#[path = "contract/andi_writer.rs"]
mod andi_writer;
#[path = "contract/harness/mod.rs"]
#[allow(dead_code, clippy::panic)]
mod harness;
#[path = "support/netcdf_builder.rs"]
mod netcdf_builder;
use netcdf_builder::*;

/// The document `data` decodes to, without its review store.
fn read_document(data: &[u8]) -> Result<AndiDocument, InstrumentError> {
    document::read_document(data).map(|d| d.document)
}

fn build_sample_cdf1() -> Vec<u8> {
    let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
    let point_number = b.dim("point_number", 5);
    let peak_number = b.dim("peak_number", 2);
    let str32 = b.dim("_32_byte_string", 32);
    let unit_len = b.dim("_16_byte_string", 16);

    b.global_attr("sample_name", AttrSpec::Chars("RXN-042-crude"));
    b.global_attr(
        "dataset_date_time_stamp",
        AttrSpec::Chars("20260415143000+0800"),
    );
    b.global_attr("detector_name", AttrSpec::Chars("Agilent 1260 DAD 254nm"));
    b.global_attr("detector_unit", AttrSpec::Chars("mAU"));
    b.global_attr("experiment_title", AttrSpec::Chars("C18_10min_grad"));
    b.global_attr("source_file_reference", AttrSpec::Chars("042_crude.D"));

    b.add_var(
        "actual_delay_time",
        vec![],
        vec![],
        NcType::Float,
        f32_bytes(&[30.0]),
    );
    b.add_var(
        "actual_run_time_length",
        vec![],
        vec![],
        NcType::Float,
        f32_bytes(&[120.0]),
    );
    b.add_var(
        "actual_sampling_interval",
        vec![],
        vec![],
        NcType::Float,
        f32_bytes(&[30.0]),
    );
    b.add_var(
        "detector_unit",
        vec![unit_len],
        vec![],
        NcType::Char,
        fixed_strings(&["mAU"], 16),
    );
    b.add_var(
        "ordinate_values",
        vec![point_number],
        vec![],
        NcType::Float,
        f32_bytes(&[1.5, 12.0, 240.5, 18.25, 2.0]),
    );

    b.add_var(
        "peak_retention_time",
        vec![peak_number],
        vec![],
        NcType::Float,
        f32_bytes(&[90.0, 150.0]),
    );
    b.add_var(
        "peak_area",
        vec![peak_number],
        vec![],
        NcType::Float,
        f32_bytes(&[12_500.0, 37_500.0]),
    );
    b.add_var(
        "peak_area_percent",
        vec![peak_number],
        vec![],
        NcType::Float,
        f32_bytes(&[25.0, 75.0]),
    );
    b.add_var(
        "peak_height",
        vec![peak_number],
        vec![],
        NcType::Float,
        f32_bytes(&[80.0, 240.5]),
    );
    b.add_var(
        "peak_width",
        vec![peak_number],
        vec![],
        NcType::Float,
        f32_bytes(&[6.0, 9.0]),
    );
    b.add_var(
        "peak_start_time",
        vec![peak_number],
        vec![],
        NcType::Float,
        f32_bytes(&[84.0, 141.0]),
    );
    b.add_var(
        "peak_end_time",
        vec![peak_number],
        vec![],
        NcType::Float,
        f32_bytes(&[96.0, 159.0]),
    );
    b.add_var(
        "peak_name",
        vec![peak_number, str32],
        vec![],
        NcType::Char,
        fixed_strings(&["Starting Material", "Product A"], 32),
    );

    b.build()
}

#[test]
fn parses_cdf1_chromatogram_peaks_and_metadata_via_detect_and_read() {
    let bytes = build_sample_cdf1();
    assert_eq!(detect(Some("run.cdf"), &bytes), VendorFormat::AndiCdf);
    assert_eq!(detect(None, &bytes), VendorFormat::AndiCdf);

    let doc = read_document(&bytes).unwrap();
    assert!(doc.variables.iter().all(|v| v.name != "detector_unit"));
    assert!(
        doc.dropped
            .iter()
            .any(|d| d.kind == sequency_instruments::netcdf::DropKind::Unlisted)
    );
    let dataset = parse_cdf(&bytes).unwrap();
    assert_eq!(dataset.version, NetCdfVersion::Classic);
    assert_eq!(dataset.sample_name.as_deref(), Some("RXN-042-crude"));
    assert_eq!(
        dataset.acquired_at.as_deref(),
        Some("2026-04-15T14:30:00+08:00")
    );
    assert_eq!(
        dataset.detector_name.as_deref(),
        Some("Agilent 1260 DAD 254nm")
    );
    assert_eq!(dataset.experiment_title.as_deref(), Some("C18_10min_grad"));
    assert_eq!(
        dataset.source_file_reference.as_deref(),
        Some("042_crude.D")
    );
    assert_eq!(dataset.detector_unit.as_deref(), Some("mAU"));
    assert_eq!(dataset.delay_time_s, Some(30.0));
    assert_eq!(dataset.run_time_length_s, Some(120.0));
    assert_eq!(dataset.sampling_interval_s, Some(30.0));

    assert_eq!(dataset.traces.len(), 1);
    let trace = &dataset.traces[0];
    assert_eq!(trace.label, "Agilent 1260 DAD 254nm");
    assert_eq!(trace.x_unit, "min");
    assert_eq!(trace.y_unit, "mAU");
    assert_eq!(
        trace.points,
        vec![
            (0.5, 1.5),
            (1.0, 12.0),
            (1.5, 240.5),
            (2.0, 18.25),
            (2.5, 2.0),
        ]
    );

    assert_eq!(dataset.peaks.len(), 2);
    assert_eq!(dataset.peaks[0].rt_min, Some(1.5));
    assert_eq!(dataset.peaks[0].area, Some(12_500.0));
    assert_eq!(dataset.peaks[0].area_pct, Some(25.0));
    assert_eq!(dataset.peaks[0].height, Some(80.0));
    assert_eq!(dataset.peaks[0].width_min, Some(0.1));
    assert_eq!(dataset.peaks[0].start_time_min, Some(1.4));
    assert_eq!(dataset.peaks[0].end_time_min, Some(1.6));
    assert_eq!(
        dataset.peaks[0].compound.as_deref(),
        Some("Starting Material")
    );

    assert_eq!(dataset.peaks[1].rt_min, Some(2.5));
    assert_eq!(dataset.peaks[1].compound.as_deref(), Some("Product A"));

    let reading = read(Some("run.cdf"), &bytes).unwrap();
    assert_eq!(reading.technique, Technique::Hplc);
    assert_eq!(reading.vendor_format, VendorFormat::AndiCdf);
    assert_eq!(reading.sample_name.as_deref(), Some("RXN-042-crude"));
    assert_eq!(
        reading.instrument.as_deref(),
        Some("Agilent 1260 DAD 254nm")
    );
    assert_eq!(reading.method.name.as_deref(), Some("C18_10min_grad"));
    assert_eq!(reading.peaks.len(), 2);
    assert_eq!(
        reading.main_peak().and_then(|p| p.compound.as_deref()),
        Some("Product A")
    );

    let bundle_reading = read_files(&[
        ("bundle/notes.txt", b"operator note"),
        ("bundle/run.cdf", bytes.as_slice()),
    ])
    .unwrap();
    assert_eq!(bundle_reading, reading);
}

#[test]
fn parses_cdf2_record_variables_scaling_and_streaming_numrecs() {
    let mut b = NetCdfBuilder::new(NetCdfVersion::Offset64).numrecs(0xFFFF_FFFF);
    let rec_dim = b.dim("point_number", 0);
    let peak_dim = b.dim("peak_number", 2);

    b.global_attr("sample_name", AttrSpec::Chars("CDF2-Sample"));
    b.global_attr(
        "dataset_date_time_stamp",
        AttrSpec::Chars("2026-05-01T08:15:00Z"),
    );
    b.global_attr("detector_name", AttrSpec::Chars("FID-A"));
    b.global_attr("sample_injection_volume", AttrSpec::Floats(&[1.25]));
    b.global_attr("sample_amount", AttrSpec::Floats(&[12.5]));

    b.add_var(
        "actual_delay_time",
        vec![],
        vec![("units", AttrSpec::Chars("min"))],
        NcType::Float,
        f32_bytes(&[0.25]),
    );
    b.add_var(
        "actual_run_time_length",
        vec![],
        vec![("units", AttrSpec::Chars("min"))],
        NcType::Float,
        f32_bytes(&[0.75]),
    );
    b.add_var(
        "actual_sampling_interval",
        vec![],
        vec![("units", AttrSpec::Chars("min"))],
        NcType::Float,
        f32_bytes(&[0.25]),
    );

    b.add_var(
        "peak_retention_time",
        vec![peak_dim],
        vec![
            ("units", AttrSpec::Chars("min")),
            ("_FillValue", AttrSpec::Floats(&[-999.0])),
        ],
        NcType::Float,
        f32_bytes(&[0.5, -999.0]),
    );
    b.add_var(
        "peak_area",
        vec![peak_dim],
        vec![],
        NcType::Float,
        f32_bytes(&[4200.0, DEFAULT_FLOAT_FILL]),
    );
    b.add_var(
        "varian_divisor",
        vec![],
        vec![("missing_value", AttrSpec::Floats(&[-3.0]))],
        NcType::Float,
        f32_bytes(&[-3.0]),
    );
    b.add_var(
        "varian_multiplier",
        vec![],
        vec![("_FillValue", AttrSpec::Floats(&[-42.0]))],
        NcType::Float,
        f32_bytes(&[100_000.0]),
    );
    b.add_var("varian_noise", vec![], vec![], NcType::Int, i32_bytes(&[7]));

    b.add_record_var(
        "ordinate_values",
        vec![rec_dim],
        vec![
            ("units", AttrSpec::Chars("uV")),
            ("scale_factor", AttrSpec::Doubles(&[0.5])),
            ("add_offset", AttrSpec::Doubles(&[10.0])),
        ],
        NcType::Float,
        vec![
            f32_bytes(&[2.0]),
            f32_bytes(&[20.0]),
            f32_bytes(&[100.0]),
            f32_bytes(&[4.0]),
        ],
    );

    let bytes = b.build();
    assert_eq!(detect(None, &bytes), VendorFormat::AndiCdf);

    let doc = read_document(&bytes).unwrap();
    assert_eq!(doc.version, NetCdfVersion::Offset64);
    assert_eq!(doc.declared_numrecs, None);
    assert_eq!(doc.numrecs, 4);
    let global = |n: &str| &doc.globals.iter().find(|a| a.name == n).unwrap().values;
    assert_eq!(
        global("sample_injection_volume"),
        &Values::Numbers(Numbers::Floats(vec![1.25]))
    );
    assert_eq!(
        global("sample_amount"),
        &Values::Numbers(Numbers::Floats(vec![12.5]))
    );
    let var = |n: &str| doc.variables.iter().find(|v| v.name == n).unwrap();
    assert_eq!(var("varian_divisor").values(), Some(vec![None]));
    assert_eq!(
        var("varian_multiplier").values(),
        Some(vec![Some(100_000.0)])
    );
    assert_eq!(
        var("varian_noise").data,
        Data::Numbers(Numbers::Ints(vec![7]))
    );

    let reading = read_cdf(&bytes).unwrap();
    assert_eq!(reading.sample_name.as_deref(), Some("CDF2-Sample"));
    assert_eq!(reading.acquired_at.as_deref(), Some("2026-05-01T08:15:00Z"));
    assert_eq!(reading.instrument.as_deref(), Some("FID-A"));
    assert_eq!(reading.traces.len(), 1);
    let trace = &reading.traces[0];
    assert_eq!(trace.y_unit, "uV");
    assert_eq!(
        trace.points,
        vec![(0.25, 11.0), (0.5, 20.0), (0.75, 60.0), (1.0, 12.0)]
    );

    assert_eq!(reading.peaks.len(), 1);
    assert_eq!(reading.peaks[0].rt_min, Some(0.5));
    assert_eq!(reading.peaks[0].area, Some(4200.0));
}

#[test]
fn rejects_malformed_truncated_and_adversarial_cdf_inputs() {
    assert!(matches!(
        read_cdf(b""),
        Err(InstrumentError::InvalidAndi(_))
    ));
    assert!(matches!(
        read_cdf(b"CDF\x03\x00\x00\x00\x00"),
        Err(InstrumentError::InvalidAndi(_))
    ));

    let valid = build_sample_cdf1();
    for cut in 0..valid.len() {
        let res = read_cdf(&valid[..cut]);
        assert!(
            matches!(res, Err(InstrumentError::InvalidAndi(_))),
            "expected InvalidAndi when truncated to {cut}/{} bytes",
            valid.len()
        );
    }

    let mut bad_absent = Vec::new();
    bad_absent.extend_from_slice(b"CDF\x01");
    bad_absent.extend_from_slice(&0u32.to_be_bytes());
    bad_absent.extend_from_slice(&0u32.to_be_bytes());
    bad_absent.extend_from_slice(&3u32.to_be_bytes());
    assert!(matches!(
        read_cdf(&bad_absent),
        Err(InstrumentError::InvalidAndi(_))
    ));

    let mut huge_dims = Vec::new();
    huge_dims.extend_from_slice(b"CDF\x01");
    huge_dims.extend_from_slice(&0u32.to_be_bytes());
    huge_dims.extend_from_slice(&TAG_DIMENSION.to_be_bytes());
    huge_dims.extend_from_slice(&u32::MAX.to_be_bytes());
    assert!(matches!(
        read_cdf(&huge_dims),
        Err(InstrumentError::InvalidAndi(_))
    ));

    let mut bad_type = Vec::new();
    bad_type.extend_from_slice(b"CDF\x01");
    bad_type.extend_from_slice(&0u32.to_be_bytes());
    bad_type.extend_from_slice(&[0u8; 8]);
    bad_type.extend_from_slice(&TAG_ATTRIBUTE.to_be_bytes());
    bad_type.extend_from_slice(&1u32.to_be_bytes());
    write_name(&mut bad_type, "x");
    bad_type.extend_from_slice(&99u32.to_be_bytes());
    bad_type.extend_from_slice(&1u32.to_be_bytes());
    bad_type.extend_from_slice(&0u32.to_be_bytes());
    assert!(matches!(
        read_cdf(&bad_type),
        Err(InstrumentError::InvalidAndi(_))
    ));

    let mut bad_dim_id = Vec::new();
    bad_dim_id.extend_from_slice(b"CDF\x01");
    bad_dim_id.extend_from_slice(&0u32.to_be_bytes());
    bad_dim_id.extend_from_slice(&[0u8; 8]);
    bad_dim_id.extend_from_slice(&[0u8; 8]);
    bad_dim_id.extend_from_slice(&TAG_VARIABLE.to_be_bytes());
    bad_dim_id.extend_from_slice(&1u32.to_be_bytes());
    write_name(&mut bad_dim_id, "v");
    bad_dim_id.extend_from_slice(&1u32.to_be_bytes());
    bad_dim_id.extend_from_slice(&4u32.to_be_bytes());
    bad_dim_id.extend_from_slice(&[0u8; 8]);
    bad_dim_id.extend_from_slice(&5u32.to_be_bytes());
    bad_dim_id.extend_from_slice(&4u32.to_be_bytes());
    bad_dim_id.extend_from_slice(&0u32.to_be_bytes());
    assert!(matches!(
        read_cdf(&bad_dim_id),
        Err(InstrumentError::InvalidAndi(_))
    ));
}

/// The netCDF default fill of a float, which marks an element never written.
const DEFAULT_FLOAT_FILL: f32 = 9.969_21e36;

/// A file with one `ordinate_values` signal of `values`, holding `attrs`.
fn signal_cdf(values: &[f32], attrs: Vec<(&'static str, AttrSpec<'static>)>) -> Vec<u8> {
    let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
    let points = b.dim("point_number", u32::try_from(values.len()).unwrap());
    b.global_attr("detector_unit", AttrSpec::Chars("mV"));
    b.add_var(
        "actual_delay_time",
        vec![],
        vec![],
        NcType::Float,
        f32_bytes(&[0.0]),
    );
    b.add_var(
        "actual_sampling_interval",
        vec![],
        vec![],
        NcType::Float,
        f32_bytes(&[60.0]),
    );
    b.add_var(
        "ordinate_values",
        vec![points],
        attrs,
        NcType::Float,
        f32_bytes(values),
    );
    b.build()
}

/// A file with one `varian_noise`, the int scalar Varian's `CAL_3.CDF` writes, of `value`, holding `attrs`.
fn noise_cdf(value: i32, attrs: Vec<(&'static str, AttrSpec<'static>)>) -> Vec<u8> {
    let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
    b.add_var(
        "varian_noise",
        vec![],
        attrs,
        NcType::Int,
        i32_bytes(&[value]),
    );
    b.build()
}

fn signal_values(data: &[u8]) -> Vec<f64> {
    let trace = &parse_cdf(data).unwrap().traces[0];
    trace.points.iter().map(|&(_, y)| y).collect()
}

#[test]
fn applies_fill_range_and_scaling_to_a_signal() {
    let data = signal_cdf(
        &[-1.0, 2.0, 3.0, 70_000.0, 700.0, 9.0],
        vec![
            ("_FillValue", AttrSpec::Floats(&[9.0])),
            ("valid_range", AttrSpec::Floats(&[0.0, 65_000.0])),
            ("scale_factor", AttrSpec::Doubles(&[1000.0])),
            ("add_offset", AttrSpec::Doubles(&[1.0])),
        ],
    );
    let scaled = |stored: f64| stored * 1000.0 + 1.0;
    assert_eq!(
        signal_values(&data),
        [scaled(2.0), scaled(3.0), scaled(700.0)],
        "-1 and 70000 lie outside the valid range, and 9 is the fill"
    );

    let doc = read_document(&data).unwrap();
    let signal = doc.variables.iter().find(|v| v.name == "ordinate_values");
    assert_eq!(
        signal.unwrap().data,
        Data::Numbers(Numbers::Floats(vec![-1.0, 2.0, 3.0, 70_000.0, 700.0, 9.0])),
        "the document keeps the stored numbers"
    );

    let plain = signal_cdf(&[1.0, DEFAULT_FLOAT_FILL, 5.0], vec![]);
    assert_eq!(signal_values(&plain), [1.0, 5.0], "the default fill");
    let bounded = signal_cdf(
        &[1.0, 2.0, 3.0],
        vec![
            ("valid_min", AttrSpec::Floats(&[2.0])),
            ("valid_max", AttrSpec::Floats(&[2.0])),
        ],
    );
    assert_eq!(signal_values(&bounded), [2.0]);
}

/// `_Unsigned` reads an int as unsigned, and its fill and range with it. The default fill marks no value as written,
/// before the unsigned reading.
#[test]
fn reads_an_unsigned_int_with_its_fill_and_range() {
    let values = |data: Vec<u8>| {
        read_document(&data)
            .unwrap()
            .variable("varian_noise")
            .unwrap()
            .values()
            .unwrap()
    };
    let unsigned = ("_Unsigned", AttrSpec::Chars("true"));
    assert_eq!(
        values(noise_cdf(-1, vec![unsigned])),
        [Some(4_294_967_295.0)]
    );
    assert_eq!(values(noise_cdf(-2_147_483_647, vec![unsigned])), [None]);
    let fill = ("_FillValue", AttrSpec::Ints(&[-2]));
    assert_eq!(values(noise_cdf(-2, vec![unsigned, fill])), [None]);
    let below = ("valid_max", AttrSpec::Ints(&[-3]));
    assert_eq!(values(noise_cdf(-1, vec![unsigned, below])), [None]);
    assert_eq!(
        values(noise_cdf(-4, vec![unsigned, below])),
        [Some(4_294_967_292.0)]
    );
}

#[test]
fn refuses_a_value_attribute_it_cannot_apply() {
    for (attrs, why) in [
        (
            vec![("signedness", AttrSpec::Chars("unsigned"))],
            "does not apply",
        ),
        (
            vec![("valid_range", AttrSpec::Floats(&[0.0, 1.0, 2.0]))],
            "two numbers",
        ),
        (
            vec![
                ("valid_range", AttrSpec::Floats(&[0.0, 1.0])),
                ("valid_min", AttrSpec::Floats(&[0.0])),
            ],
            "beside valid_min",
        ),
        (
            vec![("abscissa_scale_factor", AttrSpec::Doubles(&[1.0]))],
            "scaling or fill attribute",
        ),
        (
            vec![("scale_factor", AttrSpec::Doubles(&[2.0, 3.0]))],
            "not one number",
        ),
        (
            vec![("_FillValue", AttrSpec::Floats(&[]))],
            "not one number",
        ),
        (
            vec![
                ("scale_factor", AttrSpec::Doubles(&[2.0])),
                ("scale_factor", AttrSpec::Doubles(&[3.0])),
            ],
            "written twice",
        ),
        (
            vec![("_FillValue", AttrSpec::Doubles(&[9.0]))],
            "not the type its ANDI entry gives",
        ),
        (
            vec![("missing_value", AttrSpec::Bytes(&[9]))],
            "not the type its ANDI entry gives",
        ),
        (
            vec![("scale_factor", AttrSpec::Shorts(&[2]))],
            "not the type its ANDI entry gives",
        ),
        (
            vec![("_Unsigned", AttrSpec::Chars("true"))],
            "no unsigned reading",
        ),
    ] {
        let err = read_document(&signal_cdf(&[1.0, 2.0], attrs))
            .unwrap_err()
            .to_string();
        assert!(err.contains(why), "{err}");
    }
    for (attrs, why) in [
        (
            vec![("_Unsigned", AttrSpec::Chars("false"))],
            "outside its table",
        ),
        (
            vec![("_Unsigned", AttrSpec::Ints(&[1]))],
            "not the type its ANDI entry gives",
        ),
    ] {
        let err = read_document(&noise_cdf(1, attrs)).unwrap_err().to_string();
        assert!(err.contains(why), "{err}");
    }

    let empty = noise_cdf(-1, vec![("_Unsigned", AttrSpec::Chars(""))]);
    let empty = read_document(&empty).unwrap();
    assert_eq!(empty.variables[0].values(), Some(vec![Some(-1.0)]));

    let unlisted = signal_cdf(&[1.0, 2.0], vec![("long_name", AttrSpec::Chars("signal"))]);
    let doc = read_document(&unlisted).unwrap();
    let run = doc
        .dropped
        .iter()
        .find(|d| d.kind == sequency_instruments::andi::DropKind::Unlisted)
        .unwrap();
    assert!(!format!("{doc:?}").contains("long_name"), "{run:?}");
}

/// A file laid out as OpenChrom's `Hewlett-Packard/hp2d.cdf` (see `src/andi/public_files.tsv`): the AIA's draft
/// template 0.8, with the signal in `raw_data`, scaled by `ordinate_scale_factor`, and dimensions the template does not
/// declare. No named vendor's test file and no line of the template gives these names.
fn hp2d_layout(extra_dimension: bool, signal: &'static str) -> Vec<u8> {
    let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
    let points = b.dim("point_number", 4);
    if extra_dimension {
        b.dim("instr_comp_number", 5);
    }
    b.global_attr("detector_units", AttrSpec::Chars("abundance units\0"));
    b.add_var(
        signal,
        vec![points],
        vec![
            ("ordinate_scale_factor", AttrSpec::Doubles(&[1000.0])),
            ("abscissa_plotting_units", AttrSpec::Chars("Time - Minutes")),
        ],
        NcType::Float,
        f32_bytes(&[1.0, 2.0, 4.0, 8.0]),
    );
    b.build()
}

#[test]
fn refuses_the_draft_template_names_no_source_gives() {
    let why = |data: &[u8]| read_document(data).unwrap_err().to_string();
    assert!(why(&hp2d_layout(true, "ordinate_values")).contains("dimension name"));
    assert!(why(&hp2d_layout(false, "raw_data")).contains("numeric variable"));
    assert!(why(&hp2d_layout(false, "ordinate_values")).contains("scaling or fill attribute"));
}

#[test]
fn an_unused_dimension_and_the_record_count_are_structure_a_probe_cannot_survive() {
    let probe = u32::from_be_bytes(*b"QPZZ");
    let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
    b.dim("_255_byte_string", probe);
    let points = b.dim("point_number", 2);
    b.add_var(
        "ordinate_values",
        vec![points],
        vec![],
        NcType::Float,
        f32_bytes(&[1.0, 2.0]),
    );
    let data = b.build();
    let doc = read_document(&data).unwrap();
    assert_eq!(doc.dimensions.len(), 1);
    assert!(!format!("{doc:?}").contains(&probe.to_string()));
    let at = data.windows(4).position(|w| w == b"QPZZ").unwrap();
    assert!(doc.dropped.iter().any(|d| {
        d.kind == sequency_instruments::andi::DropKind::UnusedDimension
            && d.start <= at
            && at + 4 <= d.end
    }));

    let mut b = NetCdfBuilder::new(NetCdfVersion::Classic).numrecs(probe);
    let points = b.dim("point_number", 2);
    b.add_var(
        "ordinate_values",
        vec![points],
        vec![],
        NcType::Float,
        f32_bytes(&[1.0, 2.0]),
    );
    let err = read_document(&b.build()).unwrap_err().to_string();
    assert!(err.contains("must be 0"), "{err}");
    let mut b = NetCdfBuilder::new(NetCdfVersion::Classic).numrecs(u32::MAX);
    let points = b.dim("point_number", 2);
    b.add_var(
        "ordinate_values",
        vec![points],
        vec![],
        NcType::Float,
        f32_bytes(&[1.0, 2.0]),
    );
    assert!(read_document(&b.build()).is_err());
}

#[test]
fn every_file_a_source_names_is_in_the_public_manifest() {
    let manifest: Vec<(&str, &str, &str)> = document::PUBLIC_FILES
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| {
            let mut cols = l.split('\t');
            let row = (
                cols.next().unwrap(),
                cols.next().unwrap(),
                cols.next().unwrap(),
            );
            assert!(cols.next().is_none(), "{l}");
            assert_eq!(row.2.len(), 64, "{l}");
            assert!(row.2.bytes().all(|b| b.is_ascii_hexdigit()), "{l}");
            row
        })
        .collect();
    let listed = |archive: &str, path: &str| manifest.iter().any(|r| (r.0, r.1) == (archive, path));
    let hashed = |archive: &str, path: &str, hash: &str| manifest.contains(&(archive, path, hash));
    assert!(hashed("aia", document::TEMPLATE.0, document::TEMPLATE.1));
    assert!(hashed("uo", "uo.obo", document::UNIT_ONTOLOGY.1));
    assert!(document::UNIT_ONTOLOGY.0.ends_with("/uo.obo"));
    let sources = document::vocabulary()
        .into_iter()
        .map(|(_, _, s)| s)
        .chain(document::constants().into_iter().map(|(_, _, s)| s));
    let mut files = 0;
    for source in sources {
        match source {
            Source::VendorExample(f) => {
                let f = f.strip_prefix(document::AIA_TEST_FILE).unwrap();
                assert!(listed("aia", &format!("andichrom/testdata/{f}")), "{f}");
                files += 1;
            }
            Source::Standard(cited) => {
                if let Some(heading) = cited.strip_prefix(document::SPECIFICATION) {
                    assert!(
                        document::Section::ALL
                            .iter()
                            .any(|s| s.heading() == heading && s.source() == source),
                        "{heading}"
                    );
                } else if let Some(term) = cited.strip_prefix("Unit Ontology ") {
                    assert!(term.starts_with("UO:"), "{term}");
                } else {
                    assert!(
                        [
                            document::NETCDF_CONVENTIONS,
                            document::NETCDF_BEST_PRACTICES,
                            document::UDUNITS
                        ]
                        .contains(&source),
                        "{cited}"
                    );
                }
            }
            other => panic!("{other:?} is no source this format cites"),
        }
    }
    assert!(files > 0);
}

/// Reads the public files the manifest lists from `SEQUENCY_ANDI_PUBLIC`, a directory laid out as `<archive>/<path>`,
/// when it is set, and checks each against its hash. Shimadzu's `CLASSVP.CDF` reads its times in its `retention_unit`,
/// minutes. The files whose names or units no named vendor's file gives fail the read. Every other file's document
/// covers each of its bytes exactly once, by a field, a text slot or a dropped region the contract allows.
#[test]
fn reads_the_public_files_when_present() {
    use sha2::Digest;
    let Some(root) = std::env::var_os("SEQUENCY_ANDI_PUBLIC") else {
        return;
    };
    let root = std::path::PathBuf::from(root);
    let mut covered = 0;
    for line in document::PUBLIC_FILES
        .lines()
        .filter(|l| !l.starts_with('#'))
    {
        let mut cols = line.split('\t');
        let (archive, path, hash) = (
            cols.next().unwrap(),
            cols.next().unwrap(),
            cols.next().unwrap(),
        );
        let data = std::fs::read(root.join(archive).join(path)).unwrap();
        let digest: String = sha2::Sha256::digest(&data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(digest, hash, "{path}");
        if path.ends_with(".CDL") {
            let template = String::from_utf8_lossy(&data);
            for section in document::Section::ALL {
                assert!(template.contains(section.heading()), "{section:?}");
            }
            continue;
        }
        if path.ends_with(".obo") {
            continue;
        }
        let refuses = [
            "Hewlett-Packard/hp2d.cdf",
            "andichrom/testdata/AAA250PM.CDF",
            "andichrom/testdata/ICI_21_2.CDF",
            "andichrom/testdata/STEROIDS.CDF",
        ];
        if refuses.contains(&path) {
            assert!(parse_cdf(&data).is_err(), "{path}");
            assert!(document::read_document(&data).is_err(), "{path}");
            continue;
        }
        let decoded = document::read_document(&data).unwrap();
        let files = vec![(path.to_owned(), data.clone())];
        harness::coverage(&decoded.document, &files).unwrap_or_else(|e| panic!("{path}: {e}"));
        covered += 1;
        if path.ends_with("CLASSVP.CDF") {
            let dataset = parse_cdf(&data).unwrap();
            assert_eq!(dataset.run_time_length_s, Some(360.0));
            assert_eq!(dataset.peaks[0].rt_min, Some(1.670833));
        }
    }
    assert_eq!(covered, 58);
}

/// An unlisted attribute on a numeric variable whose name is a scaling, fill or range attribute in another case fails
/// the read, since dropping it would read the values unscaled. Another unlisted name is dropped.
#[test]
fn refuses_a_scaling_attribute_spelled_in_another_case() {
    for name in [
        "Scale_Factor",
        "ADD_OFFSET",
        "_unsigned",
        "_fillvalue",
        "Missing_Value",
        "Valid_Range",
        "VALID_MIN",
        "Ordinate_Scale_Factor",
        "ordinate_Offset",
        "Abscissa_Scale_Factor",
        "valid_anything",
    ] {
        let attrs = vec![(name, AttrSpec::Doubles(&[2.0]))];
        let why = read_document(&signal_cdf(&[1.0, 2.0], attrs))
            .unwrap_err()
            .to_string();
        assert!(why.contains("in another case"), "{name}: {why}");
    }
    let listed = vec![("scale_factor", AttrSpec::Doubles(&[2.0]))];
    assert!(read_document(&signal_cdf(&[1.0, 2.0], listed)).is_ok());
    let other = vec![("made_up_factor", AttrSpec::Doubles(&[2.0]))];
    assert!(read_document(&signal_cdf(&[1.0, 2.0], other)).is_ok());
}

/// A signal of `-0.0`, `0.0` and `1.0` with these attributes.
fn signed_zeros(attrs: Vec<(&'static str, AttrSpec<'static>)>) -> Vec<u8> {
    let mut b = NetCdfBuilder::new(NetCdfVersion::Classic);
    let points = b.dim("point_number", 3);
    b.add_var(
        "ordinate_values",
        vec![points],
        attrs,
        NcType::Float,
        f32_bytes(&[-0.0, 0.0, 1.0]),
    );
    b.build()
}

/// A value keeps its sign when the variable has no `scale_factor` and no `add_offset`, so `-0.0` reads as `-0.0`.
/// Each is applied only when the variable has it: `-0.0` scaled stays `-0.0`, and `-0.0` plus an offset of `0.0` is
/// `0.0`, as IEEE 754 adds.
#[test]
fn negative_zero_reads_back_unless_an_offset_is_added() {
    let bits = |attrs| -> Vec<u64> {
        read_document(&signed_zeros(attrs))
            .unwrap()
            .signal()
            .unwrap()
            .values()
            .unwrap()
            .into_iter()
            .map(|v| v.unwrap().to_bits())
            .collect()
    };
    let neg = (-0.0_f64).to_bits();
    let pos = 0.0_f64.to_bits();
    assert_eq!(bits(vec![]), [neg, pos, 1.0_f64.to_bits()]);
    assert_eq!(
        bits(vec![("scale_factor", AttrSpec::Doubles(&[2.0]))]),
        [neg, pos, 2.0_f64.to_bits()]
    );
    assert_eq!(
        bits(vec![("add_offset", AttrSpec::Doubles(&[0.0]))]),
        [pos, pos, 1.0_f64.to_bits()]
    );
}

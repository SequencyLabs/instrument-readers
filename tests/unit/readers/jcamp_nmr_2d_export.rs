#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::tests::common::stored;
use crate::tests::support::export::{ints, nmr_params as params, nmr_stamp as stamp};
use sequency_instruments::document::{
    FnMode, FrequencyAxis, IndirectAxis, NmrNd, Nucleus, Part, Points, Quadrant, Ser, SpectrumNd,
};
use sequency_instruments::export::{self, Stored};

const QUADRANTS: [[Part; 2]; 4] = [
    [Part::Real, Part::Real],
    [Part::Real, Part::Imaginary],
    [Part::Imaginary, Part::Real],
    [Part::Imaginary, Part::Imaginary],
];

fn indirect(size: usize, fn_mode: FnMode, spectral_width_hz: f64) -> IndirectAxis {
    IndirectAxis {
        nucleus: Nucleus::from_table("13C"),
        observe_mhz: Some(100.622_830_6),
        spectral_width_hz,
        transmitter_offset_hz: Some(7_545.0),
        fn_mode,
        size,
    }
}

fn states(size: usize) -> IndirectAxis {
    indirect(size, FnMode::States, 16_666.666_666_666_7)
}

const SW1_N: [f64; 5] = [1.0, 2.0, 2.0, 2.0, 2.0];

fn n_of(mode: FnMode) -> f64 {
    SW1_N[(mode.code() - 1) as usize]
}

fn t1(axis: &IndirectAxis, k: usize) -> f64 {
    k as f64 / (n_of(axis.fn_mode) * axis.spectral_width_hz)
}

fn int_ser(rows: usize, n: usize) -> Ser {
    let mut real = ints(rows * n, 3);
    let mut imag = ints(rows * n, 11);
    real[0] = f64::from(i32::MAX);
    imag[0] = f64::from(i32::MIN);
    Ser {
        real: Points::F64(real),
        imag: Points::F64(imag),
        factor: 2.0_f64.powi(-3),
        dwell_s: 1.0 / 8_012.820_512_820_51,
    }
}

fn float_ser() -> Ser {
    let decimals = |seed: i64| -> Vec<f32> {
        ints(2 * 9, seed)
            .into_iter()
            .map(|v| (v / 7.0) as f32)
            .collect()
    };
    let mut real = decimals(5);
    let mut imag = decimals(13);
    real[1] = 1.0e-7;
    real[2] = f32::MIN_POSITIVE;
    imag[1] = -0.0;
    imag[2] = 0.1;
    Ser {
        real: Points::F32(real),
        imag: Points::F32(imag),
        factor: 1.0,
        dwell_s: 0.000_05,
    }
}

fn axis(size: usize, first_ppm: f64, width_ppm: f64, reference_mhz: f64) -> FrequencyAxis {
    FrequencyAxis {
        size,
        first_hz: first_ppm * reference_mhz,
        spectral_width_hz: width_ppm * reference_mhz,
        reference_mhz,
    }
}

fn int_spectrum(rows: usize, columns: usize) -> SpectrumNd {
    SpectrumNd {
        axes: vec![
            axis(columns, 10.5, 10.0, 400.130_012),
            axis(rows, 165.0, 160.0, 100.612_769_3),
        ],
        factor: 32.0,
        quadrants: QUADRANTS
            .iter()
            .enumerate()
            .map(|(i, parts)| Quadrant {
                parts: parts.to_vec(),
                values: Points::F64(ints(rows * columns, 17 + i as i64 * 6)),
            })
            .collect(),
    }
}

fn float_spectrum() -> SpectrumNd {
    let mut values: Vec<f64> = ints(3 * 7, 29).into_iter().map(|v| v / 3.0 + 0.5).collect();
    values[1] = 1.0e300;
    values[2] = -5.0e-324;
    values[3] = -0.0;
    values[4] = 1.0e-7;
    SpectrumNd {
        axes: vec![
            axis(7, 8.0, 6.0, 400.130_012),
            axis(3, 120.0, 100.0, 100.612_769_3),
        ],
        factor: 1.0,
        quadrants: vec![Quadrant {
            parts: QUADRANTS[0].to_vec(),
            values: Points::F64(values),
        }],
    }
}

pub(crate) fn experiment() -> NmrNd {
    NmrNd {
        ser: Some(int_ser(4, 48)),
        spectra: vec![int_spectrum(4, 40)],
        params: params(),
        indirect: vec![states(4)],
    }
}

fn float_experiment() -> NmrNd {
    NmrNd {
        ser: Some(float_ser()),
        spectra: vec![float_spectrum()],
        params: params(),
        indirect: vec![indirect(2, FnMode::Qf, 10_000.0)],
    }
}

fn shape(s: &SpectrumNd) -> (usize, usize) {
    (s.axes[1].size, s.axes[0].size)
}

fn hex_rows(points: &Points, rows: usize) -> serde_json::Value {
    let n = points.len() / rows;
    let row = |k: usize| -> Vec<String> {
        match points {
            Points::F64(v) => v[k * n..(k + 1) * n]
                .iter()
                .map(|x| format!("{:016x}", x.to_bits()))
                .collect(),
            Points::F32(v) => v[k * n..(k + 1) * n]
                .iter()
                .map(|x| format!("{:08x}", x.to_bits()))
                .collect(),
        }
    };
    serde_json::json!((0..rows).map(row).collect::<Vec<_>>())
}

const fn stored_type(points: &Points) -> &'static str {
    match points {
        Points::F64(_) => "f64",
        Points::F32(_) => "f32",
    }
}

pub(crate) fn golden_cases() -> Vec<(String, Vec<u8>, serde_json::Value)> {
    let mut out = Vec::new();
    for (prefix, e) in [("int", experiment()), ("float", float_experiment())] {
        let files = export::write(&stored(Stored::NmrNd(Box::new(e.clone()))), &stamp()).unwrap();
        let mut files = files.into_iter();
        if let Some(ser) = &e.ser {
            let f = files.next().unwrap();
            let axis = &e.indirect[0];
            let rows = axis.size;
            let blocks: Vec<serde_json::Value> = hex_rows(&ser.real, rows)
                .as_array()
                .unwrap()
                .iter()
                .zip(hex_rows(&ser.imag, rows).as_array().unwrap())
                .flat_map(|(r, i)| [r.clone(), i.clone()])
                .collect();
            out.push((
                format!("{prefix}-{}", f.name),
                f.bytes,
                serde_json::json!({
                    "data_type": "nD NMR FID",
                    "type": stored_type(&ser.real),
                    "rows": (0..rows).map(|k| t1(axis, k)).collect::<Vec<_>>(),
                    "columns": ser.real.len() / rows,
                    "x": [0.0, (ser.real.len() / rows - 1) as f64 * ser.dwell_s],
                    "x_reference_mhz": null,
                    "rows_reference_mhz": null,
                    "factor": ser.factor,
                    "blocks": blocks,
                }),
            ));
        }
        for s in &e.spectra {
            for q in &s.quadrants {
                let f = files.next().unwrap();
                let (rows, columns) = shape(s);
                let (f2, f1) = (&s.axes[0], &s.axes[1]);
                let step = -f1.spectral_width_hz / rows as f64;
                let last_x =
                    f2.first_hz + (columns - 1) as f64 * (-f2.spectral_width_hz / columns as f64);
                out.push((
                    format!("{prefix}-{}", f.name),
                    f.bytes,
                    serde_json::json!({
                        "data_type": "nD NMR SPECTRUM",
                        "type": stored_type(&q.values),
                        "rows": (0..rows).map(|k| f1.first_hz + k as f64 * step).collect::<Vec<_>>(),
                        "columns": columns,
                        "x": [f2.first_hz, last_x],
                        "x_reference_mhz": f2.reference_mhz,
                        "rows_reference_mhz": f1.reference_mhz,
                        "factor": s.factor,
                        "blocks": hex_rows(&q.values, rows),
                    }),
                ));
            }
        }
    }
    out
}

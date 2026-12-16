#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::tests::common::stored;
use crate::tests::support::export::{ints, nmr_params as params, nmr_stamp as stamp};
use sequency_instruments::document::{
    DetectionMode, Fid, FrequencyAxis, NmrExperiment, Points, Spectrum,
};
use sequency_instruments::export::{self, Stored};

fn v(p: &Points) -> &[f64] {
    match p {
        Points::F64(v) => v,
        Points::F32(_) => panic!("the 1D fixtures are f64"),
    }
}

fn vm(p: &mut Points) -> &mut Vec<f64> {
    match p {
        Points::F64(v) => v,
        Points::F32(_) => panic!("the 1D fixtures are f64"),
    }
}

fn int_fid(n: usize) -> Fid {
    let mut real = Vec::with_capacity(n);
    let mut imag = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f64 / 5000.0;
        let decay = (-t * 3.0).exp() * 2.0e9;
        real.push((decay * (t * 6283.0).cos()).round());
        imag.push((decay * (t * 6283.0).sin()).round());
    }
    real[0] = f64::from(i32::MAX);
    imag[0] = f64::from(i32::MIN);
    Fid {
        real: Points::F64(real),
        imag: Some(Points::F64(imag)),
        factor: 2.0_f64.powi(-3),
        dwell_s: 1.0 / 5000.0,
        mode: DetectionMode::Simultaneous,
    }
}

fn spectrum(n: usize, with_imag: bool) -> Spectrum {
    let line = |i: usize| {
        let d = (i as f64 - n as f64 / 3.0) / 4.0;
        1.0e8 / (1.0 + d * d) - 1.0e3
    };
    let real = Points::F64((0..n).map(|i| line(i).round()).collect());
    let imag = with_imag
        .then(|| (0..n).map(|i| (-line(i) / 2.0).round()).collect())
        .map(Points::F64);
    Spectrum {
        real,
        imag,
        factor: 2.0_f64.powi(5),
        axis: FrequencyAxis {
            size: n,
            first_hz: 12.5 * 400.13,
            spectral_width_hz: 16.0 * 400.13,
            reference_mhz: 400.130_012,
        },
        phc0_deg: Some(-87.25),
        phc1_deg: Some(12.0),
    }
}

pub(crate) fn experiment() -> NmrExperiment {
    NmrExperiment {
        fid: Some(int_fid(4096)),
        spectra: vec![spectrum(2048, true), spectrum(512, false)],
        params: params(),
    }
}

fn only_file(experiment: NmrExperiment) -> Vec<u8> {
    let reading = stored(Stored::Nmr(Box::new(experiment)));
    let [file] = export::write(&reading, &stamp())
        .unwrap()
        .try_into()
        .unwrap();
    file.bytes
}

pub(crate) fn golden_cases() -> Vec<(String, Vec<u8>, serde_json::Value)> {
    let p = params();
    let scaled = |v: &[f64], f: f64| v.iter().map(|x| x * f).collect::<Vec<f64>>();
    let mut out = Vec::new();
    let mut fids = vec![
        Fid {
            real: Points::F64(ints(256, 3)),
            imag: Some(Points::F64(ints(256, 11))),
            factor: 2.0_f64.powi(-3),
            dwell_s: 1.0 / 5000.0,
            mode: DetectionMode::Simultaneous,
        },
        Fid {
            real: Points::F64(vec![f64::from(i32::MAX)]),
            imag: Some(Points::F64(vec![f64::from(i32::MIN)])),
            factor: 4.0,
            dwell_s: 1.0 / 5000.0,
            mode: DetectionMode::Simultaneous,
        },
    ];
    let mut floats = fids[0].clone();
    vm(&mut floats.real).truncate(33);
    vm(floats.imag.as_mut().unwrap()).truncate(33);
    for (i, v) in vm(&mut floats.real).iter_mut().enumerate() {
        *v = *v / 7.0 + 1.0e-300 * i as f64;
    }
    vm(&mut floats.real)[1] = 1.0e300;
    vm(floats.imag.as_mut().unwrap())[1] = -5.0e-324;
    vm(floats.imag.as_mut().unwrap())[2] = -0.0;
    vm(&mut floats.real)[3] = 1.0e-7;
    floats.factor = 1.0;
    fids.push(floats);
    for (i, fid) in fids.iter().enumerate() {
        let n = fid.real.len() as f64;
        out.push((
            format!("fid-{i}.jdx"),
            only_file(NmrExperiment {
                fid: Some(fid.clone()),
                spectra: Vec::new(),
                params: p.clone(),
            }),
            serde_json::json!({
                "axis": [p.observe_mhz.unwrap(), (n - 1.0) * fid.dwell_s, 0.0, n],
                "arrays": [scaled(v(&fid.real), fid.factor), scaled(v(fid.imag.as_ref().unwrap()), fid.factor)],
            }),
        ));
    }
    let made_up = |n: usize, with_imag: bool| Spectrum {
        real: Points::F64(ints(n, 5)),
        imag: with_imag.then(|| Points::F64(ints(n, 17))),
        ..spectrum(n, false)
    };
    for (i, s) in [made_up(1024, false), made_up(129, true)]
        .iter()
        .enumerate()
    {
        let mut arrays = vec![scaled(v(&s.real), s.factor)];
        if let Some(imag) = &s.imag {
            arrays.push(scaled(v(imag), s.factor));
        }
        let n = s.real.len() as f64;
        let last = s.axis.first_hz + (n - 1.0) * (-s.axis.spectral_width_hz / n);
        out.push((
            format!("spectrum-{i}.jdx"),
            only_file(NmrExperiment {
                fid: None,
                spectra: vec![s.clone()],
                params: p.clone(),
            }),
            serde_json::json!({
                "axis": [s.axis.reference_mhz, (last - s.axis.first_hz).abs(), s.axis.first_hz, n],
                "arrays": arrays,
            }),
        ));
    }
    out
}

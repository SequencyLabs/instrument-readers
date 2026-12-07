//! A builder of classic and 64-bit-offset netCDF files for the ANDI tests, and helpers that write numbers and
//! fixed-width strings big-endian.

#![allow(dead_code)]

use sequency_instruments::andi::{NcType, NetCdfVersion};

pub const TAG_ABSENT: u32 = 0;
pub const TAG_DIMENSION: u32 = 10;
pub const TAG_VARIABLE: u32 = 11;
pub const TAG_ATTRIBUTE: u32 = 12;

#[derive(Clone, Copy)]
pub enum AttrSpec<'a> {
    Bytes(&'a [i8]),
    Chars(&'a str),
    Shorts(&'a [i16]),
    Ints(&'a [i32]),
    Floats(&'a [f32]),
    Doubles(&'a [f64]),
}

struct VarSpec<'a> {
    name: &'a str,
    dim_ids: Vec<u32>,
    attrs: Vec<(&'a str, AttrSpec<'a>)>,
    nc_type: NcType,
    /// Non-record variables store all raw big-endian bytes in `slices[0]`.
    /// Record variables store one raw big-endian slice per record in `slices`.
    slices: Vec<Vec<u8>>,
    is_record: bool,
}

pub struct NetCdfBuilder<'a> {
    version: NetCdfVersion,
    numrecs: u32,
    dims: Vec<(&'a str, u32)>,
    global_attrs: Vec<(&'a str, AttrSpec<'a>)>,
    vars: Vec<VarSpec<'a>>,
}

impl<'a> NetCdfBuilder<'a> {
    pub fn new(version: NetCdfVersion) -> Self {
        Self {
            version,
            numrecs: 0,
            dims: Vec::new(),
            global_attrs: Vec::new(),
            vars: Vec::new(),
        }
    }

    pub fn numrecs(mut self, numrecs: u32) -> Self {
        self.numrecs = numrecs;
        self
    }

    pub fn dim(&mut self, name: &'a str, len: u32) -> u32 {
        let id = self.dims.len() as u32;
        self.dims.push((name, len));
        id
    }

    pub fn global_attr(&mut self, name: &'a str, val: AttrSpec<'a>) {
        self.global_attrs.push((name, val));
    }

    pub fn add_var(
        &mut self,
        name: &'a str,
        dim_ids: Vec<u32>,
        attrs: Vec<(&'a str, AttrSpec<'a>)>,
        nc_type: NcType,
        raw_bytes: Vec<u8>,
    ) {
        self.vars.push(VarSpec {
            name,
            dim_ids,
            attrs,
            nc_type,
            slices: vec![raw_bytes],
            is_record: false,
        });
    }

    pub fn add_record_var(
        &mut self,
        name: &'a str,
        dim_ids: Vec<u32>,
        attrs: Vec<(&'a str, AttrSpec<'a>)>,
        nc_type: NcType,
        record_slices: Vec<Vec<u8>>,
    ) {
        self.vars.push(VarSpec {
            name,
            dim_ids,
            attrs,
            nc_type,
            slices: record_slices,
            is_record: true,
        });
    }

    pub fn build(&self) -> Vec<u8> {
        let mut header = Vec::new();
        match self.version {
            NetCdfVersion::Classic => header.extend_from_slice(b"CDF\x01"),
            NetCdfVersion::Offset64 => header.extend_from_slice(b"CDF\x02"),
        }
        header.extend_from_slice(&self.numrecs.to_be_bytes());

        if self.dims.is_empty() {
            header.extend_from_slice(&TAG_ABSENT.to_be_bytes());
            header.extend_from_slice(&0u32.to_be_bytes());
        } else {
            header.extend_from_slice(&TAG_DIMENSION.to_be_bytes());
            header.extend_from_slice(&(self.dims.len() as u32).to_be_bytes());
            for &(name, len) in &self.dims {
                write_name(&mut header, name);
                header.extend_from_slice(&len.to_be_bytes());
            }
        }

        write_attrs(&mut header, &self.global_attrs);

        let mut begin_patch_positions = Vec::with_capacity(self.vars.len());
        if self.vars.is_empty() {
            header.extend_from_slice(&TAG_ABSENT.to_be_bytes());
            header.extend_from_slice(&0u32.to_be_bytes());
        } else {
            header.extend_from_slice(&TAG_VARIABLE.to_be_bytes());
            header.extend_from_slice(&(self.vars.len() as u32).to_be_bytes());
            for var in &self.vars {
                write_name(&mut header, var.name);
                header.extend_from_slice(&(var.dim_ids.len() as u32).to_be_bytes());
                for &dim_id in &var.dim_ids {
                    header.extend_from_slice(&dim_id.to_be_bytes());
                }
                write_attrs(&mut header, &var.attrs);
                header.extend_from_slice(&nc_type_code(var.nc_type).to_be_bytes());
                let raw_vsize = var.slices.first().map_or(0, Vec::len);
                let vsize = pad4(raw_vsize) as u32;
                header.extend_from_slice(&vsize.to_be_bytes());
                begin_patch_positions.push(header.len());
                match self.version {
                    NetCdfVersion::Classic => header.extend_from_slice(&0u32.to_be_bytes()),
                    NetCdfVersion::Offset64 => header.extend_from_slice(&0u64.to_be_bytes()),
                }
            }
        }

        let mut out = header;
        let mut begins = vec![0u64; self.vars.len()];

        for (idx, var) in self.vars.iter().enumerate() {
            if var.is_record {
                continue;
            }
            begins[idx] = out.len() as u64;
            let bytes = var.slices.first().map_or(&[][..], Vec::as_slice);
            out.extend_from_slice(bytes);
            pad_to_4(&mut out);
        }

        let rec_vars: Vec<usize> = self
            .vars
            .iter()
            .enumerate()
            .filter_map(|(i, v)| v.is_record.then_some(i))
            .collect();
        if !rec_vars.is_empty() {
            let record_count = rec_vars
                .iter()
                .map(|&i| self.vars[i].slices.len())
                .max()
                .unwrap_or(0);
            let mut rec_offset = out.len() as u64;
            for &idx in &rec_vars {
                begins[idx] = rec_offset;
                let slice_len = self.vars[idx].slices.first().map_or(0, Vec::len);
                rec_offset += pad4(slice_len) as u64;
            }
            for rec in 0..record_count {
                for &idx in &rec_vars {
                    let bytes = self.vars[idx]
                        .slices
                        .get(rec)
                        .map_or(&[][..], Vec::as_slice);
                    out.extend_from_slice(bytes);
                    pad_to_4(&mut out);
                }
            }
        }

        for (idx, patch_pos) in begin_patch_positions.into_iter().enumerate() {
            match self.version {
                NetCdfVersion::Classic => {
                    let off = (begins[idx] as u32).to_be_bytes();
                    out[patch_pos..patch_pos + 4].copy_from_slice(&off);
                }
                NetCdfVersion::Offset64 => {
                    let off = begins[idx].to_be_bytes();
                    out[patch_pos..patch_pos + 8].copy_from_slice(&off);
                }
            }
        }

        out
    }
}

pub fn nc_type_code(ty: NcType) -> u32 {
    match ty {
        NcType::Byte => 1,
        NcType::Char => 2,
        NcType::Short => 3,
        NcType::Int => 4,
        NcType::Float => 5,
        NcType::Double => 6,
    }
}

pub fn pad4(len: usize) -> usize {
    let rem = len % 4;
    if rem == 0 { len } else { len + (4 - rem) }
}

pub fn pad_to_4(buf: &mut Vec<u8>) {
    let rem = buf.len() % 4;
    if rem != 0 {
        buf.resize(buf.len() + (4 - rem), 0);
    }
}

pub fn write_name(buf: &mut Vec<u8>, name: &str) {
    let bytes = name.as_bytes();
    buf.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    buf.extend_from_slice(bytes);
    pad_to_4(buf);
}

pub fn write_attrs(buf: &mut Vec<u8>, attrs: &[(&str, AttrSpec<'_>)]) {
    if attrs.is_empty() {
        buf.extend_from_slice(&TAG_ABSENT.to_be_bytes());
        buf.extend_from_slice(&0u32.to_be_bytes());
        return;
    }
    buf.extend_from_slice(&TAG_ATTRIBUTE.to_be_bytes());
    buf.extend_from_slice(&(attrs.len() as u32).to_be_bytes());
    for (name, val) in attrs {
        write_name(buf, name);
        match val {
            AttrSpec::Bytes(vals) => {
                buf.extend_from_slice(&1u32.to_be_bytes());
                buf.extend_from_slice(&(vals.len() as u32).to_be_bytes());
                for &v in *vals {
                    buf.push(v.to_be_bytes()[0]);
                }
                pad_to_4(buf);
            }
            AttrSpec::Chars(text) => {
                buf.extend_from_slice(&2u32.to_be_bytes());
                let bytes = text.as_bytes();
                buf.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
                buf.extend_from_slice(bytes);
                pad_to_4(buf);
            }
            AttrSpec::Shorts(vals) => {
                buf.extend_from_slice(&3u32.to_be_bytes());
                buf.extend_from_slice(&(vals.len() as u32).to_be_bytes());
                for &v in *vals {
                    buf.extend_from_slice(&v.to_be_bytes());
                }
                pad_to_4(buf);
            }
            AttrSpec::Ints(vals) => {
                buf.extend_from_slice(&4u32.to_be_bytes());
                buf.extend_from_slice(&(vals.len() as u32).to_be_bytes());
                for &v in *vals {
                    buf.extend_from_slice(&v.to_be_bytes());
                }
                pad_to_4(buf);
            }
            AttrSpec::Floats(vals) => {
                buf.extend_from_slice(&5u32.to_be_bytes());
                buf.extend_from_slice(&(vals.len() as u32).to_be_bytes());
                for &v in *vals {
                    buf.extend_from_slice(&v.to_be_bytes());
                }
                pad_to_4(buf);
            }
            AttrSpec::Doubles(vals) => {
                buf.extend_from_slice(&6u32.to_be_bytes());
                buf.extend_from_slice(&(vals.len() as u32).to_be_bytes());
                for &v in *vals {
                    buf.extend_from_slice(&v.to_be_bytes());
                }
                pad_to_4(buf);
            }
        }
    }
}

pub fn f32_bytes(vals: &[f32]) -> Vec<u8> {
    vals.iter().flat_map(|v| v.to_be_bytes()).collect()
}

pub fn f64_bytes(vals: &[f64]) -> Vec<u8> {
    vals.iter().flat_map(|v| v.to_be_bytes()).collect()
}

pub fn i16_bytes(vals: &[i16]) -> Vec<u8> {
    vals.iter().flat_map(|v| v.to_be_bytes()).collect()
}

pub fn i32_bytes(vals: &[i32]) -> Vec<u8> {
    vals.iter().flat_map(|v| v.to_be_bytes()).collect()
}

pub fn fixed_strings(names: &[&str], width: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(names.len() * width);
    for &name in names {
        let mut slot = vec![0u8; width];
        let bytes = name.as_bytes();
        let copy_len = bytes.len().min(width);
        slot[..copy_len].copy_from_slice(&bytes[..copy_len]);
        out.extend_from_slice(&slot);
    }
    out
}

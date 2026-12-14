use sequency_instruments::andi::{NcType, NetCdfVersion};

pub(crate) const TAG_ABSENT: u32 = 0;
pub(crate) const TAG_DIMENSION: u32 = 10;
pub(crate) const TAG_VARIABLE: u32 = 11;
pub(crate) const TAG_ATTRIBUTE: u32 = 12;

#[derive(Clone, Copy)]
pub(crate) enum AttrSpec<'a> {
    Bytes(&'a [i8]),
    Chars(&'a str),
    Floats(&'a [f32]),
    Doubles(&'a [f64]),
    Raw(NcType, &'a [u8]),
}

pub(crate) struct VarSpec<'a> {
    pub gap: usize,
    pub vsize: Option<u32>,
    name: &'a str,
    dim_ids: Vec<u32>,
    attrs: Vec<(&'a str, AttrSpec<'a>)>,
    nc_type: NcType,
    slices: Vec<Vec<u8>>,
    is_record: bool,
}

pub(crate) struct NetCdfBuilder<'a> {
    version: NetCdfVersion,
    numrecs: u32,
    reserve: usize,
    dims: Vec<(&'a str, u32)>,
    global_attrs: Vec<(&'a str, AttrSpec<'a>)>,
    vars: Vec<VarSpec<'a>>,
}

impl<'a> NetCdfBuilder<'a> {
    pub(crate) fn new(version: NetCdfVersion) -> Self {
        Self {
            version,
            numrecs: 0,
            reserve: 0,
            dims: Vec::new(),
            global_attrs: Vec::new(),
            vars: Vec::new(),
        }
    }

    pub(crate) fn numrecs(mut self, numrecs: u32) -> Self {
        self.numrecs = numrecs;
        self
    }

    pub(crate) fn reserve(mut self, reserve: usize) -> Self {
        self.reserve = reserve;
        self
    }

    pub(crate) fn dim(&mut self, name: &'a str, len: u32) -> u32 {
        let id = self.dims.len() as u32;
        self.dims.push((name, len));
        id
    }

    pub(crate) fn global_attr(&mut self, name: &'a str, val: AttrSpec<'a>) {
        self.global_attrs.push((name, val));
    }

    pub(crate) fn add_var(
        &mut self,
        name: &'a str,
        dim_ids: Vec<u32>,
        attrs: Vec<(&'a str, AttrSpec<'a>)>,
        nc_type: NcType,
        raw_bytes: Vec<u8>,
    ) -> &mut VarSpec<'a> {
        let at = self.vars.len();
        self.vars.push(VarSpec {
            gap: 0,
            vsize: None,
            name,
            dim_ids,
            attrs,
            nc_type,
            slices: vec![raw_bytes],
            is_record: false,
        });
        &mut self.vars[at]
    }

    pub(crate) fn add_record_var(
        &mut self,
        name: &'a str,
        dim_ids: Vec<u32>,
        attrs: Vec<(&'a str, AttrSpec<'a>)>,
        nc_type: NcType,
        record_slices: Vec<Vec<u8>>,
    ) -> &mut VarSpec<'a> {
        let at = self.vars.len();
        self.vars.push(VarSpec {
            gap: 0,
            vsize: None,
            name,
            dim_ids,
            attrs,
            nc_type,
            slices: record_slices,
            is_record: true,
        });
        &mut self.vars[at]
    }

    pub(crate) fn build(&self) -> Vec<u8> {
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
                let vsize = var.vsize.unwrap_or(pad4(raw_vsize) as u32);
                header.extend_from_slice(&vsize.to_be_bytes());
                begin_patch_positions.push(header.len());
                match self.version {
                    NetCdfVersion::Classic => header.extend_from_slice(&0u32.to_be_bytes()),
                    NetCdfVersion::Offset64 => header.extend_from_slice(&0u64.to_be_bytes()),
                }
            }
        }

        let mut out = header;
        out.resize(out.len() + self.reserve, 0);
        let mut begins = vec![0u64; self.vars.len()];

        for (idx, var) in self.vars.iter().enumerate() {
            if var.is_record {
                continue;
            }
            out.resize(out.len() + var.gap, 0);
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

pub(crate) fn nc_type_code(ty: NcType) -> u32 {
    match ty {
        NcType::Byte => 1,
        NcType::Char => 2,
        NcType::Short => 3,
        NcType::Int => 4,
        NcType::Float => 5,
        NcType::Double => 6,
    }
}

pub(crate) fn pad4(len: usize) -> usize {
    let rem = len % 4;
    if rem == 0 { len } else { len + (4 - rem) }
}

pub(crate) fn pad_to_4(buf: &mut Vec<u8>) {
    let rem = buf.len() % 4;
    if rem != 0 {
        buf.resize(buf.len() + (4 - rem), 0);
    }
}

pub(crate) fn write_name(buf: &mut Vec<u8>, name: &str) {
    let bytes = name.as_bytes();
    buf.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    buf.extend_from_slice(bytes);
    pad_to_4(buf);
}

pub(crate) fn write_attrs(buf: &mut Vec<u8>, attrs: &[(&str, AttrSpec<'_>)]) {
    if attrs.is_empty() {
        buf.extend_from_slice(&TAG_ABSENT.to_be_bytes());
        buf.extend_from_slice(&0u32.to_be_bytes());
        return;
    }
    buf.extend_from_slice(&TAG_ATTRIBUTE.to_be_bytes());
    buf.extend_from_slice(&(attrs.len() as u32).to_be_bytes());
    for (name, val) in attrs {
        write_name(buf, name);
        let (nc_type, bytes) = val.encode();
        buf.extend_from_slice(&nc_type_code(nc_type).to_be_bytes());
        let count = bytes.len() / nc_type_size(nc_type);
        buf.extend_from_slice(&(count as u32).to_be_bytes());
        buf.extend_from_slice(&bytes);
        pad_to_4(buf);
    }
}

impl AttrSpec<'_> {
    fn encode(&self) -> (NcType, Vec<u8>) {
        match *self {
            Self::Bytes(vals) => (
                NcType::Byte,
                vals.iter().map(|v| v.to_be_bytes()[0]).collect(),
            ),
            Self::Chars(text) => (NcType::Char, text.as_bytes().to_vec()),
            Self::Floats(vals) => (NcType::Float, f32_bytes(vals)),
            Self::Doubles(vals) => (NcType::Double, f64_bytes(vals)),
            Self::Raw(nc_type, bytes) => (nc_type, bytes.to_vec()),
        }
    }
}

pub(crate) fn nc_type_size(ty: NcType) -> usize {
    match ty {
        NcType::Byte | NcType::Char => 1,
        NcType::Short => 2,
        NcType::Int | NcType::Float => 4,
        NcType::Double => 8,
    }
}

pub(crate) fn f32_bytes(vals: &[f32]) -> Vec<u8> {
    vals.iter().flat_map(|v| v.to_be_bytes()).collect()
}

pub(crate) fn f64_bytes(vals: &[f64]) -> Vec<u8> {
    vals.iter().flat_map(|v| v.to_be_bytes()).collect()
}

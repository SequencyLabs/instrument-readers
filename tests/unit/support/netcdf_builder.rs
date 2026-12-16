use sequency_instruments::andi::{NcType, NetCdfVersion};

pub(crate) const TAG_ABSENT: u32 = 0;
pub(crate) const TAG_DIMENSION: u32 = 10;
pub(crate) const TAG_VARIABLE: u32 = 11;
pub(crate) const TAG_ATTRIBUTE: u32 = 12;

#[derive(Clone, Copy)]
pub(crate) enum AttrSpec<'a> {
    Chars(&'a str),
}

pub(crate) struct VarSpec<'a> {
    name: &'a str,
    dim_ids: Vec<u32>,
    attrs: Vec<(&'a str, AttrSpec<'a>)>,
    nc_type: NcType,
    raw_bytes: Vec<u8>,
}

pub(crate) struct NetCdfBuilder<'a> {
    version: NetCdfVersion,
    dims: Vec<(&'a str, u32)>,
    global_attrs: Vec<(&'a str, AttrSpec<'a>)>,
    vars: Vec<VarSpec<'a>>,
}

impl<'a> NetCdfBuilder<'a> {
    pub(crate) fn new(version: NetCdfVersion) -> Self {
        Self {
            version,
            dims: Vec::new(),
            global_attrs: Vec::new(),
            vars: Vec::new(),
        }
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
    ) {
        self.vars.push(VarSpec {
            name,
            dim_ids,
            attrs,
            nc_type,
            raw_bytes,
        });
    }

    pub(crate) fn build(&self) -> Vec<u8> {
        let mut header = Vec::new();
        match self.version {
            NetCdfVersion::Classic => header.extend_from_slice(b"CDF\x01"),
            NetCdfVersion::Offset64 => header.extend_from_slice(b"CDF\x02"),
        }
        header.extend_from_slice(&0u32.to_be_bytes());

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
                let vsize = pad4(var.raw_bytes.len()) as u32;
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
            begins[idx] = out.len() as u64;
            out.extend_from_slice(&var.raw_bytes);
            pad_to_4(&mut out);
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

fn nc_type_code(ty: NcType) -> u32 {
    match ty {
        NcType::Byte => 1,
        NcType::Char => 2,
        NcType::Short => 3,
        NcType::Int => 4,
        NcType::Float => 5,
        NcType::Double => 6,
    }
}

fn pad4(len: usize) -> usize {
    let rem = len % 4;
    if rem == 0 { len } else { len + (4 - rem) }
}

fn pad_to_4(buf: &mut Vec<u8>) {
    let rem = buf.len() % 4;
    if rem != 0 {
        buf.resize(buf.len() + (4 - rem), 0);
    }
}

fn write_name(buf: &mut Vec<u8>, name: &str) {
    let bytes = name.as_bytes();
    buf.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    buf.extend_from_slice(bytes);
    pad_to_4(buf);
}

fn write_attrs(buf: &mut Vec<u8>, attrs: &[(&str, AttrSpec<'_>)]) {
    if attrs.is_empty() {
        buf.extend_from_slice(&TAG_ABSENT.to_be_bytes());
        buf.extend_from_slice(&0u32.to_be_bytes());
        return;
    }
    buf.extend_from_slice(&TAG_ATTRIBUTE.to_be_bytes());
    buf.extend_from_slice(&(attrs.len() as u32).to_be_bytes());
    for (name, val) in attrs {
        write_name(buf, name);
        let AttrSpec::Chars(text) = *val;
        let bytes = text.as_bytes();
        buf.extend_from_slice(&nc_type_code(NcType::Char).to_be_bytes());
        buf.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
        buf.extend_from_slice(bytes);
        pad_to_4(buf);
    }
}

pub(crate) fn f32_bytes(vals: &[f32]) -> Vec<u8> {
    vals.iter().flat_map(|v| v.to_be_bytes()).collect()
}

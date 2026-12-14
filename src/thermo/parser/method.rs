mod xml;

use crate::error::Result;
use crate::ole::{self, CompoundFile};
use crate::thermo::cursor::{Cursor, ParseState};
use crate::thermo::types::FILE_TYPE_METHOD;
use crate::thermo::within;

use self::xml::parse_ole_sii_xml;
use super::parse_file_header;

pub(super) fn parse_method_file(cur: &mut Cursor<'_, '_>) -> Result<()> {
    parse_file_header(cur, FILE_TYPE_METHOD)?;
    let ole_size = cur.u32("MethodFile.ole_size")? as usize;
    cur.skip_pascal("MethodFile.orig_path")?;
    let n_devices = cur.u32("MethodFile.device_count")? as usize;
    for _ in 0..n_devices {
        cur.skip_pascal("MethodFile.device_display")?;
        cur.skip_pascal("MethodFile.device_storage")?;
    }
    let ole_start = cur.pos;
    let ole_end = within(ole_start, ole_size, cur.end)?;
    parse_ole_method_container(&cur.data[ole_start..ole_end], ole_start, cur.state)?;
    cur.pos = ole_end;
    Ok(())
}

fn parse_ole_method_container(
    ole_bytes: &[u8],
    ole_base: usize,
    state: &mut ParseState,
) -> Result<()> {
    let ole = CompoundFile::parse(ole_bytes).map_err(|e| e.offset_by(ole_base))?;
    for info in ole.streams() {
        let stream = ole.bytes(info);
        let extents = &info.extents;
        match info.name.as_str() {
            "LCQ Header" => parse_ole_lcq_header(&stream, ole_base, extents, state)?,
            "SiiXcalibur/Data" => parse_ole_sii_xml(&stream, ole_base, extents, state)?,
            _ => {}
        }
    }
    Ok(())
}

pub(super) fn map_ole_extents(
    extents: &[(usize, usize)],
    ole_base: usize,
    start: usize,
    end: usize,
) -> Vec<(usize, usize)> {
    ole::place(extents, start, end)
        .into_iter()
        .map(|(a, b)| (ole_base + a, ole_base + b))
        .collect()
}

fn parse_ole_lcq_header(
    stream: &[u8],
    ole_base: usize,
    extents: &[(usize, usize)],
    state: &mut ParseState,
) -> Result<()> {
    let mut sub_state = ParseState::default();
    let mut cur = Cursor::new(stream, 0, stream.len(), &mut sub_state);
    parse_file_header(&mut cur, FILE_TYPE_METHOD)?;
    for p in sub_state.persons {
        for (a, b) in map_ole_extents(extents, ole_base, p.start, p.end) {
            state.person(a, b, p.encoding);
        }
    }
    Ok(())
}

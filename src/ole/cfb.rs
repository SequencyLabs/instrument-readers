use std::array;

pub(crate) const HEADER_LEN: usize = 512;
pub(crate) const HEADER_DIFAT_AT: usize = 76;
pub(crate) const HEADER_DIFAT_SLOTS: usize = 109;
pub(crate) const DIR_ENTRY_LEN: usize = 128;
pub(crate) const MINI_SECTOR_SHIFT: u16 = 6;
pub(crate) const MINI_SECTOR_LEN: usize = 1 << MINI_SECTOR_SHIFT;

pub(crate) const MAX_REG_SECTOR: u32 = 0xFFFF_FFFA;
pub(crate) const NO_STREAM: u32 = 0xFFFF_FFFF;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Header {
    pub(crate) signature: [u8; 8],
    pub(crate) clsid: [u8; 16],
    pub(crate) minor_version: u16,
    pub(crate) major_version: u16,
    pub(crate) byte_order: u16,
    pub(crate) sector_shift: u16,
    pub(crate) mini_sector_shift: u16,
    pub(crate) reserved: [u8; 6],
    pub(crate) dir_sector_count: u32,
    pub(crate) fat_sector_count: u32,
    pub(crate) first_dir_sector: u32,
    pub(crate) transaction_signature: u32,
    pub(crate) mini_stream_cutoff: u32,
    pub(crate) first_minifat_sector: u32,
    pub(crate) minifat_sector_count: u32,
    pub(crate) first_difat_sector: u32,
    pub(crate) difat_sector_count: u32,
    pub(crate) difat: [u32; HEADER_DIFAT_SLOTS],
}

impl Header {
    pub(crate) fn decode(b: &[u8; HEADER_LEN]) -> Self {
        let u16_at = |at| u16::from_le_bytes(take(b, at));
        let u32_at = |at| u32::from_le_bytes(take(b, at));
        Self {
            signature: take(b, 0),
            clsid: take(b, 8),
            minor_version: u16_at(24),
            major_version: u16_at(26),
            byte_order: u16_at(28),
            sector_shift: u16_at(30),
            mini_sector_shift: u16_at(32),
            reserved: take(b, 34),
            dir_sector_count: u32_at(40),
            fat_sector_count: u32_at(44),
            first_dir_sector: u32_at(48),
            transaction_signature: u32_at(52),
            mini_stream_cutoff: u32_at(56),
            first_minifat_sector: u32_at(60),
            minifat_sector_count: u32_at(64),
            first_difat_sector: u32_at(68),
            difat_sector_count: u32_at(72),
            difat: array::from_fn(|i| u32_at(HEADER_DIFAT_AT + 4 * i)),
        }
    }

    pub(crate) fn sector_size(&self) -> usize {
        1 << self.sector_shift
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ObjectKind {
    Unused,
    Storage,
    Stream,
    Root,
    Unknown(u8),
}

impl From<u8> for ObjectKind {
    fn from(code: u8) -> Self {
        match code {
            0 => Self::Unused,
            1 => Self::Storage,
            2 => Self::Stream,
            5 => Self::Root,
            other => Self::Unknown(other),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DirEntry {
    pub(crate) name: [u8; 64],
    pub(crate) name_len: u16,
    pub(crate) kind: ObjectKind,
    pub(crate) color: u8,
    pub(crate) left: u32,
    pub(crate) right: u32,
    pub(crate) child: u32,
    pub(crate) clsid: [u8; 16],
    pub(crate) state_bits: u32,
    pub(crate) created: u64,
    pub(crate) modified: u64,
    pub(crate) start_sector: u32,
    pub(crate) size: u64,
}

impl DirEntry {
    pub(crate) fn decode(slot: &[u8; DIR_ENTRY_LEN]) -> Self {
        let u32_at = |at| u32::from_le_bytes(take(slot, at));
        let u64_at = |at| u64::from_le_bytes(take(slot, at));
        Self {
            name: take(slot, 0),
            name_len: u16::from_le_bytes(take(slot, 64)),
            kind: ObjectKind::from(slot[66]),
            color: slot[67],
            left: u32_at(68),
            right: u32_at(72),
            child: u32_at(76),
            clsid: take(slot, 80),
            state_bits: u32_at(96),
            created: u64_at(100),
            modified: u64_at(108),
            start_sector: u32_at(116),
            size: u64_at(120),
        }
    }

    pub(crate) fn decode_all(block: &[u8]) -> impl Iterator<Item = Self> + '_ {
        block.as_chunks().0.iter().map(Self::decode)
    }

    pub(crate) fn size_low(&self) -> u32 {
        self.size as u32
    }
}

pub(crate) fn u32s(block: &[u8]) -> impl Iterator<Item = u32> + '_ {
    block
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&b| u32::from_le_bytes(b))
}

pub(crate) fn sector_offset(file_len: usize, sector_size: usize, sector: u32) -> Option<usize> {
    let at = (sector as usize).checked_add(1)?.checked_mul(sector_size)?;
    at.checked_add(sector_size)
        .is_some_and(|end| end <= file_len)
        .then_some(at)
}

fn take<const N: usize>(b: &[u8], at: usize) -> [u8; N] {
    array::from_fn(|i| b[at + i])
}

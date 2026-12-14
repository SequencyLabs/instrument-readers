use crate::binary::utf16;
use crate::document::Encoding;
use crate::error::{Error, Kind, Result};
use crate::span::MaskedField;
use crate::thermo::{bad, err};

#[derive(Default)]
pub(crate) struct ParseState {
    pub(crate) persons: Vec<MaskedField>,
}

impl ParseState {
    pub(crate) fn person(&mut self, start: usize, end: usize, encoding: Encoding) {
        if start < end {
            self.persons.push(MaskedField {
                start,
                end,
                encoding,
            });
        }
    }
}

pub(crate) struct Cursor<'a, 's> {
    pub(crate) data: &'a [u8],
    pub(crate) pos: usize,
    pub(crate) end: usize,
    pub(crate) state: &'s mut ParseState,
}

macro_rules! numbers {
    ($($name:ident: $ty:ty;)*) => {$(
        pub(crate) fn $name(&mut self, what: &'static str) -> Result<$ty> {
            self.array(what).map(<$ty>::from_le_bytes)
        }
    )*};
}

impl<'a, 's> Cursor<'a, 's> {
    pub(crate) fn new(data: &'a [u8], pos: usize, end: usize, state: &'s mut ParseState) -> Self {
        Self {
            data,
            pos,
            end,
            state,
        }
    }

    pub(crate) fn rem(&self) -> usize {
        self.end.saturating_sub(self.pos)
    }

    fn short(&self, need: usize, what: &str) -> Error {
        let have = self.rem();
        if self.end == self.data.len() {
            bad(Kind::Truncated { need, have }).at(self.pos)
        } else {
            err(
                self.pos,
                format!("{what} needs {need} bytes, but its region has {have}"),
            )
        }
    }

    pub(crate) fn bytes(&mut self, n: usize, what: &'static str) -> Result<&'a [u8]> {
        let start = self.pos;
        let next = start
            .checked_add(n)
            .filter(|&e| e <= self.end)
            .ok_or_else(|| self.short(n, what))?;
        self.pos = next;
        Ok(&self.data[start..next])
    }

    pub(crate) fn skip(&mut self, n: usize, what: &'static str) -> Result<()> {
        self.bytes(n, what).map(drop)
    }

    pub(crate) fn array<const N: usize>(&mut self, what: &'static str) -> Result<[u8; N]> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.bytes(N, what)?);
        Ok(out)
    }

    numbers! {
        u16: u16;
        u32: u32;
        u64: u64;
        f64: f64;
    }

    pub(crate) fn pascal_utf16(&mut self, what: &'static str) -> Result<String> {
        let len_at = self.pos;
        let chars = self.u32(what)? as usize;
        let byte_len = chars
            .checked_mul(2)
            .ok_or_else(|| err(len_at, format!("{what} UTF-16LE length overflow ({chars})")))?;
        let start = self.pos;
        let payload = self.bytes(byte_len, what)?;
        utf16(payload, u16::from_le_bytes)
            .ok_or_else(|| err(start, format!("invalid UTF-16LE in {what}")))
    }

    pub(crate) fn skip_pascal(&mut self, what: &'static str) -> Result<()> {
        let len_at = self.pos;
        let chars = self.u32(what)? as usize;
        let byte_len = chars
            .checked_mul(2)
            .ok_or_else(|| err(len_at, format!("{what} UTF-16LE length overflow ({chars})")))?;
        self.skip(byte_len, what)
    }

    pub(crate) fn slot(
        &mut self,
        byte_len: usize,
        encoding: Encoding,
        person: bool,
        what: &'static str,
    ) -> Result<&'a [u8]> {
        let start = self.pos;
        let slot = self.bytes(byte_len, what)?;
        let active = if encoding == Encoding::Utf16Le {
            2 * slot
                .as_chunks::<2>()
                .0
                .iter()
                .rposition(|&u| u != [0, 0])
                .map_or(0, |i| i + 1)
        } else {
            slot.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1)
        };
        if person {
            self.state.person(start, start + active, encoding);
        }
        Ok(&slot[..active])
    }

    pub(crate) fn login(&mut self, byte_len: usize, what: &'static str) -> Result<String> {
        let start = self.pos;
        let active = self.slot(byte_len, Encoding::Utf16Le, true, what)?;
        let mut text = utf16(active, u16::from_le_bytes)
            .ok_or_else(|| err(start, format!("invalid UTF-16LE in fixed slot {what}")))?;
        text.truncate(text.find('\0').unwrap_or(text.len()));
        Ok(text)
    }
}

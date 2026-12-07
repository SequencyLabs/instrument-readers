//! Strict little-endian binary cursor with full byte-span accounting for Thermo Finnigan files.

use crate::error::{InstrumentError, Result};
use crate::thermo::types::{ByteSpan, FieldKind, StringEncoding, StringField, StringRole};

/// Shared accumulation state while parsing a Thermo `.raw` or `.sld` file from byte 0 to EOF.
#[derive(Default)]
pub(crate) struct ParseState {
    pub(crate) spans: Vec<ByteSpan>,
    pub(crate) strings: Vec<StringField>,
    pub(crate) zero_masked: Vec<(usize, usize)>,
}

impl ParseState {
    #[inline]
    pub(crate) fn record_span(&mut self, start: usize, end: usize, kind: FieldKind) {
        if start < end {
            self.spans.push(ByteSpan { start, end, kind });
        }
    }

    #[inline]
    pub(crate) fn record_string(&mut self, field: StringField) {
        self.strings.push(field);
    }

    #[inline]
    pub(crate) fn record_zero_masked(&mut self, start: usize, end: usize) {
        if start < end {
            self.zero_masked.push((start, end));
        }
    }
}

/// Bounded little-endian cursor over a slice of the outer Thermo file that assigns every read byte
/// to a typed [`FieldKind`].
pub(crate) struct Cursor<'a, 's> {
    pub(crate) data: &'a [u8],
    pub(crate) pos: usize,
    pub(crate) end: usize,
    pub(crate) state: &'s mut ParseState,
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

    #[inline]
    pub(crate) fn rem(&self) -> usize {
        self.end.saturating_sub(self.pos)
    }

    pub(crate) fn err(&self, at: usize, msg: impl Into<String>) -> InstrumentError {
        InstrumentError::InvalidThermo(format!("byte {at}: {}", msg.into()))
    }

    fn take(&mut self, n: usize, what: &str, kind: FieldKind) -> Result<&'a [u8]> {
        let start = self.pos;
        let next = start
            .checked_add(n)
            .filter(|&e| e <= self.end)
            .ok_or_else(|| {
                self.err(
                    start,
                    format!(
                        "expected {n} bytes for {what}, only {} bytes remaining (region ends at {})",
                        self.rem(),
                        self.end
                    ),
                )
            })?;
        self.pos = next;
        self.state.record_span(start, next, kind);
        Ok(&self.data[start..next])
    }

    pub(crate) fn fixed(&mut self, n: usize, what: &str) -> Result<&'a [u8]> {
        self.take(n, what, FieldKind::Fixed)
    }

    /// Reads `n` reserved bytes and refuses if any byte is non-zero.
    pub(crate) fn fixed_zeros(&mut self, n: usize, what: &str) -> Result<()> {
        let start = self.pos;
        let bytes = self.take(n, what, FieldKind::Fixed)?;
        reserved_zeros(bytes, start, what)
    }

    /// Reads `N` fixed bytes as an array.
    pub(crate) fn array<const N: usize>(&mut self, what: &str) -> Result<[u8; N]> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.take(N, what, FieldKind::Fixed)?);
        Ok(out)
    }

    pub(crate) fn numeric_array(&mut self, n: usize, what: &str) -> Result<&'a [u8]> {
        self.take(n, what, FieldKind::NumericArray)
    }

    pub(crate) fn u8(&mut self, what: &str) -> Result<u8> {
        let b = self.take(1, what, FieldKind::Number)?;
        Ok(b[0])
    }

    pub(crate) fn u8_fixed(&mut self, what: &str) -> Result<u8> {
        let b = self.take(1, what, FieldKind::Fixed)?;
        Ok(b[0])
    }

    pub(crate) fn i16(&mut self, what: &str) -> Result<i16> {
        let b = self.take(2, what, FieldKind::Number)?;
        Ok(i16::from_le_bytes([b[0], b[1]]))
    }

    pub(crate) fn u16(&mut self, what: &str) -> Result<u16> {
        let b = self.take(2, what, FieldKind::Number)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    pub(crate) fn u16_fixed(&mut self, what: &str) -> Result<u16> {
        let b = self.take(2, what, FieldKind::Fixed)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    pub(crate) fn i32(&mut self, what: &str) -> Result<i32> {
        let b = self.take(4, what, FieldKind::Number)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub(crate) fn u32(&mut self, what: &str) -> Result<u32> {
        let b = self.take(4, what, FieldKind::Number)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub(crate) fn u32_fixed(&mut self, what: &str) -> Result<u32> {
        let b = self.take(4, what, FieldKind::Fixed)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub(crate) fn u64_fixed(&mut self, what: &str) -> Result<u64> {
        let b = self.take(8, what, FieldKind::Fixed)?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    pub(crate) fn f32(&mut self, what: &str) -> Result<f32> {
        let b = self.take(4, what, FieldKind::Number)?;
        Ok(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub(crate) fn f64(&mut self, what: &str) -> Result<f64> {
        let b = self.take(8, what, FieldKind::Number)?;
        Ok(f64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    /// Reads a Finnigan Pascal UTF-16LE string: `u32(char_count)` followed by `char_count * 2`
    /// UTF-16LE bytes. Validates strict UTF-16LE and records the string span.
    pub(crate) fn pascal_utf16(&mut self, role: StringRole, what: &str) -> Result<String> {
        let len_at = self.pos;
        let chars = self.u32_fixed(what)? as usize;
        let byte_len = chars.checked_mul(2).ok_or_else(|| {
            self.err(len_at, format!("{what} UTF-16LE length overflow ({chars})"))
        })?;
        let start = self.pos;
        let payload = self.take(
            byte_len,
            what,
            FieldKind::String(StringEncoding::Utf16Le, role),
        )?;
        let text = decode_strict_utf16le(payload)
            .map_err(|msg| self.err(start, format!("invalid UTF-16LE in {what}: {msg}")))?;
        self.state.record_string(StringField::contiguous(
            start,
            start + byte_len,
            StringEncoding::Utf16Le,
            role,
            text.clone(),
        ));
        Ok(text)
    }

    /// Reads a fixed-width NUL-padded UTF-16LE slot of `byte_len` (even) bytes.
    ///
    /// Covers up to the last non-zero UTF-16LE code unit as `FieldKind::String(Utf16Le, role)` so
    /// stale post-NUL characters (left when Thermo clears a buffer via `buf[0] = 0`) are still
    /// typed and masked, while trailing all-zero padding is `FieldKind::Fixed`. Returns the active
    /// string before the first NUL.
    pub(crate) fn fixed_utf16_slot(
        &mut self,
        byte_len: usize,
        role: StringRole,
        what: &str,
    ) -> Result<String> {
        if !byte_len.is_multiple_of(2) {
            return Err(self.err(self.pos, format!("{what} byte length {byte_len} is odd")));
        }
        let start = self.pos;
        let end = start
            .checked_add(byte_len)
            .filter(|&e| e <= self.end)
            .ok_or_else(|| {
                self.err(
                    start,
                    format!(
                        "expected {byte_len} bytes for {what}, only {} remaining",
                        self.rem()
                    ),
                )
            })?;
        let slice = &self.data[start..end];
        let units: Vec<u16> = slice
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&p| u16::from_le_bytes(p))
            .collect();
        let active_units = units.iter().rposition(|&u| u != 0).map_or(0, |idx| idx + 1);
        let full_text = String::from_utf16(&units[..active_units])
            .map_err(|_| self.err(start, format!("invalid UTF-16LE in fixed slot {what}")))?;
        let nul_units = units[..active_units]
            .iter()
            .position(|&u| u == 0)
            .unwrap_or(active_units);
        let active_text = String::from_utf16(&units[..nul_units])
            .map_err(|_| self.err(start, format!("invalid UTF-16LE in fixed slot {what}")))?;
        let text_end = start + active_units * 2;
        if start < text_end {
            self.state.record_span(
                start,
                text_end,
                FieldKind::String(StringEncoding::Utf16Le, role),
            );
        }
        if text_end < end {
            self.state.record_span(text_end, end, FieldKind::Fixed);
        }
        self.state.record_string(StringField::contiguous(
            start,
            text_end,
            StringEncoding::Utf16Le,
            role,
            full_text,
        ));
        self.pos = end;
        Ok(active_text)
    }

    /// Reads a fixed-width NUL-padded 8-bit ASCII/Latin-1 slot (`GenericDataDescriptor` type 12).
    ///
    /// Covers up to the last non-zero byte as `FieldKind::String(Ascii, role)` so stale post-NUL
    /// buffer bytes are typed and masked.
    pub(crate) fn fixed_ascii_slot(
        &mut self,
        byte_len: usize,
        role: StringRole,
        what: &str,
    ) -> Result<String> {
        let start = self.pos;
        let end = start
            .checked_add(byte_len)
            .filter(|&e| e <= self.end)
            .ok_or_else(|| {
                self.err(
                    start,
                    format!(
                        "expected {byte_len} bytes for {what}, only {} remaining",
                        self.rem()
                    ),
                )
            })?;
        let slice = &self.data[start..end];
        let active_len = slice.iter().rposition(|&b| b != 0).map_or(0, |idx| idx + 1);
        let nul_pos = slice[..active_len]
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(active_len);
        let full_text: String = slice[..active_len].iter().map(|&b| char::from(b)).collect();
        let active_text: String = slice[..nul_pos].iter().map(|&b| char::from(b)).collect();
        let text_end = start + active_len;
        if start < text_end {
            self.state.record_span(
                start,
                text_end,
                FieldKind::String(StringEncoding::Ascii, role),
            );
        }
        if text_end < end {
            self.state.record_span(text_end, end, FieldKind::Fixed);
        }
        self.state.record_string(StringField::contiguous(
            start,
            text_end,
            StringEncoding::Ascii,
            role,
            full_text,
        ));
        self.pos = end;
        Ok(active_text)
    }
}

/// Strictly decodes an even-length UTF-16LE byte slice into a Rust `String`.
/// Refuses reserved bytes read at outer-file offset `start` unless every one is zero.
pub(crate) fn reserved_zeros(bytes: &[u8], start: usize, what: &str) -> Result<()> {
    match bytes.iter().position(|&b| b != 0) {
        Some(rel) => Err(InstrumentError::InvalidThermo(format!(
            "byte {}: unexpected non-zero byte 0x{:02x} in reserved {what}",
            start + rel,
            bytes[rel]
        ))),
        None => Ok(()),
    }
}

pub(crate) fn decode_strict_utf16le(bytes: &[u8]) -> std::result::Result<String, &'static str> {
    if !bytes.len().is_multiple_of(2) {
        return Err("odd byte count");
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&p| u16::from_le_bytes(p))
        .collect();
    String::from_utf16(&units).map_err(|_| "unpaired UTF-16 surrogate")
}

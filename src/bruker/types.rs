use crate::bruker::jcamp::{Line, rtrim_hws, skip_hws};
use crate::bruker::malformed;
use crate::document::Encoding;
use crate::error::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StringRole {
    Owner,
    User,
    LoginStamp,
    AuditWho,
    XmlPerson,
    Path,
    Timestamp,
    Text,
}

impl StringRole {
    #[must_use]
    pub(crate) const fn is_personal(self) -> bool {
        matches!(
            self,
            Self::Owner | Self::User | Self::LoginStamp | Self::AuditWho | Self::XmlPerson
        )
    }
}

pub(crate) type FieldKind = crate::span::FieldKind<StringRole>;
pub(crate) type ByteSpan = crate::span::ByteSpan<FieldKind>;
pub(crate) type StringField = crate::span::StringField<StringRole>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BrukerFileKind {
    Unread,
    Jcamp,
    AuditTrail,
    UxnmrInfo,
    VtcPidSettings,
    PeakListXml,
    MultipletTable,
    IntegralsTable,
    ParmTable,
    PeakTable,
    RegionList,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Record {
    pub key: String,
    pub start: usize,
    pub(crate) values: usize,
    pub(crate) count: Option<usize>,
}

#[derive(Debug, Clone)]
pub(crate) struct ParsedBrukerFile {
    pub kind: BrukerFileKind,
    pub spans: Vec<ByteSpan>,
    pub records: Vec<Record>,
}

impl ParsedBrukerFile {
    pub(crate) fn people(
        kind: BrukerFileKind,
        data: &[u8],
        people: impl IntoIterator<Item = (usize, usize, StringRole)>,
    ) -> Self {
        let spans = people
            .into_iter()
            .filter(|&(start, end, _)| start < end)
            .map(|(start, end, role)| {
                let encoding = if data[start..end].is_ascii() {
                    Encoding::Ascii
                } else {
                    Encoding::Utf8
                };
                ByteSpan {
                    start,
                    end,
                    kind: FieldKind::String(encoding, role),
                }
            })
            .collect();
        Self {
            kind,
            spans,
            records: Vec::new(),
        }
    }

    pub(crate) fn strings(&self) -> impl Iterator<Item = StringField> + '_ {
        self.spans.iter().filter_map(ByteSpan::string)
    }
}

pub(crate) struct SpanBuilder<'a> {
    data: &'a [u8],
    pos: usize,
    spans: Vec<ByteSpan>,
    records: Vec<Record>,
    foreign: bool,
}

impl<'a> SpanBuilder<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            spans: Vec::new(),
            records: Vec::new(),
            foreign: false,
        }
    }

    pub(crate) const fn set_foreign(&mut self, foreign: bool) {
        self.foreign = foreign;
    }

    pub(crate) fn mark(&mut self, key: &str, values: usize) {
        self.records.push(Record {
            key: key.to_owned(),
            start: self.pos,
            values,
            count: None,
        });
    }

    pub(crate) fn mark_array(&mut self, values: usize, count: usize) {
        if let Some(record) = self.records.last_mut() {
            record.values = values;
            record.count = Some(count);
        }
    }

    pub(crate) const fn pos(&self) -> usize {
        self.pos
    }

    fn ahead(&self, end: usize) -> Result<&'a [u8]> {
        self.data.get(self.pos..end).ok_or_else(|| {
            let len = self.data.len();
            malformed(
                self.pos,
                format!("span to byte {end} is outside the {len}-byte file"),
            )
        })
    }

    pub(crate) fn emit_fixed(&mut self, expected: &[u8]) -> Result<()> {
        if !self.data[self.pos..].starts_with(expected) {
            return Err(malformed(self.pos, "expected fixed literal"));
        }
        self.emit(self.pos + expected.len(), FieldKind::Fixed)
    }

    pub(crate) fn emit_whitespace(&mut self, end: usize) -> Result<()> {
        if !self
            .ahead(end)?
            .iter()
            .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
        {
            return Err(malformed(self.pos, "unexpected non-whitespace bytes"));
        }
        self.emit(end, FieldKind::Fixed)
    }

    pub(crate) fn blank(&mut self, line: Line) -> Result<bool> {
        let blank = self.data[line.start..line.end]
            .iter()
            .all(u8::is_ascii_whitespace);
        if blank {
            self.emit_whitespace(line.next)?;
        }
        Ok(blank)
    }

    pub(crate) fn row(
        &mut self,
        line: Line,
        field: impl FnOnce(&mut Self, usize) -> Result<()>,
    ) -> Result<()> {
        let start = skip_hws(self.data, line.start, line.end);
        self.emit_whitespace(start)?;
        field(self, rtrim_hws(self.data, start, line.end))?;
        self.emit_whitespace(line.next)
    }

    pub(crate) fn numeric_row(&mut self, line: Line) -> Result<()> {
        if self.blank(line)? {
            return Ok(());
        }
        self.row(line, Self::emit_numeric_array)
    }

    pub(crate) fn text_row(&mut self, line: Line, role: StringRole) -> Result<()> {
        self.row(line, |b, end| b.emit_string(end, role))
    }

    pub(crate) fn tokens(
        &mut self,
        end: usize,
        mut token: impl FnMut(&mut Self, usize) -> Result<()>,
    ) -> Result<()> {
        while self.pos < end {
            let start = skip_hws(self.data, self.pos, end);
            self.emit_whitespace(start)?;
            if start == end {
                break;
            }
            let stop = start
                + self.data[start..end]
                    .iter()
                    .take_while(|c| !c.is_ascii_whitespace())
                    .count();
            if stop == start {
                return Err(malformed(start, "whitespace other than a space or tab"));
            }
            token(self, stop)?;
        }
        Ok(())
    }

    pub(crate) fn emit_number(&mut self, end: usize) -> Result<()> {
        self.emit(end, FieldKind::Number)
    }

    pub(crate) fn emit_numeric_array(&mut self, end: usize) -> Result<()> {
        self.emit(end, FieldKind::NumericArray)
    }

    pub(crate) fn emit_string(&mut self, end: usize, role: StringRole) -> Result<()> {
        if end == self.pos {
            return Ok(());
        }
        let slice = self.ahead(end)?;
        let encoding = if slice.is_ascii() {
            Encoding::Ascii
        } else if self.foreign {
            Encoding::detect(slice)
        } else {
            std::str::from_utf8(slice).map_err(|_| malformed(self.pos, "invalid UTF-8"))?;
            Encoding::Utf8
        };
        self.emit(end, FieldKind::String(encoding, role))
    }

    fn emit(&mut self, end: usize, kind: FieldKind) -> Result<()> {
        if end == self.pos {
            return Ok(());
        }
        self.ahead(end)?;
        let start = self.pos;
        self.pos = end;
        if let Some(last) = self.spans.last_mut()
            && last.kind == kind
            && matches!(
                kind,
                FieldKind::Fixed | FieldKind::Number | FieldKind::NumericArray
            )
            && last.end == start
        {
            last.end = end;
        } else {
            self.spans.push(ByteSpan { start, end, kind });
        }
        Ok(())
    }

    pub(crate) fn finish(self, kind: BrukerFileKind) -> Result<ParsedBrukerFile> {
        if self.pos != self.data.len() {
            let left = self.data.len() - self.pos;
            return Err(malformed(
                self.pos,
                format!("{left} unaccounted trailing bytes"),
            ));
        }
        Ok(ParsedBrukerFile {
            kind,
            spans: self.spans,
            records: self.records,
        })
    }
}

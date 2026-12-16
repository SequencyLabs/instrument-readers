use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use super::{ByteSpan, FieldKind, ParsedFile};
use super::{bad, malformed, seven_bit_len, truncated, uncovered};
use crate::document::Encoding;
use crate::error::{Kind, Result};
use crate::span::MaskedField;

const MAX_DEPTH: usize = 256;
const HISTORY_CLASS: &str = "Agilent.MassSpectrometry.DataAnalysis.XYProcessingHistory";
const PERSON_MEMBERS: [&str; 4] = ["m_analyst", "m_login", "m_operator", "m_userName"];

const STREAM_HEADER: [u8; 17] = [
    0, 1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 1, 0, 0, 0, 0, 0, 0, 0,
];

macro_rules! coded {
    ($name:ident { $($variant:ident = $code:literal,)+ }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum $name {
            $($variant,)+
        }

        impl TryFrom<u8> for $name {
            type Error = u8;

            fn try_from(code: u8) -> std::result::Result<Self, u8> {
                match code {
                    $($code => Ok(Self::$variant),)+
                    other => Err(other),
                }
            }
        }
    };
}

coded!(RecordType {
    SerializedStreamHeader = 0,
    ClassWithId = 1,
    SystemClassWithMembers = 2,
    ClassWithMembers = 3,
    SystemClassWithMembersAndTypes = 4,
    ClassWithMembersAndTypes = 5,
    BinaryObjectString = 6,
    BinaryArray = 7,
    MemberPrimitiveTyped = 8,
    MemberReference = 9,
    ObjectNull = 10,
    MessageEnd = 11,
    BinaryLibrary = 12,
    ObjectNullMultiple256 = 13,
    ObjectNullMultiple = 14,
    ArraySinglePrimitive = 15,
    ArraySingleObject = 16,
    ArraySingleString = 17,
});

coded!(Primitive {
    Boolean = 1,
    Byte = 2,
    Char = 3,
    Decimal = 5,
    Double = 6,
    Int16 = 7,
    Int32 = 8,
    Int64 = 9,
    SByte = 10,
    Single = 11,
    TimeSpan = 12,
    DateTime = 13,
    UInt16 = 14,
    UInt32 = 15,
    UInt64 = 16,
    Null = 17,
    String = 18,
});

impl Primitive {
    const fn fixed_size(self) -> Option<usize> {
        match self {
            Self::Boolean | Self::Byte | Self::SByte => Some(1),
            Self::Int16 | Self::UInt16 => Some(2),
            Self::Int32 | Self::Single | Self::UInt32 => Some(4),
            Self::Double | Self::Int64 | Self::TimeSpan | Self::DateTime | Self::UInt64 => Some(8),
            Self::Char | Self::Decimal | Self::Null | Self::String => None,
        }
    }
}

#[derive(Debug)]
struct ClassDef<'a> {
    name: &'a str,
    members: Vec<&'a str>,
    types: Option<Vec<Option<u8>>>,
}

#[derive(Debug)]
enum ValueNode {
    Ref(i32),
    Nulls(usize),
    Other,
}

#[derive(Debug)]
struct RecordedString {
    at: usize,
    len: usize,
    is_person: bool,
}

#[derive(Default)]
struct StreamGraph<'a> {
    classes: HashMap<i32, Rc<ClassDef<'a>>>,
    str_objs: HashMap<i32, usize>,
    strings: Vec<RecordedString>,
    person_refs: Vec<i32>,
}

struct Parser<'a> {
    data: &'a [u8],
    at: usize,
    slots: usize,
    members: usize,
    spans: Vec<ByteSpan>,
    mask_spans: Vec<MaskedField>,
    stream: StreamGraph<'a>,
}

pub(crate) fn parse_qual_result(data: &[u8]) -> Result<ParsedFile> {
    parse(data).map_err(|e| e.in_file("QualResult.bin"))
}

fn parse(data: &[u8]) -> Result<ParsedFile> {
    let mut p = Parser::new(data);

    if !data.starts_with(&STREAM_HEADER) {
        return Err(malformed("no MS-NRBF stream header").at(0));
    }
    while p.at < data.len() {
        if !data[p.at..].starts_with(&STREAM_HEADER) {
            p.take(data.len() - p.at, FieldKind::String(Encoding::Bytes, ()))?;
            break;
        }
        p.stream = StreamGraph::default();
        p.read_stream()?;
        p.mask_persons();
    }

    let parsed = ParsedFile {
        len: data.len(),
        spans: p.spans,
        mask_spans: p.mask_spans,
    };
    crate::span::verify_coverage(&parsed.spans, parsed.len).map_err(uncovered)?;
    Ok(parsed)
}

impl<'a> Parser<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            at: 0,
            slots: data.len(),
            members: data.len(),
            spans: Vec::new(),
            mask_spans: Vec::new(),
            stream: StreamGraph::default(),
        }
    }

    fn read_stream(&mut self) -> Result<()> {
        while self.at < self.data.len() {
            if self.record(0, false)?.0 == RecordType::MessageEnd {
                return Ok(());
            }
        }
        Err(malformed("MS-NRBF stream ends without MessageEnd").at(self.at))
    }

    fn push_span(&mut self, start: usize, end: usize, kind: FieldKind) {
        if start >= end {
            return;
        }
        if let Some(last) = self.spans.last_mut()
            && last.end == start
            && last.kind == kind
            && matches!(kind, FieldKind::Fixed | FieldKind::Number)
        {
            last.end = end;
            return;
        }
        self.spans.push(ByteSpan { start, end, kind });
    }

    fn take(&mut self, n: usize, kind: FieldKind) -> Result<Range<usize>> {
        let end = self
            .at
            .checked_add(n)
            .filter(|&e| e <= self.data.len())
            .ok_or_else(|| truncated(n, self.data.len(), self.at))?;
        let r = self.at..end;
        self.at = end;
        self.push_span(r.start, r.end, kind);
        Ok(r)
    }

    fn u8(&mut self, kind: FieldKind) -> Result<u8> {
        let r = self.take(1, kind)?;
        Ok(self.data[r.start])
    }

    fn i32(&mut self, kind: FieldKind) -> Result<i32> {
        let r = self.take(4, kind)?;
        let mut b = [0u8; 4];
        b.copy_from_slice(&self.data[r]);
        Ok(i32::from_le_bytes(b))
    }

    fn count(&mut self) -> Result<usize> {
        let at = self.at;
        usize::try_from(self.i32(FieldKind::Fixed)?)
            .map_err(|_| malformed("negative MS-NRBF count").at(at))
    }

    fn lps(&mut self) -> Result<(usize, &'a str)> {
        let (n, prefix) = seven_bit_len(self.data, self.at)?;
        self.take(prefix, FieldKind::Fixed)?;
        let r = self.take(n, FieldKind::String(Encoding::Utf8, ()))?;
        let text = std::str::from_utf8(&self.data[r.clone()])
            .map_err(|e| malformed(format!("string is not UTF-8: {e}")).at(r.start))?;
        Ok((r.start, text))
    }

    fn recorded_string(&mut self, is_person: bool) -> Result<usize> {
        let (at, text) = self.lps()?;
        self.stream.strings.push(RecordedString {
            at,
            len: text.len(),
            is_person,
        });
        Ok(self.stream.strings.len() - 1)
    }

    fn primitive(&mut self, code: u8, is_person: bool) -> Result<ValueNode> {
        let kind = Primitive::try_from(code)
            .map_err(|code| bad(Kind::unsupported(format!("primitive type {code}"))).at(self.at))?;
        self.value(kind, is_person)
    }

    fn value(&mut self, kind: Primitive, is_person: bool) -> Result<ValueNode> {
        match kind {
            Primitive::Decimal | Primitive::String => {
                self.recorded_string(is_person)?;
                return Ok(ValueNode::Other);
            }
            Primitive::Char => {
                return Err(bad(Kind::unsupported("Char primitive")).at(self.at));
            }
            _ => {}
        }
        if let Some(size) = kind.fixed_size() {
            self.take(size, FieldKind::Number)?;
        }
        Ok(ValueNode::Other)
    }

    fn member_type(&mut self, binary: u8) -> Result<Option<u8>> {
        Ok(match binary {
            0 => Some(self.u8(FieldKind::Fixed)?),
            1 | 2 | 5 | 6 => None,
            3 => {
                self.lps()?;
                None
            }
            4 => {
                self.lps()?;
                self.i32(FieldKind::Fixed)?;
                None
            }
            7 => {
                self.u8(FieldKind::Fixed)?;
                None
            }
            _ => return Err(bad(Kind::unsupported(format!("binary type {binary}"))).at(self.at)),
        })
    }

    fn read_class(&mut self, typed: bool, has_lib: bool) -> Result<(i32, Rc<ClassDef<'a>>)> {
        let id = self.i32(FieldKind::Fixed)?;
        let name = self.lps()?.1;
        let n = self.count()?;
        if n > self.data.len() - self.at {
            return Err(malformed("class declares more members than bytes left").at(self.at));
        }
        let mut members = Vec::with_capacity(n);
        for _ in 0..n {
            members.push(self.lps()?.1);
        }
        let types = if typed {
            let range = self.take(n, FieldKind::Fixed)?;
            Some(
                range
                    .map(|i| self.member_type(self.data[i]))
                    .collect::<Result<_>>()?,
            )
        } else {
            None
        };
        if has_lib {
            self.i32(FieldKind::Fixed)?;
        }
        Ok((
            id,
            Rc::new(ClassDef {
                name,
                members,
                types,
            }),
        ))
    }

    fn read_object(
        &mut self,
        id: i32,
        class: &Rc<ClassDef<'a>>,
        depth: usize,
    ) -> Result<ValueNode> {
        self.members = self
            .members
            .checked_sub(class.members.len())
            .ok_or_else(|| {
                malformed("objects hold more members than the file has bytes").at(self.at)
            })?;
        self.stream.classes.insert(id, class.clone());
        let is_history = class.name == HISTORY_CLASS;
        for (i, &member) in class.members.iter().enumerate() {
            let is_person = is_history && PERSON_MEMBERS.contains(&member);
            let value = match class.types.as_ref().and_then(|t| t[i]) {
                Some(code) if Primitive::try_from(code) == Ok(Primitive::Null) => {
                    return Err(malformed("a member is typed Null").at(self.at));
                }
                Some(code) => self.primitive(code, is_person)?,
                None => self.record(depth + 1, is_person)?.1,
            };
            if is_person && let ValueNode::Ref(ref_id) = value {
                self.stream.person_refs.push(ref_id);
            }
        }
        Ok(ValueNode::Ref(id))
    }

    fn read_object_array(&mut self, n: usize, depth: usize) -> Result<()> {
        self.slots = self.slots.checked_sub(n).ok_or_else(|| {
            malformed("object arrays hold more slots than the file has bytes").at(self.at)
        })?;
        let mut items = 0;
        while items < n {
            let at = self.at;
            match self.record(depth + 1, false)?.1 {
                ValueNode::Nulls(nulls) if nulls > n - items => {
                    return Err(malformed(format!("{nulls} nulls overrun the array")).at(at));
                }
                ValueNode::Nulls(nulls) => items += nulls,
                _ => items += 1,
            }
        }
        Ok(())
    }

    fn read_primitive_array(&mut self, n: usize, code: u8) -> Result<()> {
        let kind = match Primitive::try_from(code) {
            Ok(kind) => kind,
            Err(_) if n == 0 => return Ok(()),
            Err(code) => {
                return Err(bad(Kind::unsupported(format!("primitive type {code}"))).at(self.at));
            }
        };
        match kind {
            Primitive::Char | Primitive::SByte | Primitive::Null => Err(bad(Kind::unsupported(
                format!("primitive array element type {code}"),
            ))
            .at(self.at)),
            Primitive::Decimal | Primitive::String => {
                for _ in 0..n {
                    self.value(kind, false)?;
                }
                Ok(())
            }
            fixed => {
                let total = fixed
                    .fixed_size()
                    .and_then(|size| n.checked_mul(size))
                    .ok_or_else(|| malformed("numeric array size overflows").at(self.at))?;
                self.take(total, FieldKind::NumericArray)?;
                Ok(())
            }
        }
    }

    fn record(&mut self, depth: usize, is_person: bool) -> Result<(RecordType, ValueNode)> {
        if depth > MAX_DEPTH {
            return Err(malformed(format!("records nest deeper than {MAX_DEPTH}")).at(self.at));
        }
        let at = self.at;
        let kind = RecordType::try_from(self.u8(FieldKind::Fixed)?)
            .map_err(|kind| bad(Kind::unsupported(format!("MS-NRBF record type {kind}"))).at(at))?;
        let node = match kind {
            RecordType::SerializedStreamHeader => {
                self.take(16, FieldKind::Fixed)?;
                ValueNode::Other
            }
            RecordType::ClassWithId => {
                let id = self.i32(FieldKind::Fixed)?;
                let of = self.i32(FieldKind::Fixed)?;
                let class = self.stream.classes.get(&of).cloned().ok_or_else(|| {
                    malformed(format!("ClassWithId names unknown metadata {of}")).at(at)
                })?;
                self.read_object(id, &class, depth)?
            }
            RecordType::SystemClassWithMembers
            | RecordType::ClassWithMembers
            | RecordType::SystemClassWithMembersAndTypes
            | RecordType::ClassWithMembersAndTypes => {
                let typed = matches!(
                    kind,
                    RecordType::SystemClassWithMembersAndTypes
                        | RecordType::ClassWithMembersAndTypes
                );
                let has_lib = matches!(
                    kind,
                    RecordType::ClassWithMembers | RecordType::ClassWithMembersAndTypes
                );
                let (id, class) = self.read_class(typed, has_lib)?;
                self.read_object(id, &class, depth)?
            }
            RecordType::BinaryObjectString => {
                let id = self.i32(FieldKind::Fixed)?;
                let idx = self.recorded_string(is_person)?;
                self.stream.str_objs.insert(id, idx);
                ValueNode::Other
            }
            RecordType::BinaryArray => {
                let id = self.i32(FieldKind::Fixed)?;
                let shape = self.u8(FieldKind::Fixed)?;
                let rank = self.count()?;
                if rank > 32 {
                    return Err(malformed(format!("BinaryArray rank {rank} exceeds 32")).at(at));
                }
                let mut n = 1usize;
                for _ in 0..rank {
                    n = n
                        .checked_mul(self.count()?)
                        .ok_or_else(|| malformed("BinaryArray element count overflows").at(at))?;
                }
                if matches!(shape, 3..=5) {
                    self.take(4 * rank, FieldKind::Fixed)?;
                }
                let binary = self.u8(FieldKind::Fixed)?;
                match self.member_type(binary)? {
                    Some(code) => self.read_primitive_array(n, code)?,
                    None => self.read_object_array(n, depth)?,
                }
                ValueNode::Ref(id)
            }
            RecordType::MemberPrimitiveTyped => {
                let prim = self.u8(FieldKind::Fixed)?;
                self.primitive(prim, is_person)?
            }
            RecordType::MemberReference => ValueNode::Ref(self.i32(FieldKind::Fixed)?),
            RecordType::ObjectNull | RecordType::MessageEnd => ValueNode::Other,
            RecordType::BinaryLibrary => {
                self.i32(FieldKind::Fixed)?;
                self.lps()?;
                ValueNode::Other
            }
            RecordType::ObjectNullMultiple256 => {
                ValueNode::Nulls(usize::from(self.u8(FieldKind::Fixed)?))
            }
            RecordType::ObjectNullMultiple => ValueNode::Nulls(self.count()?),
            RecordType::ArraySinglePrimitive => {
                let id = self.i32(FieldKind::Fixed)?;
                let n = self.count()?;
                let code = self.u8(FieldKind::Fixed)?;
                self.read_primitive_array(n, code)?;
                ValueNode::Ref(id)
            }
            RecordType::ArraySingleObject | RecordType::ArraySingleString => {
                let id = self.i32(FieldKind::Fixed)?;
                let n = self.count()?;
                self.read_object_array(n, depth)?;
                ValueNode::Ref(id)
            }
        };
        Ok((kind, node))
    }

    fn mask_persons(&mut self) {
        let graph = &mut self.stream;
        for id in &graph.person_refs {
            if let Some(&idx) = graph.str_objs.get(id) {
                graph.strings[idx].is_person = true;
            }
        }
        for s in &graph.strings {
            if s.is_person && s.len > 0 {
                self.mask_spans.push(MaskedField {
                    start: s.at,
                    end: s.at + s.len,
                    encoding: Encoding::Utf8,
                });
            }
        }
    }
}

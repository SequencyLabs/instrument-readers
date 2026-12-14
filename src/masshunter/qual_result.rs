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

#[derive(Debug, Clone, Copy)]
enum MemberType {
    Primitive(u8),
    String,
    Object,
    SystemClass,
    Class,
    ObjectArray,
    StringArray,
    PrimitiveArray,
}

#[derive(Debug, Clone, Copy)]
struct Owner<'a> {
    class: &'a str,
    member: &'a str,
}

impl Owner<'_> {
    fn is_person(self) -> bool {
        self.class == HISTORY_CLASS && PERSON_MEMBERS.contains(&self.member)
    }
}

#[derive(Debug)]
struct ClassDef<'a> {
    name: &'a str,
    members: Vec<&'a str>,
    types: Option<Vec<MemberType>>,
}

#[derive(Debug)]
enum ValueNode {
    Ref(i32),
    StringIdx(usize),
    Nulls(usize),
    Other,
}

#[derive(Debug)]
struct ObjNode<'a> {
    class_name: &'a str,
    fields: Vec<(&'a str, ValueNode)>,
}

#[derive(Debug)]
struct RecordedString<'a> {
    at: usize,
    len: usize,
    direct_owner: Option<Owner<'a>>,
}

#[derive(Default)]
struct StreamGraph<'a> {
    classes: HashMap<i32, Rc<ClassDef<'a>>>,
    objects: HashMap<i32, ObjNode<'a>>,
    str_objs: HashMap<i32, usize>,
    strings: Vec<RecordedString<'a>>,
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
            if self.record(0, None)?.0 == RecordType::MessageEnd {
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

    fn recorded_string(&mut self, direct_owner: Option<Owner<'a>>) -> Result<usize> {
        let (at, text) = self.lps()?;
        self.stream.strings.push(RecordedString {
            at,
            len: text.len(),
            direct_owner,
        });
        Ok(self.stream.strings.len() - 1)
    }

    fn primitive(&mut self, code: u8, owner: Option<Owner<'a>>) -> Result<ValueNode> {
        let kind = Primitive::try_from(code)
            .map_err(|code| bad(Kind::unsupported(format!("primitive type {code}"))).at(self.at))?;
        self.value(kind, owner)
    }

    fn value(&mut self, kind: Primitive, owner: Option<Owner<'a>>) -> Result<ValueNode> {
        match kind {
            Primitive::Decimal | Primitive::String => {
                return Ok(ValueNode::StringIdx(self.recorded_string(owner)?));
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

    fn member_type(&mut self, binary: u8) -> Result<MemberType> {
        Ok(match binary {
            0 => MemberType::Primitive(self.u8(FieldKind::Fixed)?),
            1 => MemberType::String,
            2 => MemberType::Object,
            3 => {
                self.lps()?;
                MemberType::SystemClass
            }
            4 => {
                self.lps()?;
                self.i32(FieldKind::Fixed)?;
                MemberType::Class
            }
            5 => MemberType::ObjectArray,
            6 => MemberType::StringArray,
            7 => {
                self.u8(FieldKind::Fixed)?;
                MemberType::PrimitiveArray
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
            let binaries: Vec<u8> = (0..n)
                .map(|_| self.u8(FieldKind::Fixed))
                .collect::<Result<_>>()?;
            Some(
                binaries
                    .into_iter()
                    .map(|b| self.member_type(b))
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
        let mut fields = Vec::with_capacity(class.members.len());
        for (i, &member) in class.members.iter().enumerate() {
            let owner = Some(Owner {
                class: class.name,
                member,
            });
            let value = match class.types.as_ref().map(|t| t[i]) {
                Some(MemberType::Primitive(code))
                    if Primitive::try_from(code) == Ok(Primitive::Null) =>
                {
                    return Err(malformed("a member is typed Null").at(self.at));
                }
                Some(MemberType::Primitive(code)) => self.primitive(code, owner)?,
                _ => self.record(depth + 1, owner)?.1,
            };
            fields.push((member, value));
        }
        self.stream.objects.insert(
            id,
            ObjNode {
                class_name: class.name,
                fields,
            },
        );
        Ok(ValueNode::Ref(id))
    }

    fn read_object_array(&mut self, n: usize, depth: usize) -> Result<()> {
        self.slots = self.slots.checked_sub(n).ok_or_else(|| {
            malformed("object arrays hold more slots than the file has bytes").at(self.at)
        })?;
        let mut items = 0;
        while items < n {
            let at = self.at;
            match self.record(depth + 1, None)?.1 {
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
                    self.value(kind, None)?;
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

    fn record(
        &mut self,
        depth: usize,
        direct_owner: Option<Owner<'a>>,
    ) -> Result<(RecordType, ValueNode)> {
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
                let idx = self.recorded_string(direct_owner)?;
                self.stream.str_objs.insert(id, idx);
                ValueNode::StringIdx(idx)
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
                    MemberType::Primitive(code) => self.read_primitive_array(n, code)?,
                    _ => self.read_object_array(n, depth)?,
                }
                ValueNode::Ref(id)
            }
            RecordType::MemberPrimitiveTyped => {
                let prim = self.u8(FieldKind::Fixed)?;
                self.primitive(prim, direct_owner)?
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
        let graph = &self.stream;
        let mut person = vec![false; graph.strings.len()];
        for obj in graph.objects.values() {
            for (member, value) in &obj.fields {
                let owner = Owner {
                    class: obj.class_name,
                    member,
                };
                let idx = match value {
                    ValueNode::StringIdx(i) => Some(*i),
                    ValueNode::Ref(id) => graph.str_objs.get(id).copied(),
                    _ => None,
                };
                if let Some(idx) = idx.filter(|_| owner.is_person()) {
                    person[idx] = true;
                }
            }
        }
        for (s, person) in graph.strings.iter().zip(person) {
            if (person || s.direct_owner.is_some_and(Owner::is_person)) && s.len > 0 {
                self.mask_spans.push(MaskedField {
                    start: s.at,
                    end: s.at + s.len,
                    encoding: Encoding::Utf8,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLASS: &str = "Agilent.MassSpectrometry.DataAnalysis.AcquisitionMetaData";

    fn lps(out: &mut Vec<u8>, s: &str) {
        out.push(s.len() as u8);
        out.extend_from_slice(s.as_bytes());
    }

    fn record(bytes: &[u8]) -> std::result::Result<(), (Option<usize>, Kind)> {
        let mut p = Parser::new(bytes);
        p.record(0, None).map_err(|e| match e {
            crate::Error::Invalid { at, kind, .. } => (at, kind),
            other => panic!("{other}"),
        })?;
        assert_eq!(p.at, bytes.len(), "the record reads every byte");
        Ok(())
    }

    fn typed_member(binary: u8, info: &[u8], value: &[u8]) -> Vec<u8> {
        let mut out = vec![4];
        out.extend_from_slice(&1i32.to_le_bytes());
        lps(&mut out, CLASS);
        out.extend_from_slice(&1i32.to_le_bytes());
        lps(&mut out, "m_rt");
        out.push(binary);
        out.extend_from_slice(info);
        out.extend_from_slice(value);
        out
    }

    fn primitive_array(n: i32, primitive: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![15];
        out.extend_from_slice(&2i32.to_le_bytes());
        out.extend_from_slice(&n.to_le_bytes());
        out.push(primitive);
        out.extend_from_slice(payload);
        out
    }

    fn refusal(bytes: &[u8]) -> (Option<usize>, Kind) {
        record(bytes).unwrap_err()
    }

    #[test]
    fn a_record_reads_the_codes_it_knows_and_refuses_the_rest_where_they_start() {
        let mut binary_array = vec![7];
        binary_array.extend_from_slice(&3i32.to_le_bytes());
        binary_array.push(0);
        binary_array.extend_from_slice(&1i32.to_le_bytes());
        binary_array.extend_from_slice(&1i32.to_le_bytes());
        binary_array.extend_from_slice(&[7, 99, 10]);
        for read in [
            typed_member(0, &[6], &[0; 8]),
            typed_member(7, &[99], &[10]),
            typed_member(7, &[3], &[10]),
            primitive_array(0, 99, &[]),
            primitive_array(0, 0, &[]),
            primitive_array(2, 8, &[0; 8]),
            primitive_array(3, 2, &[7, 8, 9]),
            primitive_array(1, 18, &[0]),
            primitive_array(2, 1, &[1, 2]),
            vec![8, 17],
            vec![8, 1, 1],
            vec![8, 1, 2],
            binary_array,
        ] {
            assert_eq!(record(&read), Ok(()), "{read:?}");
        }
        let value_at = typed_member(0, &[6], &[]).len();
        let mut refused = vec![
            (
                typed_member(0, &[99], &[]),
                value_at,
                Kind::unsupported("primitive type 99"),
            ),
            (
                typed_member(0, &[3], &[0; 2]),
                value_at,
                Kind::unsupported("Char primitive"),
            ),
            (
                typed_member(0, &[17], &[]),
                value_at,
                Kind::malformed("a member is typed Null"),
            ),
            (
                typed_member(8, &[], &[]),
                value_at - 1,
                Kind::unsupported("binary type 8"),
            ),
            (
                primitive_array(1, 99, &[]),
                10,
                Kind::unsupported("primitive type 99"),
            ),
        ];
        for code in [3, 10, 17] {
            refused.push((
                primitive_array(0, code, &[]),
                10,
                Kind::unsupported(format!("primitive array element type {code}")),
            ));
        }
        for code in [0, 4] {
            refused.push((
                vec![8, code],
                2,
                Kind::unsupported(format!("primitive type {code}")),
            ));
        }
        for (bytes, at, kind) in refused {
            assert_eq!(refusal(&bytes), (Some(at), kind), "{bytes:?}");
        }
    }

    #[test]
    fn a_class_of_null_typed_members_is_refused_at_its_first_instance() {
        let mut class = vec![4];
        class.extend_from_slice(&1i32.to_le_bytes());
        lps(&mut class, CLASS);
        class.extend_from_slice(&64i32.to_le_bytes());
        class.extend((0..64).flat_map(|_| [4, b'm', b'_', b'r', b't']));
        class.extend([0; 64]);
        class.extend([17; 64]);
        let instantiated_at = class.len();
        class.extend(
            (2..1000i32)
                .flat_map(|id| [[1].as_slice(), &id.to_le_bytes(), &1i32.to_le_bytes()].concat()),
        );
        assert_eq!(
            refusal(&class),
            (
                Some(instantiated_at),
                Kind::malformed("a member is typed Null")
            )
        );
    }

    #[test]
    fn null_runs_and_object_arrays_are_bounded_by_the_input() {
        let object_array = |id: i32, n: i32, nulls: i32| {
            let mut out = vec![16];
            out.extend_from_slice(&id.to_le_bytes());
            out.extend_from_slice(&n.to_le_bytes());
            out.push(14);
            out.extend_from_slice(&nulls.to_le_bytes());
            out
        };
        assert_eq!(record(&object_array(2, 3, 3)), Ok(()));
        assert_eq!(
            refusal(&object_array(2, 2, 3)),
            (Some(9), Kind::malformed("3 nulls overrun the array"))
        );
        assert!(matches!(
            refusal(&object_array(2, i32::MAX, i32::MAX)),
            (Some(9), Kind::Malformed(_))
        ));
        let many: Vec<u8> = (0..1000)
            .flat_map(|id| object_array(id, 10_000, 10_000))
            .collect();
        let mut p = Parser::new(&many);
        let mut refused = false;
        while p.at < many.len() && !refused {
            refused = p.record(0, None).is_err();
        }
        assert!(
            refused,
            "a file cannot declare more array slots than it has bytes"
        );
    }
}

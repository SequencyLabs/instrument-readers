//! A walker for .NET's binary serialization (MS-NRBF), which a MassHunter qualitative result (`QualResult.bin`)
//! holds as one stream after another, 11 in each of the lab's 385. It reads every record of each, so it knows each
//! string the file holds, with the class and member it is the value of, and each primitive value, such as a
//! spectrum's points. A save shorter than the one before it leaves that one's last bytes after its own streams, which
//! no reader reads (`Nrbf::tail`): 20 of the 385 have one, of 7 bytes to 22 MB.
use super::Error;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

/// How deep objects may nest inline, so a damaged file cannot exhaust the stack.
const DEPTH: usize = 256;

/// A string a serialized object holds: where its text sits, and the class and member it is the value of, or empty
/// ones for a string at the top level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NrbfString {
    pub text: Range<usize>,
    pub class: Rc<str>,
    pub member: Rc<str>,
}

/// What a walk found: each string, and where each primitive value sits, in order, and the bytes after the last
/// stream that start no other, left over from an earlier save.
#[derive(Debug, Default)]
pub struct Nrbf {
    pub strings: Vec<NrbfString>,
    pub primitives: Vec<Range<usize>>,
    pub tail: Option<Range<usize>>,
}

/// The header each stream starts with: record 0, the root object 1, header -1, version 1.0.
const HEADER: [u8; 17] = [
    0, 1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 1, 0, 0, 0, 0, 0, 0, 0,
];

/// How each member of a class is written: its binary type, and the primitive type of one that is a primitive or an
/// array of them.
#[derive(Debug)]
struct Class {
    name: Rc<str>,
    members: Vec<Rc<str>>,
    types: Option<Vec<(u8, u8)>>,
}

struct Walker<'a> {
    data: &'a [u8],
    at: usize,
    classes: HashMap<i32, Rc<Class>>,
    context: (Rc<str>, Rc<str>),
    out: Nrbf,
}

const OBJECT_NULL_MULTIPLE_256: u8 = 13;
const OBJECT_NULL_MULTIPLE: u8 = 14;
const MESSAGE_END: u8 = 11;

fn invalid(at: usize, what: &str) -> Error {
    Error::Invalid(format!("a .NET serialized stream {what} at byte {at}"))
}

/// Walk every stream of `data` to its end. A stream may end at the end of the file without its MessageEnd record, as
/// MassHunter writes the last one. Bytes after a stream that start with no header are its tail, refused when no stream
/// comes before them.
pub fn walk(data: &[u8]) -> Result<Nrbf, Error> {
    let empty: Rc<str> = Rc::from("");
    let mut w = Walker {
        data,
        at: 0,
        classes: HashMap::new(),
        context: (empty.clone(), empty),
        out: Nrbf::default(),
    };
    while w.at < data.len() {
        if !data[w.at..].starts_with(&HEADER) {
            if w.at == 0 {
                return Err(invalid(0, "has no header"));
            }
            w.out.tail = Some(w.at..data.len());
            break;
        }
        w.classes.clear();
        while w.at < data.len() {
            if w.record(0)? == MESSAGE_END {
                break;
            }
        }
    }
    Ok(w.out)
}

impl Walker<'_> {
    fn take(&mut self, n: usize) -> Result<Range<usize>, Error> {
        let end = self
            .at
            .checked_add(n)
            .filter(|&e| e <= self.data.len())
            .ok_or_else(|| invalid(self.at, "ends inside a record"))?;
        let range = self.at..end;
        self.at = end;
        Ok(range)
    }

    fn u8(&mut self) -> Result<u8, Error> {
        let r = self.take(1)?;
        Ok(self.data[r.start])
    }

    fn i32(&mut self) -> Result<i32, Error> {
        let r = self.take(4)?;
        let mut b = [0; 4];
        b.copy_from_slice(&self.data[r]);
        Ok(i32::from_le_bytes(b))
    }

    fn count(&mut self) -> Result<usize, Error> {
        let at = self.at;
        usize::try_from(self.i32()?).map_err(|_| invalid(at, "gives a negative count"))
    }

    /// A string as .NET writes one: its length in seven-bit groups, then its UTF-8 bytes.
    fn string(&mut self) -> Result<Range<usize>, Error> {
        let mut n = 0usize;
        for shift in (0..35).step_by(7) {
            let b = self.u8()?;
            n |= usize::from(b & 0x7f) << shift;
            if b < 0x80 {
                return self.take(n);
            }
        }
        Err(invalid(
            self.at,
            "gives a string length of more than five bytes",
        ))
    }

    fn text(&mut self) -> Result<Rc<str>, Error> {
        let r = self.string()?;
        Ok(Rc::from(String::from_utf8_lossy(&self.data[r]).as_ref()))
    }

    fn primitive(&mut self, kind: u8) -> Result<(), Error> {
        let size = match kind {
            1 | 2 | 10 => 1,
            7 | 14 => 2,
            8 | 11 | 15 => 4,
            6 | 9 | 12 | 13 | 16 => 8,
            17 => 0,
            3 => {
                let lead = *self
                    .data
                    .get(self.at)
                    .ok_or_else(|| invalid(self.at, "ends inside a character"))?;
                match lead {
                    0..0x80 => 1,
                    0x80..0xe0 => 2,
                    0xe0..0xf0 => 3,
                    _ => 4,
                }
            }
            5 | 18 => {
                let text = self.string()?;
                self.push_string(text);
                return Ok(());
            }
            _ => return Err(invalid(self.at, &format!("has primitive type {kind}"))),
        };
        let r = self.take(size)?;
        self.out.primitives.push(r);
        Ok(())
    }

    fn push_string(&mut self, text: Range<usize>) {
        self.out.strings.push(NrbfString {
            text,
            class: self.context.0.clone(),
            member: self.context.1.clone(),
        });
    }

    /// The additional information a binary type carries: a primitive's type, or a class's name and library.
    fn additional(&mut self, binary: u8) -> Result<u8, Error> {
        match binary {
            0 | 7 => self.u8(),
            3 => self.string().map(|_| 0),
            4 => {
                self.string()?;
                self.i32().map(|_| 0)
            }
            1 | 2 | 5 | 6 => Ok(0),
            _ => Err(invalid(self.at, &format!("has binary type {binary}"))),
        }
    }

    fn class(&mut self, typed: bool, library: bool) -> Result<(i32, Rc<Class>), Error> {
        let id = self.i32()?;
        let name = self.text()?;
        let n = self.count()?;
        if n > self.data.len() - self.at {
            return Err(invalid(self.at, "gives more members than bytes left"));
        }
        let members = (0..n).map(|_| self.text()).collect::<Result<Vec<_>, _>>()?;
        let types = if typed {
            let binary = (0..n).map(|_| self.u8()).collect::<Result<Vec<_>, _>>()?;
            Some(
                binary
                    .into_iter()
                    .map(|b| Ok((b, self.additional(b)?)))
                    .collect::<Result<Vec<_>, Error>>()?,
            )
        } else {
            None
        };
        if library {
            self.i32()?;
        }
        Ok((
            id,
            Rc::new(Class {
                name,
                members,
                types,
            }),
        ))
    }

    fn values(&mut self, class: &Rc<Class>, depth: usize) -> Result<(), Error> {
        let outer = self.context.clone();
        for (i, member) in class.members.iter().enumerate() {
            self.context = (class.name.clone(), member.clone());
            match class.types.as_ref().map(|t| t[i]) {
                Some((0, kind)) => self.primitive(kind)?,
                _ => {
                    self.record(depth + 1)?;
                }
            }
        }
        self.context = outer;
        Ok(())
    }

    /// `n` items of an array whose items are of binary type `binary`, primitives of `kind` for 0. Each item reads one
    /// byte at least, so a count no file holds ends at the end of the file.
    fn items(&mut self, n: usize, binary: u8, kind: u8, depth: usize) -> Result<(), Error> {
        if binary == 0 && kind == 17 {
            return Err(invalid(self.at, "gives an array of nulls as primitives"));
        }
        let mut k = 0;
        while k < n {
            if binary == 0 {
                self.primitive(kind)?;
                k += 1;
                continue;
            }
            let at = self.at;
            k += match self.record(depth + 1)? {
                OBJECT_NULL_MULTIPLE_256 => usize::from(self.data[at + 1]),
                OBJECT_NULL_MULTIPLE => self.data[at + 1..at + 5]
                    .try_into()
                    .map(i32::from_le_bytes)
                    .ok()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(|| invalid(at, "gives a negative count"))?,
                _ => 1,
            };
        }
        Ok(())
    }

    fn record(&mut self, depth: usize) -> Result<u8, Error> {
        if depth > DEPTH {
            return Err(invalid(self.at, "nests too deep"));
        }
        let at = self.at;
        let kind = self.u8()?;
        match kind {
            0 => {
                self.take(16)?;
            }
            1 => {
                let id = self.i32()?;
                let of = self.i32()?;
                let class = self
                    .classes
                    .get(&of)
                    .cloned()
                    .ok_or_else(|| invalid(at, "names a class it never gave"))?;
                self.classes.insert(id, class.clone());
                self.values(&class, depth)?;
            }
            2..=5 => {
                let (id, class) = self.class(kind >= 4, kind == 3 || kind == 5)?;
                self.classes.insert(id, class.clone());
                self.values(&class, depth)?;
            }
            6 => {
                self.i32()?;
                let text = self.string()?;
                self.push_string(text);
            }
            7 => {
                self.i32()?;
                let shape = self.u8()?;
                let rank = self.count()?;
                if rank > 32 {
                    return Err(invalid(at, "gives an array of more than 32 dimensions"));
                }
                let mut n = 1usize;
                for _ in 0..rank {
                    n = n
                        .checked_mul(self.count()?)
                        .ok_or_else(|| invalid(at, "gives too many items"))?;
                }
                if matches!(shape, 3..=5) {
                    self.take(4 * rank)?;
                }
                let binary = self.u8()?;
                let primitive = self.additional(binary)?;
                self.items(n, binary, primitive, depth)?;
            }
            8 => {
                let primitive = self.u8()?;
                self.primitive(primitive)?;
            }
            9 => {
                self.i32()?;
            }
            10 | MESSAGE_END => {}
            12 => {
                self.i32()?;
                self.string()?;
            }
            OBJECT_NULL_MULTIPLE_256 => {
                self.u8()?;
            }
            OBJECT_NULL_MULTIPLE => {
                self.count()?;
            }
            15 => {
                self.i32()?;
                let n = self.count()?;
                let primitive = self.u8()?;
                self.items(n, 0, primitive, depth)?;
            }
            16 | 17 => {
                self.i32()?;
                let n = self.count()?;
                self.items(n, 2, 0, depth)?;
            }
            _ => return Err(invalid(at, &format!("has record type {kind}"))),
        }
        Ok(kind)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lps(s: &str) -> Vec<u8> {
        [&[s.len() as u8][..], s.as_bytes()].concat()
    }

    /// A stream of one class with a DateTime and a string member, then an array of three doubles.
    fn stream(user: &str) -> Vec<u8> {
        let mut d = vec![
            0, 1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 1, 0, 0, 0, 0, 0, 0, 0,
        ];
        d.extend([5, 2, 0, 0, 0]);
        d.extend(lps("XYProcessingHistory"));
        d.extend(2i32.to_le_bytes());
        d.extend(lps("m_time"));
        d.extend(lps("m_userName"));
        d.extend([0, 1, 13]);
        d.extend(3i32.to_le_bytes());
        d.extend(0x08d0_0000_0000_0000u64.to_le_bytes());
        d.extend([6, 3, 0, 0, 0]);
        d.extend(lps(user));
        d.extend([15, 4, 0, 0, 0, 3, 0, 0, 0, 6]);
        for x in [1.5f64, 2.5, 3.5] {
            d.extend(x.to_le_bytes());
        }
        d.push(MESSAGE_END);
        d
    }

    #[test]
    fn a_walk_gives_each_string_with_its_member_and_each_point() {
        let data = [stream("operator1"), stream("ab"), b"\x0bft.csv".to_vec()].concat();
        let found = walk(&data).unwrap();
        assert_eq!(found.tail, Some(data.len() - 7..data.len()));
        let users: Vec<_> = found
            .strings
            .iter()
            .map(|s| (&*s.class, &*s.member, &data[s.text.clone()]))
            .collect();
        assert_eq!(
            users,
            [
                ("XYProcessingHistory", "m_userName", &b"operator1"[..]),
                ("XYProcessingHistory", "m_userName", &b"ab"[..])
            ]
        );
        assert_eq!(found.primitives.len(), 8);
    }

    #[test]
    fn a_damaged_stream_is_refused() {
        let data = stream("operator1");
        for cut in [3, 20, data.len() - 5] {
            assert!(walk(&data[..cut]).is_err(), "{cut}");
        }
        let mut odd = data.clone();
        odd[17] = 99;
        assert!(walk(&odd).is_err());
        assert!(walk(&data[1..]).is_err());
    }
}

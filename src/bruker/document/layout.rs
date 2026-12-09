use super::*;

#[derive(Clone, Copy)]
pub(super) struct File<'a> {
    pub(super) index: FileIndex,
    pub(super) data: &'a [u8],
}

#[derive(Default)]
pub(super) struct Map {
    pub(super) fields: Vec<Field>,
    pub(super) texts: Vec<Text>,
    pub(super) dropped: Vec<Dropped>,
    pub(super) review: ReviewTexts,
}

impl Map {
    pub(super) fn commit(&mut self, layout: Layout, data: &[u8]) {
        for (region, encoding) in layout.slots {
            let raw = &data[region.offset..region.end()];
            self.texts.push(self.review.slot(region, raw, encoding));
        }
        self.fields.extend(layout.fields);
    }
}

pub(super) struct Folder<'a> {
    pub(super) files: BTreeMap<String, File<'a>>,
    pub(super) dropped: Vec<DroppedFile>,
}

impl<'a> Folder<'a> {
    pub(super) fn take(&mut self, path: &str) -> Option<File<'a>> {
        self.files.remove(path)
    }

    pub(super) fn refuse(&mut self, file: File<'_>, error: &InstrumentError) {
        self.dropped.push(DroppedFile {
            file: file.index,
            length: file.data.len(),
            reason: DropReason::Refused(error_text(error)),
            allowed: None,
        });
    }
}

pub(super) const fn region(file: FileIndex, start: usize, end: usize) -> Region {
    Region {
        file,
        offset: start,
        length: end - start,
    }
}

pub(super) struct Layout {
    pub(super) file: FileIndex,
    pub(super) fields: Vec<Field>,
    pub(super) slots: Vec<(Region, Encoding)>,
    pub(super) texts: BTreeMap<usize, Text>,
    pub(super) scratch: ReviewTexts,
}

impl Layout {
    pub(super) fn new(file: FileIndex) -> Self {
        Self {
            file,
            fields: Vec::new(),
            slots: Vec::new(),
            texts: BTreeMap::new(),
            scratch: ReviewTexts::new(),
        }
    }

    pub(super) fn field(&mut self, start: usize, end: usize, kind: FieldKind) {
        if start < end {
            self.fields.push(Field {
                region: region(self.file, start, end),
                kind,
            });
        }
    }

    pub(super) fn text(
        &mut self,
        data: &[u8],
        start: usize,
        end: usize,
        encoding: Encoding,
    ) -> Option<Text> {
        if start >= end {
            return None;
        }
        let r = region(self.file, start, end);
        let t = self.scratch.slot(r, &data[start..end], encoding);
        self.slots.push((r, encoding));
        self.texts.insert(start, t);
        Some(t)
    }

    pub(super) fn slot(&self, start: usize) -> Option<TextSlot> {
        self.texts.get(&start).copied().map(TextSlot)
    }

    pub(super) fn fill(&mut self, len: usize) {
        let mut taken: Vec<(usize, usize)> = self
            .fields
            .iter()
            .map(|f| (f.region.offset, f.region.end()))
            .chain(self.slots.iter().map(|(r, _)| (r.offset, r.end())))
            .collect();
        taken.sort_unstable();
        let mut at = 0;
        let mut gaps = Vec::new();
        for (start, end) in taken {
            if start > at {
                gaps.push((at, start));
            }
            at = at.max(end);
        }
        if len > at {
            gaps.push((at, len));
        }
        for (start, end) in gaps {
            self.field(start, end, FieldKind::Structure);
        }
    }
}

pub(super) struct Read<'a> {
    pub(super) file: File<'a>,
    pub(super) params: Params,
    pub(super) layout: Layout,
}

impl Read<'_> {
    pub(super) fn finish(
        mut self,
        name: &'static str,
        procno: Option<u32>,
        checked: &[&str],
        map: &mut Map,
    ) -> Result<ParameterFile> {
        for entry in self.params.entries() {
            let private = entry.key.strip_prefix('$').unwrap_or_default();
            if !(STRUCTURE_KEYS.contains(&private) && checked.contains(&private)) {
                continue;
            }
            for item in entry
                .items
                .iter()
                .filter(|it| matches!(it.raw, Raw::Number(_)))
            {
                self.layout
                    .fields
                    .retain(|f| f.region.end() <= item.start || item.end <= f.region.offset);
                self.layout
                    .field(item.start, item.end, FieldKind::Structure);
            }
        }
        let parameters = self
            .params
            .rest()
            .into_iter()
            .map(|(key, count, items)| {
                Ok(Parameter {
                    key: self.key_of(key),
                    count,
                    values: items
                        .iter()
                        .map(|it| self.value_of(key, it))
                        .collect::<Result<_>>()?,
                })
            })
            .collect::<Result<_>>()?;
        let file = ParameterFile {
            name,
            procno,
            length: self.file.data.len(),
            value_bytes: self.params.value_bytes(),
            parameters,
            line_ending: self.params.line_ending,
        };
        self.layout.fill(self.file.data.len());
        map.commit(self.layout, self.file.data);
        Ok(file)
    }

    pub(super) fn key_of(&self, key: &str) -> Key {
        self.params
            .entries()
            .iter()
            .find(|e| e.key == key)
            .and_then(|e| e.unknown_key)
            .and_then(|(start, _, _)| self.layout.slot(start))
            .map_or_else(|| Key::Vendor(key.to_owned()), Key::Text)
    }

    pub(super) fn value_of(&self, key: &str, item: &Item) -> Result<ParameterValue> {
        let text_at = |start| {
            self.layout.slot(start).map_or(ParameterValue::Empty, |t| {
                ParameterValue::Named(Named::Text(t))
            })
        };
        let untyped = || fault(&self.params.name, "a number the reader does not type", "");
        Ok(match (&item.raw, item_kind(key, item)) {
            (Raw::Flag(flag), _) => ParameterValue::Flag(*flag),
            (Raw::Empty, _) => ParameterValue::Empty,
            (_, Kind::Text) => text_at(item.start),
            (Raw::Number(text), _) => match grammar_value(text) {
                Some(v @ doc::Value::Int(_)) => {
                    ParameterValue::Whole(Scalar::new(v).map_err(|_| untyped())?)
                }
                Some(v) => ParameterValue::Real(Scalar::new(v).map_err(|_| untyped())?),
                None => return Err(untyped()),
            },
            (Raw::String(text, _), Kind::Stamp) => Timestamp::parse(text)
                .map_or_else(|| text_at(item.start), ParameterValue::Timestamp),
            (Raw::String(text, _), _) => match string_table(key).and_then(|t| sourced(t, text)) {
                Some(c) => ParameterValue::Named(Named::Constant(c)),
                None => text_at(item.start),
            },
        })
    }

    pub(super) fn named(&self, key: &str, table: Option<Table>) -> Result<Option<Named>> {
        let Some((text, start)) = self.params.string(key)? else {
            return Ok(None);
        };
        if let Some(c) = table.and_then(|t| sourced(t, &text)) {
            return Ok(Some(Named::Constant(c)));
        }
        self.layout
            .slot(start)
            .map(|t| Some(Named::Text(t)))
            .ok_or_else(|| fault(&self.params.name, "a string with no text slot", key))
    }
}

pub(super) fn read_params<'a>(folder: &mut Folder<'a>, name: &'static str) -> Option<Read<'a>> {
    read_params_at(folder, name, name)
}

pub(super) fn read_params_at<'a>(
    folder: &mut Folder<'a>,
    path: &str,
    name: &'static str,
) -> Option<Read<'a>> {
    let file = folder.take(path)?;
    match Params::read(name, file.data) {
        Ok(params) => {
            let layout = layout(file, &params);
            Some(Read {
                file,
                params,
                layout,
            })
        }
        Err(e) => {
            folder.refuse(file, &e);
            None
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Number,
    Stamp,
    Constant,
    Text,
    Structure,
}

pub(super) const STRUCTURE_KEYS: &[&str] = &["BYTORDA", "BYTORDP", "DTYPA", "DTYPP", "SI", "TD"];

pub(super) const IDENTIFIER_KEYS: &[&str] = &[
    "AQSBDID",
    "AQSBDNO",
    "CmrPartNo",
    "CmrSerNo",
    "CustRegisterNo",
    "EXPNO",
    "EXPNO2",
    "EXPNO3",
    "HOLDER",
    "MULEXPNO",
    "OrderNo",
    "PROCNO",
    "RACK_ID",
    "SJRACK_NO",
    "ServiceNo",
    "ShimSysMatId",
];

pub(super) fn item_kind(key: &str, item: &Item) -> Kind {
    let private = key.strip_prefix('$').filter(|_| key != "$$");
    match &item.raw {
        Raw::Empty => Kind::Structure,
        Raw::Flag(_) => Kind::Constant,
        Raw::Number(_) if private.is_some_and(|k| IDENTIFIER_KEYS.contains(&k)) => Kind::Text,
        Raw::Number(_) if private == Some("AQ_mod") => Kind::Constant,
        Raw::Number(_) => Kind::Number,
        Raw::String(text, role) if key == "$$" => {
            if *role == StringRole::Timestamp && Timestamp::parse(text).is_some() {
                Kind::Stamp
            } else {
                Kind::Text
            }
        }
        Raw::String(text, _) => {
            if string_table(key).and_then(|t| sourced(t, text)).is_some() {
                Kind::Constant
            } else {
                Kind::Text
            }
        }
    }
}

pub(super) fn layout(file: File<'_>, params: &Params) -> Layout {
    let mut layout = Layout::new(file.index);
    for entry in params.entries() {
        if let Some((start, end, encoding)) = entry.unknown_key {
            layout.text(file.data, start, end, encoding);
        }
        for item in &entry.items {
            let (start, end) = (item.start, item.end);
            match item_kind(&entry.key, item) {
                Kind::Number => match &item.raw {
                    Raw::Number(token) => {
                        layout.field(start, start + token.len(), FieldKind::Number)
                    }
                    _ => layout.field(start, end, FieldKind::Number),
                },
                Kind::Stamp => layout.field(start, end, FieldKind::Number),
                Kind::Constant => layout.field(start, end, FieldKind::Constant),
                Kind::Structure => layout.field(start, end, FieldKind::Structure),
                Kind::Text => {
                    layout.text(file.data, start, end, item.encoding);
                }
            }
        }
    }
    layout
}

pub(super) type Table = &'static [Entry<&'static str>];

pub(super) fn string_table(key: &str) -> Option<Table> {
    Some(match key {
        "$NUC1" | "$NUC2" | "$NUC3" | "$NUC4" | "$NUC5" | "$NUC6" | "$NUC7" | "$NUC8"
        | "$LOCNUC" | "$DECBNUC" | "$DECNUC" | "$NUCLEUS" | "$AXNUC" | "$NUCOFFS" => NUCLEI,
        "$SOLVENT" => SOLVENTS,
        "$PULPROG" => PULSE_PROGRAMS,
        "$AUNM" => AU_PROGRAMS,
        "$AUNMP" => PROCESSING_AU_PROGRAMS,
        "$SREGLST" => SCALING_REGION_FILES,
        "$SPNAM" => SHAPES,
        "$CPDPRG" => DECOUPLING_PROGRAMS,
        "$EXP" => PARAMETER_SETS,
        "JCAMPDX" | "JCAMP-DX" | "DATATYPE" | "DATA TYPE" | "ORIGIN" => JCAMP_HEADERS,
        _ => return None,
    })
}

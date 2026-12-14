use super::*;

#[derive(Clone, Copy)]
pub(super) struct File<'a> {
    pub(super) index: FileIndex,
    pub(super) data: &'a [u8],
}

#[derive(Default)]
pub(super) struct Folder<'a> {
    pub(super) files: BTreeMap<String, File<'a>>,
    pub(super) dropped: Vec<Refused>,
}

impl<'a> Folder<'a> {
    pub(super) fn take(&mut self, path: &str) -> Option<File<'a>> {
        self.files.remove(path)
    }

    pub(super) fn refuse(&mut self, file: File<'_>, error: Error) {
        self.dropped.push(Refused {
            file: file.index,
            error,
        });
    }

    pub(super) fn read(&mut self, path: &str, name: &'static str) -> Option<Read<'a>> {
        let file = self.take(path)?;
        Params::read(name, file.data)
            .map(|params| Read {
                file,
                texts: texts(file, &params),
                params,
            })
            .map_err(|e| self.refuse(file, e))
            .ok()
    }

    pub(super) fn split_off(&mut self, dir: &str) -> Self {
        let (inside, outside) = std::mem::take(&mut self.files)
            .into_iter()
            .partition(|(path, _)| path.strip_prefix(dir).is_some_and(|n| !n.contains('/')));
        self.files = outside;
        Self {
            files: inside,
            dropped: Vec::new(),
        }
    }

    pub(super) fn absorb(&mut self, other: Self) {
        self.files.extend(other.files);
        self.dropped.extend(other.dropped);
    }
}

pub(super) struct Read<'a> {
    pub(super) file: File<'a>,
    pub(super) params: Params,
    pub(super) texts: BTreeMap<usize, String>,
}

impl<'a> Read<'a> {
    pub(super) fn slot(&self, start: usize) -> Option<String> {
        self.texts.get(&start).cloned()
    }

    pub(super) fn finish(self, name: &'static str, procno: Option<u32>) -> Result<ParameterFile> {
        let parameters = self
            .params
            .rest()
            .into_iter()
            .map(|(key, count, items)| {
                Ok(Parameter {
                    key: key.to_owned(),
                    count,
                    values: items
                        .iter()
                        .map(|it| self.value_of(key, it))
                        .collect::<Result<_>>()?,
                })
            })
            .collect::<Result<_>>()?;
        Ok(ParameterFile {
            name,
            procno,
            parameters,
            line_ending: self.params.line_ending,
        })
    }

    pub(super) fn value_of(&self, key: &str, item: &Item) -> Result<ParameterValue> {
        let text_at = |start| {
            self.slot(start).map_or(ParameterValue::Empty, |t| {
                ParameterValue::Named(Named::Text(t))
            })
        };
        let untyped = || fault(&self.params.name, "a number the reader does not type");
        Ok(match (&item.raw, item_kind(key, item)) {
            (Raw::Flag(flag), _) => ParameterValue::Flag(*flag),
            (Raw::Empty, _) => ParameterValue::Empty,
            (_, ItemKind::Text) => text_at(item.start),
            (Raw::Number(v @ doc::Value::Int(_)), _) => {
                ParameterValue::Whole(Scalar::new(*v).map_err(|_| untyped())?)
            }
            (Raw::Number(v), _) => ParameterValue::Real(Scalar::new(*v).map_err(|_| untyped())?),
            (Raw::String(text, _), ItemKind::Stamp) => Timestamp::parse(text)
                .map_or_else(|| text_at(item.start), ParameterValue::Timestamp),
            (Raw::String(text, _), _) => match string_table(key).and_then(|t| sourced(t, text)) {
                Some(c) => ParameterValue::Named(Named::Constant(c)),
                None => text_at(item.start),
            },
        })
    }

    pub(super) fn named(&mut self, key: &str, table: Option<Table>) -> Result<Option<Named>> {
        let Some((text, start)) = self.params.string(key)? else {
            return Ok(None);
        };
        if let Some(c) = table.and_then(|t| sourced(t, &text)) {
            return Ok(Some(Named::Constant(c)));
        }
        self.slot(start)
            .map(|t| Some(Named::Text(t)))
            .ok_or_else(|| key_fault(&self.params.name, key, "is a string with no text slot"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ItemKind {
    Number,
    Stamp,
    Constant,
    Text,
    Structure,
}

pub(super) fn item_kind(key: &str, item: &Item) -> ItemKind {
    let private = key.strip_prefix('$').filter(|_| key != "$$");
    match &item.raw {
        Raw::Empty => ItemKind::Structure,
        Raw::Flag(_) => ItemKind::Constant,
        Raw::Number(_) if private == Some("AQ_mod") => ItemKind::Constant,
        Raw::Number(_) => ItemKind::Number,
        Raw::String(text, role) if key == "$$" => {
            if *role == StringRole::Timestamp && Timestamp::parse(text).is_some() {
                ItemKind::Stamp
            } else {
                ItemKind::Text
            }
        }
        Raw::String(text, _) => {
            if string_table(key).and_then(|t| sourced(t, text)).is_some() {
                ItemKind::Constant
            } else {
                ItemKind::Text
            }
        }
    }
}

pub(super) fn texts(file: File<'_>, params: &Params) -> BTreeMap<usize, String> {
    params
        .entries()
        .iter()
        .flat_map(|entry| entry.items.iter().map(move |item| (entry, item)))
        .filter(|(entry, item)| {
            item.start < item.end && item_kind(&entry.key, item) == ItemKind::Text
        })
        .map(|(_, item)| {
            let raw = &file.data[item.start..item.end];
            (item.start, item.encoding.decode(raw).into_owned())
        })
        .collect()
}

pub(super) type Table = &'static [&'static str];

pub(super) fn string_table(key: &str) -> Option<Table> {
    Some(match key {
        "$NUC1" | "$AXNUC" => NUCLEI,
        "$SOLVENT" => SOLVENTS,
        "$PULPROG" => PULSE_PROGRAMS,
        _ => return None,
    })
}

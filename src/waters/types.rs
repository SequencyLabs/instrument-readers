use crate::span::MaskedField;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) section: Option<u32>,
    pub(crate) key: String,
    pub(crate) start: usize,
    pub(crate) end: usize,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ParsedWatersFile {
    pub(crate) persons: Vec<MaskedField>,
    pub(crate) sections: Vec<u32>,
    pub(crate) entries: Vec<Entry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Standard(&'static str),
    VendorDoc(&'static str),
    VendorSoftware(&'static str),
    VendorExample(&'static str),
    Published(&'static str),
    Ours(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry<T: 'static> {
    pub value: T,
    pub source: Source,
}

impl<T> Entry<T> {
    #[must_use]
    pub const fn new(value: T, source: Source) -> Self {
        Self { value, source }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub(crate) enum Unit {
    Minute,
    Second,
    Absorbance,
    MilliAbsorbance,
    Volt,
    Millivolt,
    Microvolt,
    Picoampere,
    Microsiemens,
}

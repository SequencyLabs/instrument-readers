//! `read_document`: walks the netCDF file and decodes each name against the ANDI vocabulary.

use super::*;

/// Replaces the dropped runs inside `start..end` with one run of `kind` over all of it.
fn drop_whole(dropped: &mut Vec<DroppedRun>, (start, end): (usize, usize), kind: DropKind) {
    dropped.retain(|d| d.end <= start || d.start >= end);
    if start < end {
        dropped.push(DroppedRun { start, end, kind });
    }
}

/// Where every byte the document keeps lies, as `read_document` places it: its fields, its text slots and their
/// bytes, and the runs it drops.
struct Placed {
    fields: Vec<Field>,
    texts: Vec<Text>,
    review: ReviewTexts,
    dropped: Vec<DroppedRun>,
}

impl Placed {
    fn field(&mut self, start: usize, end: usize, kind: FieldKind) {
        if start < end {
            self.fields.push(Field {
                region: Region::single(start, end - start),
                kind,
            });
        }
    }

    /// The text slot of `raw`, at `at`, in the encoding the shared `Encoding::detect` gives it.
    fn lab(&mut self, raw: &[u8], at: usize) -> Text {
        let text = self
            .review
            .slot(Region::single(at, raw.len()), raw, Encoding::detect(raw));
        self.texts.push(text);
        text
    }
}

/// The text of the `width` bytes at `at` in `raw`, typed as `kind` under `role`. The text is a field of kind `held`
/// when it is a number, a timestamp or a revision, a constant when it is from a table, and a text slot when it is the
/// lab's. Its terminator is structure. The bytes after the terminator are dropped as padding when they are all zero,
/// and are a text slot otherwise.
fn chars(
    role: Name,
    kind: Kind,
    held: FieldKind,
    raw: &[u8],
    at: usize,
    placed: &mut Placed,
) -> Result<Chars> {
    let nul = raw.iter().position(|&b| b == 0);
    let text = &raw[..nul.unwrap_or(raw.len())];
    let mut after = None;
    if let Some(n) = nul {
        placed.field(at + n, at + n + 1, FieldKind::Structure);
        let tail = &raw[n + 1..];
        if tail.iter().any(|&b| b != 0) {
            after = Some(placed.lab(tail, at + n + 1));
        } else if !tail.is_empty() {
            placed.dropped.push(DroppedRun {
                start: at + n + 1,
                end: at + raw.len(),
                kind: DropKind::Padding,
            });
        }
    }
    let end = at + text.len();
    let value = if text.is_empty() {
        CharValue::Empty
    } else {
        let typed = match kind {
            Kind::Closed { table, on_miss } => match Spelling::find(role, text) {
                Some(e) => Some(CharValue::Constant(e)),
                None if text.iter().all(|&b| b == b' ') => Some(CharValue::Blank),
                None if on_miss == Miss::Refuse => {
                    let what = if table.iter().all(|e| matches!(e.value.1, Meaning::Unit(_))) {
                        "names a unit"
                    } else {
                        "holds a value"
                    };
                    return Err(invalid(format!("{role} {what} outside its table")));
                }
                None => None,
            },
            Kind::Number(domain) => Decimal::parse(text, domain).map(CharValue::Number),
            Kind::Stamp => timestamp(text).map(CharValue::Timestamp),
            Kind::Revision => revision(text).map(CharValue::Revision),
            Kind::Lab => None,
        };
        match typed {
            Some(v @ (CharValue::Constant(_) | CharValue::Blank)) => {
                placed.field(at, end, FieldKind::Constant);
                v
            }
            Some(v) => {
                placed.field(at, end, held);
                v
            }
            None => CharValue::Lab(placed.lab(text, at)),
        }
    };
    Ok(Chars {
        value,
        width: raw.len(),
        terminated: nul.is_some(),
        after,
    })
}

/// What `entry`'s value of `nc_type` may be: as text, or as numbers. A type the entry does not allow fails: numbers
/// must have a type `Number::types` gives, where `variable` is the type of the variable an attribute is on.
fn typed(
    entry: &Term,
    nc_type: NcType,
    variable: Option<NcType>,
    what: &str,
) -> Result<std::result::Result<Kind, Number>> {
    match (nc_type, entry.text, entry.numbers) {
        (NcType::Char, Some(text), _) => Ok(Ok(text)),
        (NcType::Char, None, _) | (_, _, None) => Err(()),
        (_, _, Some(numbers)) => {
            let admitted = match numbers.types {
                Types::Only(t) => nc_type == t,
                Types::Real => matches!(nc_type, NcType::Float | NcType::Double),
                Types::OfVariable => variable == Some(nc_type),
            };
            if admitted { Ok(Err(numbers)) } else { Err(()) }
        }
    }
    .map_err(|()| {
        invalid(format!(
            "{what} {} holds {nc_type:?}, not the type its ANDI entry gives",
            entry.name
        ))
    })
}

/// The attribute names whose value is a time unit, which scales the times: `units` on a variable and the global
/// `retention_unit`.
const TIME_UNIT_NAMES: [&str; 2] = ["units", "retention_unit"];

/// The plural `retention_units` that `EXAMPLE.CDF` and `PCB.CDF` write as a global. No source defines it, so it is
/// dropped only when it holds the default, `time in seconds`, which reads the same as dropping it.
const PLURAL_TIME_UNIT: &str = "retention_units";

/// Whether the unlisted attribute `attr` could hold a time unit that dropping it would misread: one of
/// `TIME_UNIT_NAMES` in another case or scope, or `PLURAL_TIME_UNIT` in any case unless it is text holding the
/// default, with or without its terminator.
fn names_a_time_unit(attr: &WalkedAttr<'_>) -> bool {
    let is = |n: &str| n.as_bytes().eq_ignore_ascii_case(attr.name);
    if TIME_UNIT_NAMES.iter().any(|n| is(n)) {
        return true;
    }
    if !is(PLURAL_TIME_UNIT) {
        return false;
    }
    let text = attr.value.strip_suffix(b"\0").unwrap_or(attr.value);
    attr.nc_type != NcType::Char || text != b"time in seconds"
}

/// Checks each of `values` against `domain`, skipping the fill values in `fills`.
fn check_domain(name: &str, domain: Domain, values: &[f64], fills: &[f64]) -> Result<()> {
    for &v in values {
        if !fills.iter().any(|&f| f.to_bits() == v.to_bits() || f == v) && !admits(domain, v) {
            return Err(invalid(format!(
                "{name} {v} is outside its domain {domain:?}"
            )));
        }
    }
    Ok(())
}

/// The field kind of a value of `entry` the document holds: measured, or a number the instrument or its software
/// set.
fn held(entry: &Term) -> FieldKind {
    if entry.numbers.is_some_and(|n| n.measured) {
        FieldKind::Measured
    } else {
        FieldKind::Number
    }
}

/// The attribute `attr`, of a variable of type `variable` or a global when None, or None when its name is not in
/// `table`, in which case it is dropped whole. An unlisted name that, in another case or scope, is one of
/// `TIME_UNIT_NAMES`, or a `PLURAL_TIME_UNIT` that is not the default, fails, since dropping it could read the times
/// in another unit.
fn attribute(
    scope: Scope,
    attr: &WalkedAttr<'_>,
    variable: Option<NcType>,
    what: &str,
    placed: &mut Placed,
) -> Result<Option<Attribute>> {
    let Some((name, entry)) = Name::find(scope, attr.name).and_then(|n| Some((n, n.term()?)))
    else {
        if names_a_time_unit(attr) {
            return Err(invalid(format!(
                "{what} outside the ANDI vocabulary names a time unit in another case or scope"
            )));
        }
        drop_whole(&mut placed.dropped, attr.span, DropKind::Unlisted);
        return Ok(None);
    };
    let kind = typed(entry, attr.nc_type, variable, what)?;
    let values = match kind {
        Ok(text) => Values::Chars(chars(name, text, held(entry), attr.value, attr.at, placed)?),
        Err(number) => {
            let numbers = Numbers::read(attr.nc_type, attr.value)
                .unwrap_or_else(|| unreachable!("typed gives numbers only for a numeric type"));
            let fits = match number.shape {
                Shape::One => numbers.len() == 1,
                Shape::Two => numbers.len() == 2,
                Shape::Many => true,
            };
            if !fits {
                return Err(invalid(format!(
                    "{what} {} is not {}",
                    entry.name,
                    number.shape.describe(false)
                )));
            }
            check_domain(entry.name, number.domain, &numbers.to_f64(), &[])?;
            placed.field(attr.at, attr.at + attr.value.len(), held(entry));
            Values::Numbers(numbers)
        }
    };
    Ok(Some(Attribute { name, values }))
}

/// The variable `var` of `walk`, or None when its name is not in the vocabulary and it is a `CHAR` variable, in which
/// case it is dropped whole. A numeric variable whose name is not in the vocabulary fails, since it may hold a channel
/// or an axis of the measurement. A time variable's `units` must be a time unit.
fn decode_variable(
    var: &WalkedVar<'_>,
    walk: &Walk<'_>,
    placed: &mut Placed,
) -> Result<Option<Variable>> {
    let Some((name, entry)) =
        Name::find(Scope::Variable, var.name).and_then(|n| Some((n, n.term()?)))
    else {
        if var.nc_type != NcType::Char {
            return Err(invalid(format!(
                "numeric variable {:?} is not in the ANDI vocabulary",
                String::from_utf8_lossy(var.name)
            )));
        }
        drop_whole(&mut placed.dropped, var.head, DropKind::Unlisted);
        for &extent in &var.extents {
            drop_whole(&mut placed.dropped, extent, DropKind::Unlisted);
        }
        return Ok(None);
    };
    check_value_attributes(entry.name, var.nc_type, &var.attrs)?;
    let attributes: Vec<Attribute> = var
        .attrs
        .iter()
        .map(|a| {
            attribute(
                Scope::VariableAttribute,
                a,
                Some(var.nc_type),
                "variable attribute",
                placed,
            )
        })
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect();
    if entry.numbers.is_some_and(|n| n.time) {
        check_time_unit(entry.name, &attributes)?;
    }
    let kind = typed(entry, var.nc_type, None, "variable")?;
    if let Err(number) = kind
        && number.shape.rank() != Some(var.shape.len())
    {
        return Err(invalid(format!(
            "variable {} is not {}",
            entry.name,
            number.shape.describe(true)
        )));
    }
    let data = match var.nc_type {
        NcType::Char
            if var
                .dim_ids
                .first()
                .is_some_and(|&d| walk.dims[d].1.is_none()) =>
        {
            return Err(invalid(format!(
                "CHAR variable {} has a record dimension",
                entry.name
            )));
        }
        NcType::Char => {
            let width = var.shape.last().copied().unwrap_or(1);
            if var.shape.len() > 2 || width == 0 {
                return Err(invalid(format!(
                    "variable {} is no array of strings",
                    entry.name
                )));
            }
            let mut rows = Vec::new();
            for (slice, &at) in var.slices.iter().zip(&var.at) {
                for (i, row) in slice.chunks(width).enumerate() {
                    rows.push(chars(
                        name,
                        kind.unwrap_or(Kind::Lab),
                        held(entry),
                        row,
                        at + i * width,
                        placed,
                    )?);
                }
            }
            Data::Rows(rows)
        }
        nc_type => {
            for (slice, &at) in var.slices.iter().zip(&var.at) {
                placed.field(at, at + slice.len(), held(entry));
            }
            Data::Numbers(
                Numbers::read(nc_type, &var.slices.concat())
                    .unwrap_or_else(|| unreachable!("a CHAR variable has rows")),
            )
        }
    };
    if let Err(number) = kind
        && (!number.measured || var.shape.is_empty())
    {
        let fills: Vec<f64> = attributes
            .iter()
            .filter(|a| matches!(a.name.as_str(), "_FillValue" | "missing_value"))
            .filter_map(|a| a.values.to_f64())
            .flatten()
            .chain(default_fill(var.nc_type))
            .collect();
        check_domain(
            entry.name,
            number.domain,
            &data.to_f64().unwrap_or_default(),
            &fills,
        )?;
    }
    Ok(Some(Variable {
        name,
        dims: var.dim_ids.clone(),
        shape: var.shape.clone(),
        attributes,
        nc_type: var.nc_type,
        vsize: var.vsize,
        begin: var.begin,
        data,
    }))
}

/// Refuses time variable `name` whose `units` is the lab's text or a unit other than seconds or minutes: a time unit
/// scales the numbers.
fn check_time_unit(name: &str, attributes: &[Attribute]) -> Result<()> {
    let Some(Values::Chars(units)) = attributes
        .iter()
        .find(|a| a.name == "units")
        .map(|a| &a.values)
    else {
        return Ok(());
    };
    match units.value {
        CharValue::Empty | CharValue::Blank => Ok(()),
        CharValue::Constant(e)
            if matches!(e.meaning(), Meaning::Unit(Unit::Second | Unit::Minute)) =>
        {
            Ok(())
        }
        _ => Err(invalid(format!(
            "time variable {name} names a unit outside the time units"
        ))),
    }
}

/// Refuses listed times, `raw_data_retention`, on another dimension than the signal's, `ordinate_values`: each listed
/// time is a point's time, so the two must have one length.
fn check_listed_times(variables: &[Variable]) -> Result<()> {
    let dims = |name: &str| variables.iter().find(|v| v.name == name).map(|v| &v.dims);
    match (dims("ordinate_values"), dims("raw_data_retention")) {
        (Some(signal), Some(times)) if signal != times => Err(invalid(
            "raw_data_retention is not on the dimension of ordinate_values".to_owned(),
        )),
        _ => Ok(()),
    }
}

/// The dimensions some variable uses, with each variable's dimension indices renumbered to them. Every other
/// dimension's header entry is dropped (`DropKind::UnusedDimension`).
fn prune_unused_dimensions(
    dimensions: Vec<Dimension>,
    variables: &mut [Variable],
    walk: &Walk<'_>,
    placed: &mut Placed,
) -> Vec<Dimension> {
    let mut used = vec![false; dimensions.len()];
    for v in variables.iter() {
        for &d in &v.dims {
            used[d] = true;
        }
    }
    let mut index = vec![usize::MAX; dimensions.len()];
    let mut kept = Vec::with_capacity(dimensions.len());
    for (i, dimension) in dimensions.into_iter().enumerate() {
        if used[i] {
            index[i] = kept.len();
            kept.push(dimension);
        } else {
            drop_whole(
                &mut placed.dropped,
                walk.dim_spans[i],
                DropKind::UnusedDimension,
            );
        }
    }
    for v in variables {
        for d in &mut v.dims {
            *d = index[*d];
        }
    }
    kept
}

/// Refuses a name that two readers could take as different names, or an attribute two readers could take as different
/// values:
///
/// - a dimension, variable or attribute name that holds a NUL or ends in whitespace. Such a name is not the listed name
///   it pads, so it would be dropped as unlisted, and a padded `units` would read minutes as seconds.
/// - two attributes of the same name in one list, global or of one variable. netCDF-C's `NC_findattr` (v4.9.2,
///   `libsrc/attr.m4`, lines 346 to 376) returns the first, and another reader may take the last.
fn check_names(walk: &Walk<'_>) -> Result<()> {
    let padded = |name: &[u8]| {
        name.contains(&0)
            || String::from_utf8_lossy(name)
                .chars()
                .next_back()
                .is_some_and(char::is_whitespace)
    };
    let names = walk
        .dims
        .iter()
        .map(|&(name, _)| ("dimension", name))
        .chain(walk.globals.iter().map(|a| ("global attribute", a.name)))
        .chain(walk.vars.iter().flat_map(|v| {
            std::iter::once(("variable", v.name))
                .chain(v.attrs.iter().map(|a| ("variable attribute", a.name)))
        }));
    for (what, name) in names {
        if padded(name) {
            return Err(invalid(format!(
                "a {what} name holds a NUL or ends in whitespace"
            )));
        }
    }
    let lists = std::iter::once(("global attribute", &walk.globals))
        .chain(walk.vars.iter().map(|v| ("variable attribute", &v.attrs)));
    for (what, attrs) in lists {
        for (i, a) in attrs.iter().enumerate() {
            if attrs[..i].iter().any(|b| b.name == a.name) {
                return Err(invalid(format!("a {what} name is written twice")));
            }
        }
    }
    Ok(())
}

/// Decodes `data`, an ANDI Chromatography netCDF file, into its typed document, and beside it the bytes of every
/// text slot.
pub fn read_document(data: &[u8]) -> Result<Decoded<AndiDocument>> {
    let walk = Walk::new(data)?;
    check_names(&walk)?;
    let mut placed = Placed {
        fields: Vec::new(),
        texts: Vec::new(),
        review: ReviewTexts::new(),
        dropped: walk.dropped.clone(),
    };
    let dimensions = walk
        .dims
        .iter()
        .map(|&(name, length)| {
            Name::find(Scope::Dimension, name)
                .map(|name| Dimension { name, length })
                .ok_or_else(|| {
                    invalid(format!(
                        "dimension name {:?} is not in the ANDI vocabulary",
                        String::from_utf8_lossy(name)
                    ))
                })
        })
        .collect::<Result<Vec<_>>>()?;
    let globals = walk
        .globals
        .iter()
        .map(|a| attribute(Scope::Global, a, None, "global attribute", &mut placed))
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect();
    let mut variables = Vec::with_capacity(walk.vars.len());
    for var in &walk.vars {
        variables.extend(decode_variable(var, &walk, &mut placed)?);
    }
    check_listed_times(&variables)?;
    let dimensions = prune_unused_dimensions(dimensions, &mut variables, &walk, &mut placed);
    let Placed {
        mut fields,
        texts,
        review,
        mut dropped,
    } = placed;
    let whole: Vec<(usize, usize)> = dropped
        .iter()
        .filter(|d| matches!(d.kind, DropKind::Unlisted | DropKind::UnusedDimension))
        .map(|d| (d.start, d.end))
        .collect();
    for &(start, end, part) in &walk.header {
        if whole.iter().any(|&(s, e)| s <= start && end <= e) {
            continue;
        }
        let kind = match part {
            HeaderPart::Magic | HeaderPart::Name => FieldKind::Constant,
            HeaderPart::Structure => FieldKind::Structure,
        };
        fields.push(Field {
            region: Region::single(start, end - start),
            kind,
        });
    }
    fields.sort_unstable_by_key(|f| f.region);
    dropped.sort_unstable_by_key(|d| (d.start, d.end));
    let document = AndiDocument {
        version: walk.version,
        declared_numrecs: walk.declared_numrecs,
        numrecs: walk.numrecs,
        dimensions,
        globals,
        variables,
        dropped,
        fields,
        texts,
    };
    Ok(Decoded { document, review })
}

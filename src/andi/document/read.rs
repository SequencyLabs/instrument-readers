use super::*;

fn chars(role: Name, kind: Kind, raw: &[u8]) -> Result<Chars> {
    let nul = raw.iter().position(|&b| b == 0);
    let text = &raw[..nul.unwrap_or(raw.len())];
    let value = if text.is_empty() {
        CharValue::Empty
    } else {
        let typed = match kind {
            Kind::Closed { table, on_miss } => match Spelling::find(role, text) {
                Some(e) => Some(CharValue::Constant(e)),
                None if text.iter().all(|&b| b == b' ') => Some(CharValue::Blank),
                None if on_miss == Miss::Refuse => {
                    let held = if table.iter().all(|e| matches!(e.1, Meaning::Unit(_))) {
                        "names a unit"
                    } else {
                        "holds a value"
                    };
                    return Err(malformed(format!("{role} {held} outside its table")));
                }
                None => None,
            },
            Kind::Number(domain) => Decimal::parse(text, domain).map(CharValue::Number),
            Kind::Lab => None,
        };
        typed.unwrap_or_else(|| CharValue::Lab(Encoding::detect(text).decode(text).into_owned()))
    };
    Ok(Chars {
        value,
        width: raw.len(),
        terminated: nul.is_some(),
    })
}

enum Typed {
    Text(Kind),
    Numbers(Number, Numbers),
}

fn typed(
    name: Name,
    entry: &Term,
    nc_type: NcType,
    raw: &[u8],
    variable: Option<NcType>,
) -> Result<Typed> {
    let typed = match (nc_type, entry.text, entry.numbers) {
        (NcType::Char, Some(text), _) => Some(Typed::Text(text)),
        (NcType::Char, None, _) | (_, _, None) => None,
        (_, _, Some(number)) => {
            let admitted = match number.types {
                Types::Only(t) => nc_type == t,
                Types::Real => matches!(nc_type, NcType::Float | NcType::Double),
                Types::OfVariable => variable == Some(nc_type),
            };
            admitted
                .then(|| Numbers::read(nc_type, raw))
                .flatten()
                .map(|numbers| Typed::Numbers(number, numbers))
        }
    };
    typed.ok_or_else(|| {
        malformed(format!(
            "{} {name} holds {nc_type:?}, not the type its ANDI entry gives",
            name.scope()
        ))
    })
}

const TIME_UNIT_NAMES: [&str; 2] = ["units", "retention_unit"];

const PLURAL_TIME_UNIT: &str = "retention_units";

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

fn wrong_shape(name: Name, shape: Shape) -> Error {
    let variable = name.scope() == Scope::Variable;
    malformed(format!(
        "{} {name} is not {}",
        name.scope(),
        shape.describe(variable)
    ))
}

fn check_domain(name: Name, domain: Domain, values: &[f64], fills: &[f64]) -> Result<()> {
    let outside = |&&v: &&f64| {
        !fills.iter().any(|&f| f.to_bits() == v.to_bits() || f == v) && !admits(domain, v)
    };
    values.iter().find(outside).map_or(Ok(()), |value| {
        Err(malformed(format!(
            "{name} {value} is outside its domain {domain:?}"
        )))
    })
}

fn attribute(
    scope: Scope,
    attr: &WalkedAttr<'_>,
    variable: Option<NcType>,
) -> Result<Option<Attribute>> {
    let Some((name, entry)) = Name::find(scope, attr.name).and_then(|n| Some((n, n.term()?)))
    else {
        if names_a_time_unit(attr) {
            return Err(malformed(format!(
                "{scope} outside the ANDI vocabulary names a time unit in another case or scope"
            )));
        }
        return Ok(None);
    };
    let values = match typed(name, entry, attr.nc_type, attr.value, variable)? {
        Typed::Text(text) => Values::Chars(chars(name, text, attr.value)?),
        Typed::Numbers(number, numbers) => {
            let fits = match number.shape {
                Shape::One => numbers.len() == 1,
                Shape::Two => numbers.len() == 2,
                Shape::Many => true,
            };
            if !fits {
                return Err(wrong_shape(name, number.shape));
            }
            check_domain(name, number.domain, &numbers.to_f64(), &[])?;
            Values::Numbers(numbers)
        }
    };
    Ok(Some(Attribute { name, values }))
}

fn decode_variable(var: &WalkedVar<'_>, walk: &Walk<'_>) -> Result<Option<Variable>> {
    let Some((name, entry)) =
        Name::find(Scope::Variable, var.name).and_then(|n| Some((n, n.term()?)))
    else {
        return Ok(None);
    };
    check_value_attributes(name, var.nc_type, &var.attrs)?;
    let attributes: Vec<Attribute> = var
        .attrs
        .iter()
        .filter_map(|a| attribute(Scope::VariableAttribute, a, Some(var.nc_type)).transpose())
        .collect::<Result<_>>()?;
    if entry.numbers.is_some_and(|n| n.time) {
        check_time_unit(name, &attributes)?;
    }
    let raw: Vec<u8> = var.records.iter().flat_map(|r| r.bytes).copied().collect();
    let (data, number) = match typed(name, entry, var.nc_type, &raw, None)? {
        Typed::Numbers(number, _) if number.shape.rank() != Some(var.shape.len()) => {
            return Err(wrong_shape(name, number.shape));
        }
        Typed::Numbers(number, numbers) => (Data::Numbers(numbers), Some(number)),
        Typed::Text(_)
            if var
                .dim_ids
                .first()
                .is_some_and(|&d| walk.dims[d].length.is_none()) =>
        {
            return Err(malformed(format!(
                "CHAR variable {name} has a record dimension"
            )));
        }
        Typed::Text(kind) => {
            let width = var.shape.last().copied().unwrap_or(1);
            if var.shape.len() > 2 || width == 0 {
                return Err(malformed(format!("variable {name} is no array of strings")));
            }
            let mut rows = Vec::new();
            for record in &var.records {
                for row in record.bytes.chunks(width) {
                    rows.push(chars(name, kind, row)?);
                }
            }
            (Data::Rows(rows), None)
        }
    };
    if let Some(number) = number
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
            name,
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

fn check_time_unit(name: Name, attributes: &[Attribute]) -> Result<()> {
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
        _ => Err(malformed(format!(
            "time variable {name} names a unit outside the time units"
        ))),
    }
}

fn check_listed_times(variables: &[Variable]) -> Result<()> {
    let dims = |name: &str| variables.iter().find(|v| v.name == name).map(|v| &v.dims);
    match (dims("ordinate_values"), dims("raw_data_retention")) {
        (Some(signal), Some(times)) if signal != times => Err(malformed(
            "raw_data_retention is not on the dimension of ordinate_values",
        )),
        _ => Ok(()),
    }
}

fn prune_unused_dimensions(
    dimensions: Vec<Dimension>,
    variables: &mut [Variable],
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
        }
    }
    for v in variables {
        for d in &mut v.dims {
            *d = index[*d];
        }
    }
    kept
}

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
        .map(|d| ("dimension", d.name))
        .chain(walk.globals.iter().map(|a| ("global attribute", a.name)))
        .chain(walk.vars.iter().flat_map(|v| {
            std::iter::once(("variable", v.name))
                .chain(v.attrs.iter().map(|a| ("variable attribute", a.name)))
        }));
    for (scope, name) in names {
        if padded(name) {
            return Err(malformed(format!(
                "a {scope} name holds a NUL or ends in whitespace"
            )));
        }
    }
    let lists = std::iter::once((Scope::Global, &walk.globals)).chain(
        walk.vars
            .iter()
            .map(|v| (Scope::VariableAttribute, &v.attrs)),
    );
    for (scope, attrs) in lists {
        for (i, a) in attrs.iter().enumerate() {
            if attrs[..i].iter().any(|b| b.name == a.name) {
                return Err(malformed(format!("a {scope} name is written twice")));
            }
        }
    }
    Ok(())
}

pub(crate) fn parse(data: &[u8]) -> Result<AndiDocument> {
    let walk = Walk::new(data)?;
    check_names(&walk)?;
    let dimensions = walk
        .dims
        .iter()
        .map(|d| Dimension {
            name_len: d.name.len(),
            length: d.length,
        })
        .collect();
    let globals = walk
        .globals
        .iter()
        .filter_map(|a| attribute(Scope::Global, a, None).transpose())
        .collect::<Result<_>>()?;
    let mut variables = Vec::with_capacity(walk.vars.len());
    for var in &walk.vars {
        variables.extend(decode_variable(var, &walk)?);
    }
    check_listed_times(&variables)?;
    Ok(AndiDocument {
        version: walk.version,
        dimensions: prune_unused_dimensions(dimensions, &mut variables),
        globals,
        variables,
    })
}

use crate::binary::{latin_1, utf16};
use crate::document::Encoding;
use crate::error::Result;
use crate::thermo::cursor::Cursor;
use crate::thermo::mask::PERSON_PROPERTIES;
use crate::thermo::types::{Field, FieldType};
use crate::thermo::{err, overflow, unsupported};

pub(super) fn parse_generic_data_header(
    cur: &mut Cursor<'_, '_>,
    what: &'static str,
) -> Result<Vec<Field>> {
    let count = cur.u32(what)? as usize;
    if count > 4096 {
        return Err(err(
            cur.pos - 4,
            format!("unreasonable {what} field count {count}"),
        ));
    }
    (0..count)
        .map(|_| {
            let type_at = cur.pos;
            let wire_type = cur.u32("GenericDataDescriptor.type")?;
            let length = cur.u32("GenericDataDescriptor.length")?;
            let kind = FieldType::from_wire(wire_type, length as usize).ok_or_else(|| {
                unsupported(
                    type_at,
                    format!("GenericDataDescriptor type {wire_type} in {what}"),
                )
            })?;
            let label = cur.pascal_utf16("GenericDataDescriptor.label")?;
            Ok(Field { label, kind })
        })
        .collect()
}

pub(super) fn check_records_fit(
    cur: &Cursor<'_, '_>,
    count: usize,
    descs: &[Field],
    what: &'static str,
) -> Result<()> {
    if count
        .checked_mul(descs.len())
        .is_some_and(|values| values <= cur.rem())
    {
        return Ok(());
    }
    Err(err(
        cur.pos,
        format!(
            "{count} {what} records of {} fields do not fit in {} bytes",
            descs.len(),
            cur.rem()
        ),
    ))
}

pub(super) fn locate_persons_in_record(cur: &mut Cursor<'_, '_>, descs: &[Field]) -> Result<()> {
    let mut property_name = String::new();
    for d in descs {
        let len = d
            .kind
            .record_len()
            .ok_or_else(|| overflow("GenericRecord UTF-16 length"))?;
        let encoding = match d.kind {
            FieldType::Ascii(_) => Encoding::Ascii,
            FieldType::Utf16(_) => Encoding::Utf16Le,
            _ => {
                cur.skip(len, "GenericRecord.value")?;
                continue;
            }
        };
        let names_person = match d.label.as_str() {
            "User" => true,
            "Property value" => PERSON_PROPERTIES.contains(&property_name.as_str()),
            _ => false,
        };
        let text = cur.slot(len, encoding, names_person, "GenericRecord.text")?;
        if d.label == "Property name" {
            property_name = if encoding == Encoding::Ascii {
                latin_1(text)
            } else {
                utf16(text, u16::from_le_bytes).unwrap_or_default()
            };
            property_name.truncate(property_name.find('\0').unwrap_or(property_name.len()));
        }
    }
    Ok(())
}

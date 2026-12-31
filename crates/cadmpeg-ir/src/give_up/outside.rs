// SPDX-License-Identifier: Apache-2.0
//! Values outside every record that pass a depth bound, stated as unstated.

use std::collections::BTreeMap;

use crate::bounds::Bound;
use crate::past_bounds::Outside;

#[derive(Debug)]
pub(crate) struct Unstated {
    pub(crate) field: String,
    pub(crate) what: String,
}

/// States each value of `outside`, which belongs to no record and passes a
/// bound, as the value it takes when unstated (§2.4). An entry of the name
/// table states its native name alone, or is removed where it has none
/// (§5.7); any other field takes its value in the empty document.
///
/// # Errors
///
/// [`CodecError::Malformed`] where the document does not read back from its
/// JSON.
pub(crate) fn unstate_outside(
    ir: &mut crate::document::CadIr,
    outside: &BTreeMap<Outside, Bound>,
) -> Result<Vec<Unstated>, cadmpeg_core::CodecError> {
    let mut unstated = Vec::new();
    let mut fields = Vec::new();
    let mut names = None;
    for (place, bound) in outside.iter().rev() {
        let what = match (place.field.as_str(), place.entry) {
            ("design.names", Some(entry)) => {
                let (keys, entries) = names.get_or_insert_with(|| {
                    let entries = ir.design.names.entries();
                    (entries.keys().cloned().collect::<Vec<_>>(), entries.clone())
                });
                let Some(entity) = keys.get(entry) else {
                    continue;
                };
                let Some(stated) = entries.get_mut(entity) else {
                    continue;
                };
                let what = if stated.native.is_some() {
                    stated.name = None;
                    format!(
                        "the name of {} with its native name alone, since its name {}",
                        entity.id(),
                        bound.describe()
                    )
                } else {
                    entries.remove(entity);
                    format!(
                        "no name of {}, since its name {}",
                        entity.id(),
                        bound.describe()
                    )
                };
                what
            }
            (field, _) => {
                fields.push(field);
                format!("the unstated value of a field that {}", bound.describe())
            }
        };
        unstated.push(Unstated {
            field: place.field.clone(),
            what,
        });
    }
    if let Some((_, entries)) = names {
        ir.design.names = entries.into();
    }
    unstate(ir, &fields)?;
    Ok(unstated)
}

fn unstate(
    ir: &mut crate::document::CadIr,
    fields: &[&str],
) -> Result<(), cadmpeg_core::CodecError> {
    if fields.is_empty() {
        return Ok(());
    }
    let malformed = |error: String| cadmpeg_core::CodecError::Malformed(error);
    let mut document = crate::hash::finite_json::to_json_value(&*ir)
        .map_err(|error| malformed(error.to_string()))?;
    let empty = crate::hash::finite_json::to_json_value(&crate::document::CadIr::empty())
        .map_err(|error| malformed(error.to_string()))?;
    for field in fields {
        let pointer = format!("/{}", field.replace('.', "/"));
        let unstated = empty.pointer(&pointer).cloned();
        let Some((parent, key)) = pointer.rsplit_once('/') else {
            continue;
        };
        let Some(parent) = document
            .pointer_mut(parent)
            .and_then(serde_json::Value::as_object_mut)
        else {
            continue;
        };
        match unstated {
            Some(value) => {
                parent.insert(key.to_owned(), value);
            }
            None => {
                parent.remove(key);
            }
        }
    }
    let decoded = cadmpeg_core::serde_erase::from_json_value(&document)
        .map_err(|error| malformed(error.to_string()))?;
    *ir = decoded;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use crate::bounds::Bound;
    use crate::past_bounds::Outside;

    #[test]
    fn every_unstated_field_takes_its_value_in_the_empty_document() {
        let mut ir = crate::examples::unit_cube().unwrap();
        ir.fragment = true;
        ir.tolerances = crate::units::Tolerances::new(0.5, 0.25).unwrap();
        let outside = BTreeMap::from(["fragment", "tolerances"].map(|field| {
            (
                Outside {
                    field: field.to_owned(),
                    entry: None,
                },
                Bound::Document,
            )
        }));
        let unstated = super::unstate_outside(&mut ir, &outside).unwrap();
        assert_eq!(
            unstated
                .iter()
                .map(|unstated| unstated.field.as_str())
                .collect::<Vec<_>>(),
            ["tolerances", "fragment"]
        );
        assert!(!ir.fragment);
        assert_eq!(ir.tolerances, crate::units::Tolerances::default());
    }
}

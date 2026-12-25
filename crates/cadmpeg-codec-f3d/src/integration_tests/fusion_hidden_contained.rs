// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion save that hides a part inside one insertion of a linked
//! design, and a second linked design's insertion whole.

use cadmpeg_ir::design::selection::StepRef;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::CadIr;

use super::{assert_valid, decode};

const EPS_MM: f64 = 1.0e-6;

/// The occurrences of `prototype` with the translation of each.
fn placed<'a>(ir: &'a CadIr, prototype: &ProductDefinitionId) -> Vec<(&'a Occurrence, [f64; 3])> {
    ir.model
        .occurrences
        .iter()
        .filter(|occurrence| &occurrence.prototype == prototype)
        .map(|occurrence| {
            let rows = occurrence.transform.unwrap_or_default().rows();
            (occurrence, [rows[0][3], rows[1][3], rows[2][3]])
        })
        .collect()
}

fn at<'a>(placed: &[(&'a Occurrence, [f64; 3])], position: [f64; 3]) -> &'a Occurrence {
    let found = placed
        .iter()
        .filter(|(_, at)| at.iter().zip(position).all(|(a, b)| (a - b).abs() < EPS_MM))
        .map(|(occurrence, _)| *occurrence)
        .collect::<Vec<_>>();
    assert_eq!(found.len(), 1, "one occurrence at {position:?}");
    found[0]
}

/// The occurrences a nested override hides, by the last step of its path.
fn hidden_inside(occurrence: &Occurrence) -> Vec<&OccurrenceId> {
    occurrence
        .overrides
        .iter()
        .filter(|entry| entry.visible == Some(false))
        .filter_map(|entry| match &entry.path.0.last()?.occurrence {
            StepRef::Occurrence(id) => Some(id),
            StepRef::Native(_) => None,
        })
        .collect()
}

#[test]
fn a_part_hidden_inside_one_linked_insertion_hides_only_that_part() {
    let result =
        decode(include_bytes!("../../../../corpus/f3d/hidden_part_in_linked_design.f3z").to_vec());
    assert_valid(&result);
    let ir = result.ir();
    let named = |name: &str| {
        let definition = ir
            .model
            .product_definitions
            .iter()
            .find(|definition| definition.source_name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("component {name}"));
        let [occurrence] = ir
            .model
            .occurrences
            .iter()
            .filter(|occurrence| occurrence.prototype == definition.id)
            .collect::<Vec<_>>()[..]
        else {
            panic!("one occurrence of {name}");
        };
        occurrence
    };
    let b = named("b");
    let sub = cadmpeg_ir::products::owner(&ir.model.product_definitions, &b.id)
        .expect("the sub-assembly definition")
        .id
        .clone();
    let subs = placed(ir, &sub);
    assert_eq!(subs.len(), 2);
    let first = at(&subs, [0.0; 3]);
    let second = at(&subs, [100.0, 0.0, 0.0]);
    // b is hidden inside the first insertion only; neither insertion is
    // hidden, and b's own base state is not.
    assert_ne!(first.visible, Some(false));
    assert_ne!(second.visible, Some(false));
    assert_ne!(b.visible, Some(false));
    assert_eq!(hidden_inside(first), vec![&b.id]);
    assert!(hidden_inside(second).is_empty());
    for name in ["a", "c"] {
        assert_ne!(named(name).visible, Some(false), "{name}");
    }
    // The second insertion of the single-part design is hidden whole.
    let root = cadmpeg_ir::products::owner(&ir.model.product_definitions, &first.id)
        .expect("the root definition")
        .id
        .clone();
    let part = ir
        .model
        .occurrences
        .iter()
        .find(|occurrence| {
            occurrence.prototype != sub
                && cadmpeg_ir::products::owner(&ir.model.product_definitions, &occurrence.id)
                    .is_some_and(|owner| owner.id == root)
        })
        .expect("the single-part insertions")
        .prototype
        .clone();
    let parts = placed(ir, &part);
    assert_eq!(parts.len(), 2);
    assert_ne!(at(&parts, [0.0, -60.0, 0.0]).visible, Some(false));
    assert_eq!(at(&parts, [50.0, -60.0, 0.0]).visible, Some(false));
}

/// Each text of `value` that has the form of an identity.
fn identity_texts<'a>(value: &'a serde_json::Value, found: &mut Vec<&'a str>) {
    match value {
        serde_json::Value::String(text) if text.starts_with("f3d:") => found.push(text),
        serde_json::Value::Array(values) => {
            for value in values {
                identity_texts(value, found);
            }
        }
        serde_json::Value::Object(fields) => {
            for value in fields.values() {
                identity_texts(value, found);
            }
        }
        _ => {}
    }
}

#[test]
fn each_identity_in_a_record_of_a_linked_design_names_that_design() {
    let result =
        decode(include_bytes!("../../../../corpus/f3d/hidden_part_in_linked_design.f3z").to_vec());
    let native = result.ir().native.namespace_any("f3d").unwrap();
    let mut checked = 0;
    for (arena, records) in native.arenas() {
        for record in records {
            let Some((member, _)) = record.id().split_once('@') else {
                continue;
            };
            let fields = serde_json::Value::Object(record.fields().unwrap());
            let mut found = Vec::new();
            identity_texts(&fields, &mut found);
            for text in found {
                assert_eq!(
                    text.split_once('@').map(|(scope, _)| scope),
                    Some(member),
                    "{arena} {} states {text}",
                    record.id()
                );
                checked += 1;
            }
        }
    }
    assert!(checked > 0, "the linked designs hold identities");
}

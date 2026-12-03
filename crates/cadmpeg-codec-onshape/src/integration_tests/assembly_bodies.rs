// SPDX-License-Identifier: Apache-2.0
//! Body ownership across Part Studio and part definitions.
use crate::test_support::{assembly::*, read_bytes, Report};
use cadmpeg_ir::report::Severity;
use std::collections::BTreeMap;
use std::path::Path;

fn decode(bytes: &[u8]) -> crate::reader::Model {
    let mut report = Report::default();
    read_bytes(Path::new("synthetic.onshape-bundle"), bytes, &mut report).unwrap()
}
fn errors(model: &crate::reader::Model) -> Vec<String> {
    cadmpeg_ir::validate::validate_neutral(&model.ir, Vec::new())
        .unwrap()
        .findings
        .iter()
        .filter(|finding| finding.severity == Severity::Error)
        .map(|finding| format!("{finding:?}"))
        .collect()
}
/// The definitions that list each body.
fn owners(model: &crate::reader::Model) -> BTreeMap<String, Vec<String>> {
    let mut owners: BTreeMap<String, Vec<String>> = model
        .ir
        .geometry
        .bodies
        .iter()
        .map(|body| (body.id.as_str().to_owned(), Vec::new()))
        .collect();
    for definition in &model.ir.model.product_definitions {
        for body in &definition.bodies {
            owners
                .entry(body.as_str().to_owned())
                .or_default()
                .push(definition.id.as_str().to_owned());
        }
    }
    owners
}

/// Every body a Part Studio definition lists is read from that studio's file,
/// so its scope begins with the definition's key and `@` (CADIR §2.2).
fn assert_studio_bodies_scoped(model: &crate::reader::Model) {
    let mut seen = 0;
    for definition in &model.ir.model.product_definitions {
        let cadmpeg_ir::products::Storage::File {
            source: Some(_), ..
        } = &definition.storage
        else {
            continue;
        };
        let (_, key) = definition.id.as_str().split_once('#').unwrap();
        for body in &definition.bodies {
            let scope = body.as_str().split(':').nth(1).unwrap();
            assert!(
                scope.starts_with(&format!("{key}@")),
                "{body:?} under {key}"
            );
            seen += 1;
        }
    }
    assert!(seen > 0, "no studio definition lists a body");
}

#[test]
fn a_bound_body_is_listed_by_its_part_definition_only() {
    let model = decode(&bundle(definition()));
    assert_eq!(errors(&model), Vec::<String>::new());
    let owners = owners(&model);
    assert_eq!(owners.len(), 1);
    for (body, listed) in owners {
        assert_eq!(listed.len(), 1, "{body}: {listed:?}");
        assert!(listed[0].contains("part:"), "{listed:?}");
    }
}

#[test]
fn an_unbound_studio_body_stays_on_its_studio_definition() {
    // The `studio` body is bound by both instances; the `other` studio's body
    // is bound by none.
    let model = decode(&bundle_with_studios(definition(), true));
    assert_eq!(errors(&model), Vec::<String>::new());
    let owners = owners(&model);
    assert_eq!(owners.len(), 2);
    let mut kinds = Vec::new();
    for (body, listed) in &owners {
        assert_eq!(listed.len(), 1, "{body}: {listed:?}");
        kinds.push(listed[0].contains("part:"));
    }
    kinds.sort_unstable();
    assert_eq!(kinds, [false, true], "{owners:?}");
    assert_studio_bodies_scoped(&model);
}

#[test]
fn a_nested_assembly_lists_each_bound_body_once() {
    let model = decode(&bundle(nested()));
    assert_eq!(errors(&model), Vec::<String>::new());
    for (body, listed) in owners(&model) {
        assert_eq!(listed.len(), 1, "{body}: {listed:?}");
    }
}

#[test]
fn an_unbound_part_leaves_the_body_on_the_studio_definition() {
    let mut definition = definition();
    for instance in definition["rootAssembly"]["instances"]
        .as_array_mut()
        .unwrap()
    {
        instance["configuration"] = cadmpeg_core::json!("variant");
    }
    let model = decode(&bundle(definition));
    assert_eq!(errors(&model), Vec::<String>::new());
    for (body, listed) in owners(&model) {
        assert_eq!(listed.len(), 1, "{body}: {listed:?}");
        assert!(!listed[0].contains("part:"), "{listed:?}");
    }
    assert_studio_bodies_scoped(&model);
}

#[test]
fn two_studios_share_definitions_across_three_placed_instances() {
    use cadmpeg_core::json;
    use cadmpeg_ir::products::ProductDefinitionKind;

    let mut source = definition();
    let mut third = part("third");
    third["elementId"] = json!("other");
    source["rootAssembly"]["instances"]
        .as_array_mut()
        .unwrap()
        .push(third);
    source["rootAssembly"]["occurrences"] = json!([
        {"path":["first"],"transform":[1.,0.,0.,0.125,0.,1.,0.,0.,0.,0.,1.,0.,0.,0.,0.,1.]},
        {"path":["second"],"transform":[0.,-1.,0.,0.,1.,0.,0.,0.25,0.,0.,1.,0.,0.,0.,0.,1.]},
        {"path":["third"],"transform":[1.,0.,0.,0.,0.,1.,0.,0.,0.,0.,1.,-0.5,0.,0.,0.,1.]}
    ]);
    let mut other = source["parts"][0].clone();
    other["elementId"] = json!("other");
    source["parts"].as_array_mut().unwrap().push(other);

    let model = decode(&bundle_with_studios(source, true));
    assert_eq!(errors(&model), Vec::<String>::new());
    assert_eq!(model.ir.geometry.bodies.len(), 2);
    assert_eq!(model.ir.model.occurrences.len(), 3);
    let occurrences = &model.ir.model.occurrences;
    let occurrence = |name: &str| {
        occurrences
            .iter()
            .find(|row| row.name.as_deref() == Some(name))
            .unwrap()
    };
    let first = occurrence("first");
    let second = occurrence("second");
    let third = occurrence("third");
    assert_eq!(first.prototype, second.prototype);
    assert_ne!(first.prototype, third.prototype);
    for (row, expected) in [
        (
            first,
            [[1., 0., 0., 125.], [0., 1., 0., 0.], [0., 0., 1., 0.]],
        ),
        (
            second,
            [[0., -1., 0., 0.], [1., 0., 0., 250.], [0., 0., 1., 0.]],
        ),
        (
            third,
            [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., -500.]],
        ),
    ] {
        assert_eq!(row.transform.unwrap().affine_rows(), expected);
        let definition = model
            .ir
            .model
            .product_definitions
            .iter()
            .find(|definition| definition.id == row.prototype)
            .unwrap();
        assert_eq!(definition.bodies.len(), 1);
    }
    let assemblies: Vec<_> = model
        .ir
        .model
        .product_definitions
        .iter()
        .filter(|definition| definition.kind == Some(ProductDefinitionKind::Assembly))
        .collect();
    assert_eq!(assemblies.len(), 1);
    assert_eq!(assemblies[0].occurrences.len(), 3);
    for listed in owners(&model).values() {
        assert_eq!(listed.len(), 1);
    }
}

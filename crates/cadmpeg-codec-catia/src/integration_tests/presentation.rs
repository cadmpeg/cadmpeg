// SPDX-License-Identifier: Apache-2.0
//! The name, the visibility, the color and the material that a decode gives to
//! the bodies and the design records of a part.

use std::collections::BTreeMap;

use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::physics::PhysicsTarget;

use super::decode;
use crate::test_support::test_bytes::be32;
use crate::test_support::test_container::tetrahedron_topology_catpart;
use crate::test_support::test_feature_tree::{display_value, displayed_part, VP_GLOBAL, VP_MESH};

/// A standard part with one solid, whose main body and geometrical set store
/// `properties`.
fn part(material_owner: u32, properties: &[(u32, &[Vec<u8>])]) -> Vec<u8> {
    let mut file = tetrahedron_topology_catpart();
    file.splice(16..16, displayed_part(Some(material_owner), properties));
    let file_len = u32::try_from(file.len()).expect("bounded CATPart fixture");
    file[8..12].copy_from_slice(&be32(file_len));
    file
}

#[test]
fn a_hidden_named_body_transfers_with_its_color_and_material() {
    let plain = decode(tetrahedron_topology_catpart());
    let decoded = decode(part(
        3,
        &[
            (
                3,
                &[
                    display_value(VP_GLOBAL, &[0x09]),
                    display_value(VP_MESH, &[0x01, 1, 2, 3]),
                ],
            ),
            (7, &[display_value(VP_MESH, &[0x01, 4, 5, 6])]),
        ],
    ));
    let ir = decoded.ir();
    assert_eq!(
        ir.geometry.faces.len(),
        plain.ir().geometry.faces.len(),
        "a hidden body keeps its faces"
    );
    let [body] = ir.geometry.bodies.as_slice() else {
        panic!("one body");
    };
    assert_eq!(body.name.as_deref(), Some("Rotor"));
    assert_eq!(body.visible, Some(false));
    let exactness = decoded.source_fidelity().annotations.exactness();
    for field in ["name", "visible"] {
        assert_eq!(
            exactness[body.id.as_str()].fields()[field],
            cadmpeg_ir::Exactness::Derived
        );
    }

    let colors = ir
        .model
        .appearance_bindings
        .iter()
        .filter(|binding| binding.source_entity_id.is_some())
        .map(|binding| {
            let target = match &binding.target.entity {
                AppearanceTarget::Body(id) => id.as_str().to_owned(),
                AppearanceTarget::Record { arena, id } => {
                    let (_, entity) = id.as_str().rsplit_once('-').expect("an entity key");
                    format!("{arena} {}", entity.trim_start_matches('0'))
                }
                target => panic!("{target:?}"),
            };
            (target, binding.appearance.as_str().to_owned())
        })
        .collect::<Vec<_>>();
    let main = "catia:appearance:rgba#010203ff".to_owned();
    assert_eq!(
        colors,
        [
            (body.id.as_str().to_owned(), main.clone()),
            ("containers 3".to_owned(), main),
            (
                "containers 7".to_owned(),
                "catia:appearance:rgba#040506ff".to_owned()
            ),
        ]
    );

    let [material] = ir.model.physical_materials.as_slice() else {
        panic!("one material");
    };
    assert_eq!(material.name.as_deref(), Some("Steel"));
    let [mass] = ir.model.mass_properties.as_slice() else {
        panic!("one material target");
    };
    assert_eq!(
        mass.target.entity,
        PhysicsTarget::Body {
            body: body.id.clone()
        }
    );
    assert_eq!(mass.material.as_ref(), Some(&material.id));
    let losses = decoded
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.local_code())
        .collect::<Vec<_>>();
    assert!(!losses.contains(&"attributes.material-untransferred"));
    assert!(!losses.contains(&"attributes.visualization-unbound"));
    let findings = cadmpeg_ir::validate_neutral(ir).expect("validate").findings;
    assert!(findings.is_empty(), "{findings:?}");
}

#[test]
fn a_set_and_its_design_records_have_their_stored_names() {
    let decoded = decode(part(7, &[]));
    let names = decoded
        .ir()
        .design
        .containers
        .iter()
        .filter_map(|container| {
            let (Container::Ordered { id, name, .. } | Container::Unordered { id, name, .. }) =
                container
            else {
                return None;
            };
            let (_, entity) = id.as_str().rsplit_once('-')?;
            Some((entity.trim_start_matches('0'), name.as_deref()))
        })
        .filter(|(entity, _)| matches!(*entity, "3" | "7" | "8" | "9"))
        .collect::<BTreeMap<_, _>>();
    assert_eq!(
        names.into_iter().collect::<Vec<_>>(),
        [
            ("3", Some("Rotor")),
            ("7", Some("Wall")),
            ("8", None),
            ("9", None),
        ]
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "attributes.material-untransferred"));
}

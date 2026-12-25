// SPDX-License-Identifier: Apache-2.0

use crate::test_support::source_tag;
use crate::test_support::test_neutral_topology::{
    add_curve, add_edge, add_point, add_vertex, x_axis_line,
};
use cadmpeg_core::decode::{DecodePolicy, ResourceDimension};
use std::collections::BTreeSet;

use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::CadIr;

use crate::loss::IgesLossCode;
use crate::test_support::decode;
use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};
use crate::test_support::test_solids_and_structure::{
    explicit_tetrahedron_solid_with_boolean_file, nested_brep_boolean_file, primitive_solids_file,
    procedural_and_boolean_solids_file,
};

const EPS_PROFILE_CLOSURE: f64 = 1.0e-9;

fn assert_csg_refusal(bytes: &[u8], operation: &str, dimension: ResourceDimension) {
    cadmpeg_test_support::decode::resource_refusal_at(
        &crate::IgesCodec,
        bytes,
        &mut DecodeOptions {
            policy: DecodePolicy::service(),
            ..DecodeOptions::default()
        },
        dimension,
        operation,
        0,
    );
}

/// Asserts that `result` reports only that the solids of the Directory Entries
/// `entries` have no body.
#[track_caller]
fn assert_no_body(result: &cadmpeg_ir::codec::DecodeResult, entries: &[&str]) {
    let reported = result
        .report()
        .losses
        .iter()
        .map(|loss| (loss.code.clone(), source_tag(loss).unwrap().to_owned()))
        .collect::<Vec<_>>();
    let expected = entries
        .iter()
        .map(|entry| {
            (
                IgesLossCode::CsgSolidUnsynthesized.kind(),
                format!("directory_entry:{entry}"),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(reported, expected);
}

#[test]
fn csg_boolean_tree_validation_refuses_recursion() {
    let boolean = procedural_and_boolean_solids_file();
    assert_csg_refusal(
        &boolean,
        "iges boolean tree validation",
        ResourceDimension::RecursionDepth,
    );
}

#[test]
fn profile_closure_rejects_conflicting_edge_occurrences() {
    let curve_id = CurveId::mint("iges:model:curve#D1").expect("identity grammar");
    let mut ir = CadIr::empty();
    add_curve(&mut ir, &curve_id, x_axis_line());
    add_point(&mut ir, "closed-point", Point3::new(0.0, 0.0, 0.0));
    add_point(&mut ir, "open-point", Point3::new(1.0, 0.0, 0.0));
    add_vertex(&mut ir, "closed-start", "closed-point");
    add_vertex(&mut ir, "closed-end", "closed-point");
    add_vertex(&mut ir, "open-start", "closed-point");
    add_vertex(&mut ir, "open-end", "open-point");
    add_edge(
        &mut ir,
        "closed-occurrence",
        &curve_id,
        [0.0, 1.0],
        ["closed-start", "closed-end"],
    );
    add_edge(
        &mut ir,
        "open-occurrence",
        &curve_id,
        [0.0, 1.0],
        ["open-start", "open-end"],
    );

    assert_eq!(super::profile_closed(&ir, 1, EPS_PROFILE_CLOSURE), None);
}

#[test]
fn decode_types_all_csg_primitive_solids_and_defaults() {
    let result = decode(primitive_solids_file());
    let solids = &result.ir().native.namespace_any("iges").unwrap().arenas()["primitive_solids"];
    assert_eq!(solids.len(), 8);
    let block = solids
        .iter()
        .find(|solid| solid.id() == "iges:solid:primitive#D1")
        .unwrap();
    assert_eq!(block.fields().unwrap()["kind"], "block");
    assert_eq!(block.fields().unwrap()["dimensions"]["x_length"], 2.0);
    assert_eq!(block.fields().unwrap()["origin"][0], 1.0);
    let default_block = solids
        .iter()
        .find(|solid| solid.id() == "iges:solid:primitive#D3")
        .unwrap();
    assert!(default_block.fields().unwrap()["origin"][0].is_null());
    assert_eq!(
        solids
            .iter()
            .map(|solid| solid.fields().unwrap()["kind"].as_str().unwrap().to_owned())
            .collect::<std::collections::BTreeSet<_>>(),
        std::collections::BTreeSet::from(
            [
                "block",
                "ellipsoid",
                "right_angular_wedge",
                "right_circular_cone_frustum",
                "right_circular_cylinder",
                "sphere",
                "torus",
            ]
            .map(str::to_owned)
        )
    );
    assert_no_body(
        &result,
        &["D1", "D3", "D5", "D7", "D9", "D11", "D13", "D15"],
    );
}

#[test]
fn decode_rejects_invalid_csg_primitive_dimensions_semantically() {
    let bytes = owned_test_file(&[OwnedTestEntity::new(
        160,
        0,
        "TORUS",
        "00000000",
        "160,1,2,0,0,0,0,0,1;",
    )]);
    let result = decode(bytes);
    assert_eq!(
        result.ir().native.namespace_any("iges").unwrap().arenas()["primitive_solids"].len(),
        1
    );
    assert!(result.report().losses.iter().any(|loss| loss
        .message
        .contains("primitive dimension invariant is violated")));
    assert!(!result.report().geometry_transferred());
}

#[test]
fn decode_applies_declared_real_significance_to_primitive_axes() {
    for (axes, decoded) in [
        (".8,.6,0,-.60000116,.8,0", true),
        (".8,.6,0,-.60000118,.8,0", false),
        (".8D0,.6D0,0,-.6000001D0,.8D0,0", false),
    ] {
        let bytes = owned_test_file(&[OwnedTestEntity::new(
            168,
            0,
            "ELLIPSO",
            "00000000",
            format!("168,3,2,1,0,0,0,{axes};"),
        )]);
        let result = decode(bytes);

        if decoded {
            assert_no_body(&result, &["D1"]);
        } else {
            assert!(result.report().losses[0]
                .message
                .contains("primitive axes are not orthonormal"));
        }
    }
}

#[test]
fn decode_types_swept_solids_and_balanced_boolean_postfix() {
    let result = decode(procedural_and_boolean_solids_file());
    let native = result.ir().native.namespace_any("iges").unwrap();
    let procedural = &native.arenas()["procedural_solids"];
    assert_eq!(procedural.len(), 3);
    let open_revolution = procedural
        .iter()
        .find(|solid| solid.id() == "iges:solid:procedural#D5")
        .unwrap();
    assert_eq!(open_revolution.fields().unwrap()["kind"], "revolution");
    assert_eq!(open_revolution.fields().unwrap()["form"], 0);
    assert_eq!(open_revolution.fields().unwrap()["amount"], 0.5);
    let closed_revolution = procedural
        .iter()
        .find(|solid| solid.id() == "iges:solid:procedural#D7")
        .unwrap();
    assert_eq!(closed_revolution.fields().unwrap()["form"], 1);
    let extrusion = procedural
        .iter()
        .find(|solid| solid.id() == "iges:solid:procedural#D9")
        .unwrap();
    assert_eq!(extrusion.fields().unwrap()["kind"], "linear_extrusion");
    let trees = &native.arenas()["boolean_trees"];
    assert_eq!(trees.len(), 1);
    assert_eq!(trees[0].fields().unwrap()["declared_length"], 3);
    assert_eq!(
        trees[0].fields().unwrap()["terms"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    let selected = &native.arenas()["selected_components"];
    assert_eq!(selected.len(), 1);
    assert_eq!(
        selected[0].fields().unwrap()["boolean_tree"],
        "iges:solid:boolean-tree#D15"
    );
    assert_eq!(selected[0].fields().unwrap()["selection_point"][0], 1.0);
    assert_no_body(&result, &["D5", "D7", "D9", "D17"]);
}

#[test]
fn decode_applies_declared_real_significance_to_solid_sweep_axes() {
    for (axis, decoded) in [
        ("0,0,.9999995", true),
        ("0,0,.99999949", false),
        (".5773503D0,.5773503D0,.5773503D0", false),
    ] {
        let bytes = owned_test_file(&[
            OwnedTestEntity::new(100, 0, "PROFILE", "00010000", "100,0,0,0,1,0,1,0;"),
            OwnedTestEntity::new(164, 0, "EXTRUDE", "00000000", format!("164,1,5,{axis};")),
        ]);
        let result = decode(bytes);

        let sweep_loss = result
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.contains("solid sweep axis is invalid"));
        assert_eq!(!sweep_loss, decoded, "{axis}");
    }
}

#[test]
fn decode_brackets_solid_profile_closure_at_the_global_resolution() {
    for (end, decoded) in [
        ("0.99999950099937551,0.000999", true),
        ("0.99999949899937457,0.001001", false),
    ] {
        let bytes = owned_test_file(&[
            OwnedTestEntity::new(
                100,
                0,
                "PROFILE",
                "00010000",
                format!("100,0,0,0,1,0,{end};"),
            ),
            OwnedTestEntity::new(164, 0, "EXTRUDE", "00000000", "164,1,5,0,0,1;"),
        ]);
        let result = decode(bytes);

        let closure_loss = result.report().losses.iter().any(|loss| {
            loss.message
                .contains("sweep form disagrees with profile closure")
        });
        assert_eq!(!closure_loss, decoded, "{end}");
    }
}

#[test]
fn decode_types_form_one_boolean_tree_with_brep_operand() {
    let result = decode(explicit_tetrahedron_solid_with_boolean_file());
    let trees = &result.ir().native.namespace_any("iges").unwrap().arenas()["boolean_trees"];
    let tree = trees
        .iter()
        .find(|tree| tree.id() == "iges:solid:boolean-tree#D59")
        .unwrap_or_else(|| panic!("losses={:#?}", result.report().losses));
    assert_eq!(tree.fields().unwrap()["form"], 1);
    assert_eq!(
        tree.fields().unwrap()["terms"][0]["entity"],
        "iges:entity:directory#55"
    );
    let assembly = result.ir().native.namespace_any("iges").unwrap().arenas()["solid_assemblies"]
        .iter()
        .find(|assembly| assembly.id() == "iges:product:solid-assembly#D61")
        .unwrap();
    assert_eq!(assembly.fields().unwrap()["form"], 1);
    assert_eq!(
        assembly.fields().unwrap()["items"][0]["item"],
        "iges:entity:directory#55"
    );
    let instance = result.ir().native.namespace_any("iges").unwrap().arenas()["solid_instances"]
        .iter()
        .find(|instance| instance.id() == "iges:product:solid-instance#D63")
        .unwrap();
    assert_eq!(instance.fields().unwrap()["form"], 1);
    assert_eq!(
        instance.fields().unwrap()["solid"],
        "iges:entity:directory#55"
    );
    assert_no_body(&result, &["D59"]);
}

#[test]
fn decode_requires_direct_brep_operand_for_boolean_form_one() {
    let result = decode(nested_brep_boolean_file());
    let trees = &result.ir().native.namespace_any("iges").unwrap().arenas()["boolean_trees"];
    assert_eq!(trees.len(), 6);
    let invalid_entities = result
        .report()
        .losses
        .iter()
        .filter(|loss| crate::test_support::reports(loss, IgesLossCode::GeometryNotProjected))
        .map(|loss| {
            if cadmpeg_ir::unknown::part::gives_up(&loss.code) {
                let (name, _) = loss
                    .message
                    .strip_prefix("part entity \"")
                    .and_then(|rest| rest.split_once('"'))
                    .unwrap();
                return format!("directory_entry:{name}");
            }
            source_tag(loss).unwrap().to_owned()
        })
        .collect::<BTreeSet<_>>();
    assert_eq!(
        invalid_entities,
        BTreeSet::from([
            "directory_entry:D1".to_owned(),
            "directory_entry:D9".to_owned(),
            "directory_entry:D15".to_owned(),
            "directory_entry:D17".to_owned(),
        ])
    );
}

#[test]
fn decode_validates_selected_component_parameter_pointer() {
    let bytes = owned_test_file(&[
        OwnedTestEntity::new(180, 0, "BOOL", "00000200", "180,1,1;"),
        OwnedTestEntity::new(116, 0, "POINT", "00000200", "116,0,0,0,0;"),
        OwnedTestEntity::new(182, 0, "GOOD", "00000200", "182,1,0,0,0;"),
        OwnedTestEntity::new(182, 0, "EVEN", "00000200", "182,2,0,0,0;"),
        OwnedTestEntity::new(182, 0, "WRONG", "00000200", "182,3,0,0,0;"),
        OwnedTestEntity::new(182, 0, "MISSING", "00000200", "182,99,0,0,0;"),
        OwnedTestEntity::new(182, 0, "NEGATIVE", "00000200", "182,-1,0,0,0;"),
    ]);
    let even_pointer_offset = bytes
        .windows(5)
        .position(|window| window == b"182,2")
        .unwrap()
        + 4;
    let result = decode(bytes);
    let native = result.ir().native.namespace_any("iges").unwrap();
    let selected = &native.arenas()["selected_components"];
    let component = |sequence| {
        selected
            .iter()
            .find(|component| {
                component.id() == format!("iges:solid:selected-component#D{sequence}")
            })
            .unwrap()
    };
    assert_eq!(
        component(5).fields().unwrap()["boolean_tree"],
        "iges:solid:boolean-tree#D1"
    );
    assert!([7, 9, 11, 13]
        .into_iter()
        .all(|sequence| component(sequence).fields().unwrap()["boolean_tree"].is_null()));

    for (sequence, resolution) in [
        (5, "resolved"),
        (7, "even_sequence"),
        (9, "wrong_type"),
        (11, "dangling"),
        (13, "out_of_range"),
    ] {
        let entity = native.arenas()["entities"]
            .iter()
            .find(|entity| entity.id() == format!("iges:entity:directory#{sequence}"))
            .unwrap();
        let reference = &entity.fields().unwrap()["references"][0];
        assert_eq!(reference["kind"], "parameter");
        assert_eq!(reference["parameter_index"], 1);
        assert_eq!(reference["expected"], "type-180-form-0-or-1");
        assert_eq!(reference["resolution"], resolution);
    }

    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == IgesLossCode::PointerUnresolved.kind())
            .count(),
        4
    );
    let even_loss = result
        .report()
        .losses
        .iter()
        .find(|loss| {
            loss.code == IgesLossCode::PointerUnresolved.kind()
                && loss.message.contains("D7 Parameter pointer 2")
        })
        .unwrap();
    let provenance = even_loss.provenance.as_ref().unwrap();
    assert_eq!(
        provenance.offset,
        cadmpeg_core::decode::u64_from_index(even_pointer_offset)
    );
    assert_eq!(provenance.tag.as_deref(), Some("D7:parameter[1]"));
}

#[test]
fn decode_rejects_cyclic_boolean_tree_references() {
    let bytes = owned_test_file(&[
        OwnedTestEntity::new(158, 0, "SPHERE", "00000000", "158,1,0,0,0;"),
        OwnedTestEntity::new(180, 0, "TREE1", "00000000", "180,3,-1,-5,1;"),
        OwnedTestEntity::new(180, 0, "TREE2", "00000000", "180,3,-1,-3,1;"),
    ]);
    let result = decode(bytes);
    assert_eq!(
        result.ir().native.namespace_any("iges").unwrap().arenas()["boolean_trees"].len(),
        2
    );
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss
                .message
                .contains("Boolean operands, form, or reference acyclicity is invalid"))
            .count(),
        2
    );
}

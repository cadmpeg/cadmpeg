// SPDX-License-Identifier: Apache-2.0
use std::collections::BTreeSet;

use cadmpeg_ir::features::geometry::{FeatureDirection3, FinitePoint3};
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::ids::FeatureResultTopologyId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::decode::Coverage;
use cadmpeg_ir::scalar::{NonZeroLength, PositiveAngle, PositiveLength};
use cadmpeg_ir::sketches::SketchId;

use super::*;
use crate::decode::operation::{
    Chamfer, Extrude, ExtrudeExtent, Hole, RevolutionAxis, Revolve, Round, Thicken, ThickenSide,
    Travel, TreeNode,
};

fn record(operation: Operation) -> FeatureRecord {
    FeatureRecord::new(
        FeatureId::mint("creo:model:feature#40").expect("feature id"),
        operation,
    )
}

fn coverage(scan: &ContainerScan, operation: Operation) -> Coverage {
    let mut coverage = Coverage::default();
    collect_feature_coverage(scan, &[record(operation)], &[], 0, &mut coverage);
    coverage
}

/// The measures of one feature of `operation` that are not zero, without the
/// prefix and the suffix that every measure has.
fn counted(operation: Operation) -> BTreeSet<String> {
    coverage(&crate::test_support::empty_container_scan(), operation)
        .iter()
        .filter(|(_, count)| **count != 0)
        .filter_map(|(key, _)| {
            key.strip_prefix("transferred_")?
                .strip_suffix("_feature_count")
        })
        .map(str::to_owned)
        .collect()
}

fn set(keys: &[&str]) -> BTreeSet<String> {
    keys.iter().map(|key| (*key).to_owned()).collect()
}

fn sketch() -> Profile {
    Profile::Sketch(SketchId::mint("creo:model:sketch#917").expect("sketch id"))
}

fn native<I>() -> Operand<I> {
    Operand::Native("creo:visibgeom:surface#226".to_owned())
}

fn length() -> PositiveLength {
    PositiveLength::new(2.0).expect("positive length")
}

fn along_z() -> FeatureDirection3 {
    FeatureDirection3::new(Vector3::new(0.0, 0.0, 1.0)).expect("direction")
}

fn origin() -> FinitePoint3 {
    FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("point")
}

fn extrude(profile: Profile, extent: Option<ExtrudeExtent>, effect: Effect) -> Operation {
    Operation::Extrude(Extrude {
        profile,
        travel: Travel::Unread,
        extent,
        effect,
        solid: None,
    })
}

fn revolve(profile: Profile, read: bool, effect: Effect) -> Operation {
    Operation::Revolve(Revolve {
        profile,
        axis: read.then(|| RevolutionAxis {
            origin: origin(),
            direction: along_z(),
        }),
        angle: read.then_some(PositiveAngle::FULL_TURN),
        effect,
        solid: None,
    })
}

#[test]
fn a_file_without_features_states_every_measure_as_zero() {
    let mut coverage = Coverage::default();
    collect_feature_coverage(
        &crate::test_support::empty_container_scan(),
        &[],
        &[],
        0,
        &mut coverage,
    );
    for key in FEATURE_KEYS {
        assert_eq!(coverage.get(key.as_str()), Some(&0), "{}", key.as_str());
    }
    assert_eq!(coverage.get("transferred_feature_count"), Some(&0));
}

#[test]
fn a_sweep_counts_the_operands_its_rows_do_not_give() {
    let depth = ExtrudeExtent::OneSided(NonZeroLength::new(2.0).expect("depth"));
    assert_eq!(
        counted(extrude(sketch(), Some(depth), Effect::Cut)),
        set(&["extrude", "typed"])
    );
    assert_eq!(
        counted(extrude(Profile::Unread, None, Effect::Unread)),
        set(&[
            "extrude",
            "typed",
            "incomplete_extrude",
            "incomplete_sweep",
            "unresolved_extrude_profile",
            "incomplete_extrude_termination",
            "unresolved_extrude_boolean_operation",
        ])
    );
    assert_eq!(
        counted(extrude(
            Profile::Native("creo:featdefs:feature_definition#40".to_owned()),
            Some(depth),
            Effect::Join
        )),
        set(&[
            "extrude",
            "typed",
            "incomplete_extrude",
            "incomplete_sweep",
            "native_extrude_profile",
        ])
    );
    assert_eq!(
        counted(revolve(sketch(), true, Effect::NewBody)),
        set(&["revolve", "typed"])
    );
    assert_eq!(
        counted(revolve(Profile::Unread, false, Effect::Unread)),
        set(&[
            "revolve",
            "typed",
            "incomplete_revolve",
            "incomplete_sweep",
            "unresolved_revolve_profile",
            "unresolved_revolve_axis",
            "incomplete_revolve_extent",
            "unresolved_revolve_boolean_operation",
        ])
    );
}

#[test]
fn a_hole_counts_the_operands_its_rows_do_not_give() {
    let hole = |entry, placements, form, read: bool| {
        Operation::Hole(Hole {
            entry,
            placements,
            form,
            diameter: read.then(length),
            depth: read.then(|| NonZeroLength::new(2.0).expect("depth")),
            flat_bottom: false,
        })
    };
    let directed = HolePlacement::Directed {
        position: origin(),
        direction: along_z(),
    };
    assert_eq!(
        counted(hole(None, vec![directed], HoleForm::Simple, true)),
        set(&["hole", "typed"])
    );
    assert_eq!(
        counted(hole(
            Some(Operand::Unread),
            Vec::new(),
            HoleForm::Unread,
            false
        )),
        set(&[
            "hole",
            "typed",
            "incomplete_hole",
            "incomplete_recognized",
            "unresolved_hole_location",
            "unresolved_hole_face_selection",
            "unresolved_hole_direction",
            "unresolved_hole_kind",
            "unresolved_hole_diameter",
            "incomplete_hole_termination",
        ])
    );
    assert_eq!(
        counted(hole(
            Some(native()),
            vec![HolePlacement::Axis {
                origin: origin(),
                axis: along_z(),
            }],
            HoleForm::Counterbore {
                diameter: None,
                depth: Some(length()),
            },
            true
        )),
        set(&[
            "hole",
            "typed",
            "incomplete_hole",
            "incomplete_recognized",
            "native_hole_face_selection",
            "unresolved_hole_direction",
            "unresolved_hole_kind",
        ])
    );
}

#[test]
fn an_edge_treatment_counts_the_operands_its_rows_do_not_give() {
    let unread = Operation::Round(Round {
        edges: Operand::Unread,
        radius: None,
    });
    let mut keys = set(&[
        "fillet",
        "typed",
        "incomplete_fillet",
        "incomplete_recognized",
        "unresolved_fillet_edge_selection",
        "unresolved_fillet_radius",
        "unresolved_fillet_radius_without_generated_surface",
    ]);
    assert_eq!(counted(unread.clone()), keys);

    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces.rows.push(crate::surface::SurfaceRow {
        id: 7,
        kind: crate::surface::SurfaceKind::Plane,
        feature_id: 40,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: 0,
    });
    let coverage = coverage(&scan, unread);
    assert_eq!(
        coverage.get("transferred_unresolved_fillet_radius_with_generated_surface_feature_count"),
        Some(&1)
    );
    assert_eq!(
        coverage
            .get("transferred_unresolved_fillet_radius_without_generated_surface_feature_count"),
        Some(&0)
    );

    keys = set(&[
        "fillet",
        "typed",
        "incomplete_fillet",
        "incomplete_recognized",
        "native_fillet_edge_selection",
    ]);
    assert_eq!(
        counted(Operation::Round(Round {
            edges: native(),
            radius: Some(length()),
        })),
        keys
    );
    assert_eq!(
        counted(Operation::Chamfer(Chamfer {
            edges: Operand::Unread,
            distance: None,
        })),
        set(&[
            "chamfer",
            "typed",
            "incomplete_chamfer",
            "incomplete_recognized",
            "unresolved_chamfer_edge_selection",
            "unresolved_chamfer_spec",
        ])
    );
}

#[test]
fn a_draft_and_a_surface_operation_count_the_operands_their_rows_do_not_give() {
    assert_eq!(
        counted(Operation::Draft { neutral: native() }),
        set(&[
            "draft",
            "typed",
            "incomplete_draft",
            "incomplete_recognized",
            "unresolved_draft_face_selection",
            "native_draft_neutral_plane",
            "unresolved_draft_direction",
            "unresolved_draft_angle",
            "unresolved_draft_outward",
        ])
    );
    assert_eq!(
        counted(Operation::Fill(FillBoundary::Unread)),
        set(&[
            "filled_surface",
            "typed",
            "incomplete_filled_surface",
            "incomplete_surface_operation",
            "unresolved_filled_surface_boundary",
        ])
    );
    assert_eq!(
        counted(Operation::Merge { faces: native() }),
        set(&[
            "knit_surface",
            "typed",
            "incomplete_knit_surface",
            "incomplete_surface_operation",
            "native_knit_surface_faces",
        ])
    );
    assert_eq!(
        counted(Operation::Thicken(Thicken {
            faces: native(),
            offset: Some((length(), ThickenSide::Forward)),
        })),
        set(&[
            "thicken",
            "typed",
            "incomplete_thicken",
            "incomplete_surface_operation",
            "unresolved_thicken_faces",
        ])
    );
}

#[test]
fn an_operation_whose_operands_have_no_reading_counts_as_incomplete() {
    assert_eq!(
        counted(Operation::Intersect),
        set(&[
            "section_shape",
            "typed",
            "incomplete_section_shape",
            "incomplete_other_construction",
        ])
    );
    assert_eq!(
        counted(Operation::Mirror),
        set(&[
            "pattern",
            "typed",
            "incomplete_pattern",
            "incomplete_other_construction",
            "unresolved_pattern_seed",
            "unresolved_pattern_transform",
        ])
    );
    for (operation, key) in [
        (Operation::DatumPlane(None), "unresolved_datum_plane"),
        (
            Operation::CoordinateSystem(None),
            "unresolved_datum_coordinate_system",
        ),
        (Operation::BoundaryBlend, "unresolved_boundary_surface"),
    ] {
        assert_eq!(
            counted(operation),
            set(&[key, "typed", "explicitly_unresolved"])
        );
    }
    assert_eq!(
        counted(Operation::TreeNode(TreeNode::Annotations)),
        set(&["typed"])
    );
    let native = Operation::Native {
        kind: "Future Feature".to_owned(),
    };
    assert_eq!(counted(native), set(&["native"]));
    assert_eq!(
        counted(Operation::CurveEquation {
            frame: None,
            entity_id: 7,
            assignments: 3,
        }),
        set(&["native"])
    );
}

#[test]
fn coverage_counts_the_results_and_their_edges() {
    let mut coverage = Coverage::default();
    collect_feature_coverage(
        &crate::test_support::empty_container_scan(),
        &[record(Operation::StoredGeometry)],
        &[FeatureResult {
            feature: FeatureId::mint("creo:model:feature#40").expect("feature id"),
            surfaces: vec![7],
            curves: vec![8, 9],
            copy: FeatureResultTopologyId::mint("creo:model:feature-result-topology#40")
                .expect("result id"),
        }],
        0,
        &mut coverage,
    );
    for (key, count) in [
        ("transferred_feature_count", 1),
        ("transferred_feature_result_topology_count", 1),
        ("transferred_feature_result_edge_count", 2),
    ] {
        assert_eq!(coverage.get(key), Some(&count), "{key}");
    }
}

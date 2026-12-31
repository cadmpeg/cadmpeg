// SPDX-License-Identifier: Apache-2.0
use super::{apply, with_stored_placement};
use crate::decode::operation::{Faces, Hole, HoleForm, HolePlacement};
use crate::decode::source_carriers::SourceUnitCarriers;
use crate::feature::hole_places::{hole_places, HolePlace};
use crate::feature::schema::SchemaClass;
use crate::loss::CreoLossCode;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, NonZeroLength, NonzeroVector3};

fn stored() -> HolePlace {
    let mut bytes = b"#FeatDefs\n\xe0\x00feat_defs_911\0\xf2\xf8\x01\xf7\x02\xfb\xe3\xf7\x03\x2a\xf6\x02\xe1\xe3".to_vec();
    bytes.extend([0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe5]);
    bytes.extend([0xf6, 0, 0xf8, 1, 0xf7, 4, 0xfb, 0xe3, 0xf7, 5]);
    bytes.extend([
        0x93, 0xf0, 0x2f, 0x10, 0, 0xf6, 0xf6, 0xf6, 0xf6, 0, 0, 0, 0xe6, 0xf6,
    ]);
    bytes.extend([0xf2, 0xf7, 8, 0xf8, 1, 0xf7, 8, 0xfb, 0xe3]);
    let places = hole_places(&bytes);
    *places.first().expect("stored placement")
}

fn directed(position: [f64; 3], direction: [f64; 3]) -> HolePlacement {
    HolePlacement::Directed {
        position: FinitePoint3::new(Point3::from(position)).unwrap(),
        direction: NonzeroVector3::new(Vector3::from(direction)).unwrap(),
    }
}

fn hole(placements: Vec<HolePlacement>) -> Hole {
    Hole {
        entry: Some(Faces::Native("creo:visibgeom:surface#7".into())),
        placements,
        direction_from_axis: true,
        form: HoleForm::Simple,
        diameter: None,
        depth: NonZeroLength::new(10.),
        flat_bottom: true,
        extent: crate::decode::operation::HoleExtent::Stored,
    }
}

#[test]
fn feat_defs_places_a_hole_without_a_geometric_position_and_keeps_its_depth() {
    let mut found = hole(vec![]);
    let before = found.clone();
    assert_eq!(apply(&mut found, &stored()), None);
    assert_eq!(found.placements, vec![directed([0.; 3], [0., 0., 1.])]);
    assert!(!found.direction_from_axis);
    assert_eq!(found.depth, before.depth);
    assert_eq!(found.depth_loss(), None);
    assert_eq!(found.entry, before.entry);
}

#[test]
fn feat_defs_disagreement_keeps_the_geometry_and_its_assumption() {
    for placement in [
        directed([1., 0., 0.], [0., 0., 1.]),
        directed([0.; 3], [1., 0., 0.]),
    ] {
        let mut found = hole(vec![placement]);
        let before = found.clone();
        assert_eq!(
            apply(&mut found, &stored()),
            Some(CreoLossCode::FeatureHolePlacementConflict)
        );
        assert_eq!(found, before);
    }
}

#[test]
fn feat_defs_start_at_the_other_end_keeps_the_depth_and_drops_the_entry_face() {
    let mut found = hole(vec![directed([0., 0., 10.], [0., 0., -1.])]);
    assert_eq!(
        apply(&mut found, &stored()),
        Some(CreoLossCode::FeatureHoleStartOperandsUnread)
    );
    assert_eq!(found.placements, vec![directed([0.; 3], [0., 0., 1.])]);
    assert_eq!(found.depth, NonZeroLength::new(10.));
    assert_eq!(found.entry, None);
    assert!(!found.direction_from_axis);
}

#[test]
fn feat_defs_start_before_the_bore_measures_the_depth_to_its_far_end() {
    for placement in [
        directed([0., 0., 2.], [0., 0., 1.]),
        directed([0., 0., 12.], [0., 0., -1.]),
    ] {
        let mut found = hole(vec![placement]);
        assert_eq!(
            apply(&mut found, &stored()),
            Some(CreoLossCode::FeatureHoleStartOperandsUnread)
        );
        assert_eq!(found.depth, NonZeroLength::new(12.));
        assert_eq!(
            found.depth_loss(),
            Some(CreoLossCode::FeatureHoleDepthComputed)
        );
        assert_eq!(found.entry, None);
    }
}

#[test]
fn feat_defs_agreement_keeps_the_supported_depth_and_entry_face() {
    let mut found = hole(vec![directed([0.; 3], [0., 0., 1.])]);
    let before = found.clone();
    assert_eq!(apply(&mut found, &stored()), None);
    assert_eq!(found.depth, before.depth);
    assert_eq!(found.depth_loss(), None);
    assert_eq!(found.entry, before.entry);
    assert!(!found.direction_from_axis);
    // The bore lies behind the start, so no depth is left along the stored sense.
    let mut reversed = hole(vec![directed([0.; 3], [0., 0., -1.])]);
    assert_eq!(
        apply(&mut reversed, &stored()),
        Some(CreoLossCode::FeatureHoleStartOperandsUnread)
    );
    assert_eq!(reversed.depth, None);
    assert_eq!(reversed.entry, before.entry);
}

#[test]
fn feat_defs_places_an_unoriented_axis_but_refuses_multiple_axes() {
    let mut found = hole(vec![HolePlacement::Axis {
        origin: FinitePoint3::new(Point3::new(0., 0., 10.)).unwrap(),
        axis: NonzeroVector3::new(Vector3::new(0., 0., -2.)).unwrap(),
    }]);
    assert_eq!(apply(&mut found, &stored()), None);
    assert_eq!(found.placements, vec![directed([0.; 3], [0., 0., 1.])]);
    assert_eq!(found.depth, NonZeroLength::new(10.));
    let mut several = hole(vec![directed([0.; 3], [0., 0., 1.]); 2]);
    let before = several.clone();
    assert_eq!(
        apply(&mut several, &stored()),
        Some(CreoLossCode::FeatureHolePlacementConflict)
    );
    assert_eq!(several, before);
}

#[test]
fn only_a_present_hole_with_visible_geometry_gets_a_stored_place() {
    let mut scan = crate::test_support::one_surface_feature_scan(
        42,
        SchemaClass::Hole,
        crate::surface::SurfaceKind::Cylinder,
    );
    scan.features.ids.push(42);
    scan.features.hole_places.push(stored());
    let carriers = SourceUnitCarriers::default();
    let found = hole(vec![directed([0.; 3], [0., 0., 1.])]);
    assert!(!with_stored_placement(&scan, &carriers, 42, found.clone()).direction_from_axis);
    scan.features.ids.clear();
    assert_eq!(
        with_stored_placement(&scan, &carriers, 42, found.clone()),
        found
    );
    scan.features.ids.push(42);
    scan.surfaces.nonvisible_rows = std::mem::take(&mut scan.surfaces.rows);
    assert_eq!(
        with_stored_placement(&scan, &carriers, 42, found.clone()),
        found
    );
    scan.surfaces.rows = std::mem::take(&mut scan.surfaces.nonvisible_rows);
    scan.features.operation_states = crate::feature::operations::operation_states(b"Hole id 42\0");
    assert!(!scan.features.operation_states.is_empty());
    assert_eq!(
        with_stored_placement(&scan, &carriers, 42, found.clone()),
        found
    );
    scan.features.operation_states.clear();
    scan.features.hole_places.clear();
    assert_eq!(
        with_stored_placement(&scan, &carriers, 42, found.clone()),
        found
    );
    assert!(carriers.take_losses().is_empty());
}

#[test]
fn feat_defs_conflict_is_reported_for_the_hole_that_keeps_its_geometry() {
    let mut scan = crate::test_support::one_surface_feature_scan(
        42,
        SchemaClass::Hole,
        crate::surface::SurfaceKind::Cylinder,
    );
    scan.features.ids.push(42);
    scan.features.hole_places.push(stored());
    let carriers = SourceUnitCarriers::default();
    let found = hole(vec![directed([1., 0., 0.], [0., 0., 1.])]);
    assert_eq!(
        with_stored_placement(&scan, &carriers, 42, found.clone()),
        found
    );
    let losses = carriers.take_losses();
    let [loss] = losses.as_slice() else {
        panic!("one conflict loss");
    };
    assert_eq!(loss.code, CreoLossCode::FeatureHolePlacementConflict.kind());
    assert_eq!(loss.entity.as_deref(), Some("creo:model:feature#42"));
}

#[test]
fn a_changed_start_keeps_the_dimensions_of_the_counterbore() {
    use cadmpeg_ir::scalar::PositiveLength;
    let mut found = hole(vec![directed([0., 0., 10.], [0., 0., -1.])]);
    found.form = HoleForm::Counterbore {
        diameter: PositiveLength::new(8.),
        depth: PositiveLength::new(2.),
    };
    let form = found.form;
    apply(&mut found, &stored());
    assert_eq!(found.form, form);
}

#[test]
fn a_through_all_extent_survives_a_numeric_start_adjustment_without_a_depth_note() {
    let mut found = hole(vec![directed([0., 0., 2.], [0., 0., 1.])]);
    found.extent = crate::decode::operation::HoleExtent::ThroughAll;
    assert_eq!(
        apply(&mut found, &stored()),
        Some(CreoLossCode::FeatureHoleStartOperandsUnread)
    );
    assert_eq!(found.depth, NonZeroLength::new(12.));
    assert_eq!(
        found.extent,
        crate::decode::operation::HoleExtent::ThroughAll
    );
    assert_eq!(found.depth_loss(), None);
}

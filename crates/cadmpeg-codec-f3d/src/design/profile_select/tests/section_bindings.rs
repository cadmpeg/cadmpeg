// SPDX-License-Identifier: Apache-2.0
//! What a Loft section or a Revolve profile binds when its curves form no one
//! chain, when it picks a text, and when its Sketch is spatial.

use super::super::{
    bind_loft_and_revolve_sketch_selections, BoundSketchSelections, EntitySelectionPathResolution,
    ProfileGeometryWork, SketchProfileResolution,
};
use super::coincident_losses::{line, profile_group, sketch_of, OWNER, STREAM};
use super::{loop_selection, spatial_line, spatial_profile};
use crate::design::decode::operands::face_sources::indexed_operand_headers;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::design::revolutions::Revolution;
use crate::design::sketches::{
    SketchEntity, SketchGeometry, SpatialSketch, SpatialSketchEntity, SpatialSketchGeometry,
};
use crate::loss::F3dLossCode;
use crate::record_ids::neutral_spatial_sketch_id;
use crate::test_support::indexed_header;
use crate::test_support::multiple_profiles::{
    fixture_with_member_ring, fixture_with_nested_records,
};
use crate::test_support::zip_fixture::with_scan;
use cadmpeg_f3d_native::ids::neutral_sketch_curve_id;
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use cadmpeg_f3d_native::records::sketch_geometry::SketchText;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::Length;

const TEXT_RECORD: u32 = 77;

fn loft_scope() -> DesignParameterScope {
    DesignParameterScope::try_empty(
        &format!("{STREAM}:scope#7"),
        DesignScopePayload::Loft(None),
        7,
    )
    .unwrap()
}

fn bind_loft(
    archive: &[u8],
    headers: &[DesignRecordHeader],
    resolution: &SketchProfileResolution<'_>,
) -> (ProfileRef, bool) {
    let mut groups = [profile_group(7, 9, 100)];
    let scope = loft_scope();
    let bound = with_scan(archive, |scan| {
        bind_loft_and_revolve_sketch_selections(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &ProfileGeometryWork::new(),
            scan,
            &mut groups,
            &indexed_operand_headers(headers),
            resolution,
            (std::slice::from_ref(&scope), &mut []),
        )
        .unwrap()
    });
    let unresolved = holds_unresolved(&bound);
    let mut sections = bound.loft_sections.into_values();
    let section = sections.next().expect("one section");
    assert!(sections.next().is_none());
    (section, unresolved)
}

fn holds_unresolved(bound: &BoundSketchSelections) -> bool {
    bound
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::FeatureProfileRegionUnresolved.kind())
}

/// The section that a selection of every curve of `shapes` binds.
fn picked_curves(shapes: Vec<SketchGeometry>) -> (ProfileRef, bool, Vec<SketchEntityId>) {
    let (placements, sketches, entities, curves) = sketch_of(shapes);
    let named: Vec<u64> = (1..).take(entities.len()).collect();
    let mut selection = loop_selection(100, 0, &named, true);
    selection.id = format!("{STREAM}:profile-100");
    selection.owner_text = OWNER.to_string();
    let (archive, ..) = fixture_with_member_ring(&named, [0, 1, 1]);
    let resolution = SketchProfileResolution {
        paths: EntitySelectionPathResolution {
            profile_curves: std::slice::from_ref(&selection),
            ..super::planar_resolution(&[], &placements, &curves, &sketches, &entities).paths
        },
        ..super::planar_resolution(&[], &placements, &curves, &sketches, &entities)
    };
    let (section, unresolved) = bind_loft(&archive, &[], &resolution);
    let ids = entities.iter().map(|entity| entity.id().clone()).collect();
    (section, unresolved, ids)
}

#[test]
fn an_open_loft_section_is_one_chain_without_a_gap_or_a_branch() {
    let (section, unresolved, ids) = picked_curves(vec![
        line((0.0, 0.0), (1.0, 0.0)),
        line((1.0, 0.0), (2.0, 1.0)),
    ]);
    let ProfileRef::Planar(PlanarProfileRef::SketchEntities { entities, .. }) = section else {
        panic!("the chain is the section: {section:?}");
    };
    assert_eq!(entities.as_slice(), ids);
    assert!(!unresolved);

    let gap = vec![line((0.0, 0.0), (1.0, 0.0)), line((5.0, 0.0), (6.0, 0.0))];
    let branch = vec![
        line((0.0, 0.0), (1.0, 0.0)),
        line((1.0, 0.0), (2.0, 1.0)),
        line((1.0, 0.0), (2.0, -1.0)),
    ];
    for shapes in [gap, branch] {
        let (section, unresolved, _) = picked_curves(shapes);
        assert!(
            matches!(
                section,
                ProfileRef::Planar(PlanarProfileRef::SketchSelection { .. })
            ),
            "{section:?}"
        );
        assert!(unresolved);
    }
}

#[test]
fn an_open_loft_section_accepts_three_sides_of_a_closed_rectangle() {
    let shapes = vec![
        line((0.0, 0.0), (2.0, 0.0)),
        line((2.0, 0.0), (2.0, 1.0)),
        line((2.0, 1.0), (0.0, 1.0)),
        line((0.0, 1.0), (0.0, 0.0)),
    ];
    let (placements, mut sketches, entities, curves) = sketch_of(shapes);
    sketches[0].profiles = vec![entities
        .iter()
        .map(|entity| crate::design::sketches::SketchEntityUse {
            entity: entity.id().clone(),
            reversed: false,
        })
        .collect()];
    let named: Vec<u64> = vec![1, 2, 3];
    let mut selection = loop_selection(100, 0, &named, true);
    selection.id = format!("{STREAM}:profile-100");
    selection.owner_text = OWNER.to_string();
    let (archive, ..) = fixture_with_member_ring(&named, [0, 1, 1]);
    let resolution = SketchProfileResolution {
        paths: EntitySelectionPathResolution {
            profile_curves: std::slice::from_ref(&selection),
            ..super::planar_resolution(&[], &placements, &curves, &sketches, &entities).paths
        },
        ..super::planar_resolution(&[], &placements, &curves, &sketches, &entities)
    };
    let (section, unresolved) = bind_loft(&archive, &[], &resolution);
    let ProfileRef::Planar(PlanarProfileRef::SketchEntities { entities: got, .. }) = section else {
        panic!("three rectangle sides form an open chain: {section:?}");
    };
    assert_eq!(got.len(), 3);
    assert!(!unresolved);
}

type Ends = [(f64, f64, f64); 2];

fn spatial_shape([start, end]: Ends) -> SpatialSketchGeometry {
    let point = |(x, y, z)| Point3::new(x, y, z);
    SpatialSketchGeometry::line(point(start), point(end)).unwrap()
}

fn spatial_circle() -> SpatialSketchGeometry {
    SpatialSketchGeometry::circle(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        Length::new(1.0).unwrap(),
    )
    .unwrap()
}

fn spatial_section(shapes: &[SpatialSketchGeometry], linear_tolerance: f64) -> (ProfileRef, bool) {
    let (placements, _, _, curves) = sketch_of(vec![line((0.0, 0.0), (1.0, 0.0)); shapes.len()]);
    let id = neutral_spatial_sketch_id(&placements[0]);
    let entities: Vec<SpatialSketchEntity> = (1..)
        .zip(shapes)
        .map(|(primary, shape)| {
            let curve = neutral_sketch_curve_id(&id, primary, 0);
            SpatialSketchEntity::new(curve, id.clone(), shape.clone())
        })
        .collect();
    let sketches = [SpatialSketch {
        id,
        name: None,
        visible: None,
        profiles: Vec::new(),
        native_ref: None,
    }];
    let named: Vec<u64> = (1..).take(shapes.len()).collect();
    let mut selection = loop_selection(100, 0, &named, true);
    selection.id = format!("{STREAM}:profile-100");
    selection.owner_text = OWNER.to_string();
    let (archive, ..) = fixture_with_member_ring(&named, [0, 1, 1]);
    let resolution = SketchProfileResolution {
        linear_tolerance,
        paths: EntitySelectionPathResolution {
            profile_curves: std::slice::from_ref(&selection),
            spatial_sketches: &sketches,
            spatial_sketch_entities: &entities,
            ..super::planar_resolution(&[], &placements, &curves, &[], &[]).paths
        },
        ..super::planar_resolution(&[], &placements, &curves, &[], &[])
    };
    bind_loft(&archive, &[], &resolution)
}

/// Whether a Loft section binds the spatial curves `shapes`. A section that
/// does not is reported.
fn binds(shapes: &[SpatialSketchGeometry], linear_tolerance: f64) -> bool {
    let (section, unresolved) = spatial_section(shapes, linear_tolerance);
    let kept = matches!(section, ProfileRef::SpatialSketchSelection { .. });
    let bound = matches!(section, ProfileRef::SpatialSketchEntities { .. });
    assert!(bound != kept && kept == unresolved, "{section:?}");
    bound
}

const FIRST: Ends = [(0.0, 0.0, 0.0), (1.0, 0.0, 0.0)];

#[test]
fn the_spatial_curves_of_a_loft_section_form_one_chain() {
    let chain = [FIRST, [(1.0, 0.0, 0.0), (1.0, 1.0, 1.0)]].map(spatial_shape);
    for tolerance in [1.0e-7, 0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(binds(&chain, tolerance), "{tolerance}");
    }
    let apart = [FIRST, [(5.0, 0.0, 0.0), (6.0, 0.0, 1.0)]].map(spatial_shape);
    assert!(!binds(&apart, 1.0e-7));
}

#[test]
fn a_spatial_curve_without_ends_is_a_loft_section_only_as_one_closed_curve() {
    let unread = SpatialSketchGeometry::Native { kind: "unread" };
    assert!(binds(&[spatial_circle()], 1.0e-7));
    for shapes in [
        vec![spatial_circle(), spatial_shape(FIRST)],
        vec![spatial_circle(), spatial_circle()],
        vec![spatial_shape(FIRST), unread.clone()],
        vec![unread],
    ] {
        assert!(!binds(&shapes, 1.0e-7), "{shapes:?}");
    }
}

/// The section of an operand that picks the text of record `TEXT_RECORD`.
fn text_section(record: u32) -> (ProfileRef, bool, SketchEntityId) {
    let (placements, sketches, mut entities, curves) =
        sketch_of(vec![line((0.0, 0.0), (1.0, 0.0))]);
    let text = SketchEntity::new(
        SketchEntityId::mint("synthetic:test:sketch-entity#text").unwrap(),
        sketches[0].id.clone(),
        SketchGeometry::Text(Box::new(SketchText {
            record_index: record,
            ..crate::test_support::sketch_text::neutral_text_record()
        })),
    );
    let id = text.id().clone();
    entities.push(text);
    let (archive, _, headers, operands) =
        fixture_with_nested_records(1, Some(([0, 0], 93)), &|bytes, record| {
            indexed_header(bytes, *b"308", record + 1);
            bytes.extend_from_slice(&[0; 14]);
            bytes.extend_from_slice(&[1, 1, 1, 0, 0, 0, 1]);
            bytes.extend_from_slice(&7u32.to_le_bytes());
            bytes.extend_from_slice(&[0; 6]);
            indexed_header(bytes, *b"321", record + 2);
            bytes.extend_from_slice(&[0; 22]);
            indexed_header(bytes, *b"363", record + 3);
            bytes.extend_from_slice(&[0; 10]);
            bytes.extend_from_slice(&u64::from(TEXT_RECORD).to_le_bytes());
            indexed_header(bytes, *b"263", record + 4);
        });
    let resolution = SketchProfileResolution {
        entities: &operands,
        ..super::planar_resolution(&[], &placements, &curves, &sketches, &entities)
    };
    let (section, unresolved) = bind_loft(&archive, &headers, &resolution);
    (section, unresolved, id)
}

#[test]
fn a_loft_section_that_picks_a_text_binds_the_text() {
    let (section, unresolved, text) = text_section(TEXT_RECORD);
    let ProfileRef::Planar(PlanarProfileRef::SketchEntities { entities, .. }) = section else {
        panic!("the text is the section: {section:?}");
    };
    assert_eq!(entities.as_slice(), [text]);
    assert!(!unresolved);

    let (section, unresolved, _) = text_section(TEXT_RECORD + 1);
    assert!(
        matches!(
            section,
            ProfileRef::Planar(PlanarProfileRef::SketchSelection { .. })
        ),
        "{section:?}"
    );
    assert!(unresolved);
}

/// Whether a Revolve of the triangle of the spatial curves 1 to 3 has a
/// profile, and whether the binder reports it as unresolved.
fn spatial_revolve(profiles: &[&[u64]]) -> (bool, bool) {
    let (placements, _, _, curves) = sketch_of(vec![line((0.0, 0.0), (1.0, 0.0)); 3]);
    let id = neutral_spatial_sketch_id(&placements[0]);
    let corners = [
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(2.0, 0.0, 0.0),
        Point3::new(1.0, 1.0, 0.0),
    ];
    let spatial_entities = [
        spatial_line(&id, 1, corners[0], corners[1]),
        spatial_line(&id, 2, corners[1], corners[2]),
        spatial_line(&id, 3, corners[2], corners[0]),
    ];
    let spatial_sketches = [SpatialSketch {
        profiles: profiles
            .iter()
            .map(|profile| spatial_profile(&id, profile))
            .collect(),
        id,
        name: None,
        visible: None,
        native_ref: None,
    }];
    let (archive, _, headers, operands) = fixture_with_member_ring(&[1, 2, 3], [0, 1, 1]);
    let mut groups = [profile_group(8, 9, 100)];
    let scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:scope#8"),
        DesignScopePayload::Revolve(None),
        8,
    )
    .unwrap();
    let stored = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "operation": "new_body", "operation_offset": 1,
        "angle": 1.2, "angle_record_index": 20, "angle_offset": 2
    }))
    .unwrap();
    let mut revolutions = [Revolution {
        scope: &scope,
        stored: &stored,
        group: groups[0].id.clone(),
        profile: None,
        inferred: false,
        axis_stored: false,
        axis: None,
        axis_sense: None,
        face_against: None,
        side_faces: None,
        elsewhere: false,
    }];
    let resolution = SketchProfileResolution {
        entities: &operands,
        paths: EntitySelectionPathResolution {
            spatial_sketches: &spatial_sketches,
            spatial_sketch_entities: &spatial_entities,
            ..super::planar_resolution(&[], &placements, &curves, &[], &[]).paths
        },
        ..super::planar_resolution(&[], &placements, &curves, &[], &[])
    };
    let bound = with_scan(&archive, |scan| {
        bind_loft_and_revolve_sketch_selections(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &ProfileGeometryWork::new(),
            scan,
            &mut groups,
            &indexed_operand_headers(&headers),
            &resolution,
            (std::slice::from_ref(&scope), &mut revolutions),
        )
        .unwrap()
    });
    (revolutions[0].profile.is_some(), holds_unresolved(&bound))
}

#[test]
fn a_revolve_keeps_the_profile_of_a_spatial_sketch_or_reports_it() {
    assert_eq!(spatial_revolve(&[&[1, 2, 3]]), (true, false));
    assert!(spatial_revolve(&[]).1);
}

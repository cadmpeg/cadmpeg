// SPDX-License-Identifier: Apache-2.0
//! A region selection in a Sketch that holds splines beside it.

use super::super::region_members::{resolve, Reading};
use super::super::ScopedExtrudeProfileResolution;
use super::{placement, profile_region_member, stream_sketch_curve};
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profiles::{PlanarProfileRef, SketchProfileRegion};
use crate::design::sketch_curves::SketchCurveIndex;
use crate::design::sketches::{Sketch, SketchEntity, SketchGeometry};
use crate::record_ids::neutral_sketch_id;
use cadmpeg_f3d_native::records::topology::sketch_profile::{
    DesignSketchProfileOperand, DesignSketchProfileOperandDraft, DesignSketchProfileRegion,
    DesignSketchProfileRegionSelection,
};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::Point2;

/// The lines of a rectangle of 4 mm by 3 mm and the line that divides it into
/// two halves.
fn divided_rectangle() -> Vec<SketchGeometry> {
    let line = |ends: [(f64, f64); 2]| {
        let [start, end] = ends.map(|(u, v)| Point2::new(u, v));
        SketchGeometry::line(start, end).unwrap()
    };
    vec![
        line([(0.0, 0.0), (4.0, 0.0)]),
        line([(4.0, 0.0), (4.0, 3.0)]),
        line([(4.0, 3.0), (0.0, 3.0)]),
        line([(0.0, 3.0), (0.0, 0.0)]),
        line([(2.0, 0.0), (2.0, 3.0)]),
    ]
}

/// A cubic over the 100 mm about `at`, close to a parabola of the vertex `at`.
/// It is `apart` too low at its start and too high at its end, and by the cube
/// of the distance between them.
fn bend(at: (f64, f64), apart: f64) -> SketchGeometry {
    let height = 250.0;
    let poles = [
        (-50.0, height - apart),
        (-50.0 / 3.0, -height / 3.0 + apart),
        (50.0 / 3.0, -height / 3.0 - apart),
        (50.0, height + apart),
    ];
    let curve = PcurveNurbs::from_lanes(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        poles.map(|(u, v)| Point2::new(at.0 + u, at.1 + v)).to_vec(),
        None,
        false,
    )
    .unwrap();
    SketchGeometry::Curve(PlanarCurve::Nurbs(curve))
}

/// A selection of the one region that the four sides of the rectangle bound.
fn sides_selected() -> DesignSketchProfileOperand {
    let tag = |text: &str| {
        cadmpeg_f3d_native::records::references::DesignClassTag::try_from(text.to_owned()).unwrap()
    };
    DesignSketchProfileOperand::try_new(DesignSketchProfileOperandDraft {
        sketch_absent: false,
        text_record_index: None,
        selection_unread: false,
        scope_reference_ordinal: 0,
        record_index: 10,
        byte_offset: 0,
        class_tag: tag("300"),
        asset_id: cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(
            "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d".to_owned(),
        )
        .unwrap(),
        asset_id_offset: 32,
        entity_id: placement().entity_id,
        entity_reference_offset: 80,
        compact_tail_flags: None,
        region_selection: Some(DesignSketchProfileRegionSelection {
            atomic_regions: Vec::new(),
            record_index: 13,
            byte_offset: 0,
            class_tag: tag("303"),
            region_count_offset: 0,
            regions: vec![DesignSketchProfileRegion {
                member_count_offset: 0,
                region_ordinal: 0,
                hole: false,
                members: (1..5).map(profile_region_member).collect(),
            }],
            companion_class_tag: tag("304"),
            companion_byte_offset: 0,
        }),
        paired_class_tag: tag("301"),
        paired_byte_offset: 160,
    })
    .unwrap()
}

/// The curves, by their place in the Sketch, that bound each region of the
/// stated reading of the rectangle's sides in a Sketch that also holds `others`.
fn regions_beside(others: &[SketchGeometry]) -> Option<Vec<Vec<usize>>> {
    let sketch = Sketch {
        id: neutral_sketch_id(&placement()),
        name: None,
        visible: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles: Vec::new(),
        native_ref: None,
    };
    let curves = [divided_rectangle(), others.to_vec()].concat();
    let identities = (1u32..)
        .zip(&curves)
        .map(|(primary, _)| stream_sketch_curve(primary + 100, u64::from(primary), 0))
        .collect::<Vec<_>>();
    let index = SketchCurveIndex::new(&identities);
    let entities = curves
        .iter()
        .zip(&identities)
        .map(|(geometry, identity)| {
            let id = index.entity_id(&sketch.id, identity);
            SketchEntity::new(id, sketch.id.clone(), geometry.clone())
                .with_native_ref(Some(identity.id.clone()))
        })
        .collect::<Vec<_>>();
    let work = ProfileGeometryWork::new();
    let selected = crate::test_support::with_decode_context(|ctx| {
        let resolution = ScopedExtrudeProfileResolution {
            entities: &entities,
            spatial_entities: &[],
            histories: &[],
            linear_tolerance: 1.0e-7,
            angular_tolerance: 1.0e-9,
            profile_work: &work,
            ctx,
        };
        resolve(
            "stream",
            &sides_selected(),
            &sketch,
            &identities,
            &entities,
            resolution,
            Reading::STATED,
        )
    })
    .unwrap();
    work.finish_selection();
    assert!(work.losses().is_empty());
    let Some(PlanarProfileRef::SketchRegions { regions, .. }) = selected else {
        assert!(selected.is_none());
        return None;
    };
    let bounding = |region: &SketchProfileRegion| {
        let SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        } = region
        else {
            panic!("a trimmed region");
        };
        assert!(hole_boundaries.is_empty());
        let bounds = |place: &usize| {
            let id = entities[*place].id();
            outer_boundary.iter().any(|use_| use_.entity == *id)
        };
        (0..entities.len()).filter(bounds).collect::<Vec<_>>()
    };
    let mut regions = regions.iter().map(bounding).collect::<Vec<_>>();
    regions.sort();
    Some(regions)
}

/// The curves that bound each half of the rectangle.
const HALVES: [[usize; 4]; 2] = [[0, 1, 2, 4], [0, 2, 3, 4]];

#[test]
fn the_sides_of_a_divided_rectangle_select_both_halves_beside_a_spline() {
    assert_eq!(regions_beside(&[]).unwrap(), HALVES);
    assert_eq!(
        regions_beside(&[bend((200.0, 100.0), 0.0)]).unwrap(),
        HALVES
    );
    // The boxes of this spline and of the rectangle meet.
    assert_eq!(regions_beside(&[bend((2.0, -1.0), 0.0)]).unwrap(), HALVES);
}

/// The crossings of these two splines are not all found.
#[test]
fn distant_splines_without_an_arrangement_leave_both_halves_selected() {
    let splines = |at| [bend(at, 0.0), bend(at, 1.0e-5)];
    assert_eq!(regions_beside(&splines((200.0, 100.0))).unwrap(), HALVES);
    assert_eq!(regions_beside(&splines((2.0, -1.0))), None);
}

/// The first spline crosses the left half alone.
#[test]
fn a_spline_across_a_half_leaves_the_selection_unread() {
    assert_eq!(regions_beside(&[bend((-5.0, 0.0), 0.0)]), None);
    assert_eq!(regions_beside(&[bend((1.0, 1.0), 0.0)]), None);
}

#[test]
fn a_text_in_the_sketch_leaves_the_selection_unread() {
    let text = crate::test_support::sketch_text::neutral_text_record();
    let text = SketchGeometry::Text(Box::new(text));
    assert_eq!(regions_beside(&[text]), None);
}

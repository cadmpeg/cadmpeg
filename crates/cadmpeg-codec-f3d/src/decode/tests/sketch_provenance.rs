// SPDX-License-Identifier: Apache-2.0
//! The provenance of the sketches that the sketch read states.

use std::collections::BTreeMap;

use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::CadIr;

use crate::design::sketches::{
    Sketch, SketchConstraint, SketchConstraintDefinition, SketchEntity, SketchGeometry, Sketches,
    SpatialSketch,
};
use crate::test_support::sketch_relations::memberless_relation;
use cadmpeg_f3d_native::native::F3dNative;
use cadmpeg_f3d_native::records::sketch_geometry::{
    SketchCurveGeometry, SketchCurveIdentity, SketchPoint, SketchPointDraft,
};
use cadmpeg_f3d_native::records::sketch_placement::{
    DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
};

fn placement(record_index: u32) -> DesignSketchPlacement {
    let identity = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    DesignSketchPlacement {
        frame: DesignSketchFrame::new(
            600,
            DesignSketchFrameForm::ScopeExplicit(identity.try_into().unwrap()),
        )
        .unwrap(),
        id: format!("f3d:FusionAssetName[Active]/FusionDesignSegmentType1/BulkStream.dat:sketch-placement#{record_index}"),
        scope_record_index: Some(10),
        entity_id: format!("0_{record_index}").try_into().unwrap(),
        visibility: None,
        display_name: None,
        class_tag: "300".to_owned().try_into().unwrap(),
        record_index,
        paired_class_tag: "260".to_owned().try_into().unwrap(),
    }
}

fn point() -> SketchPoint {
    SketchPoint::try_from(SketchPointDraft {
        byte_offset: 30,
        ..crate::design::test_support::sketch_point_draft(
            "f3d:FusionAssetName[Active]/FusionDesignSegmentType1/BulkStream.dat:sketch-point#30"
                .to_owned(),
            30,
        )
    })
    .unwrap()
}

fn line_curve(
    record_index: u32,
    geometry_offset: u32,
    planar_z_noise: Option<[f64; 3]>,
    fixed: bool,
) -> SketchCurveIdentity {
    SketchCurveIdentity {
        id: format!("f3d:FusionAssetName[Active]/FusionDesignSegmentType1/BulkStream.dat:sketch-curve-identity#{record_index}"),
        record_index,
        owner_reference: None,
        geometry_group: None,
        class_tag: "375".to_owned().try_into().unwrap(),
        byte_offset: u64::from(record_index),
        geometry_offset,
        entity_genesis: None,
        primary_id: std::num::NonZeroU64::new(u64::from(record_index)).unwrap(),
        secondary_id: 0,
        geometry: Some(
            SketchCurveGeometry::line(
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(10.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0).unit().unwrap(),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        ),
        planar_z_noise,
        tail_marker: Some(0),
        construction: Some(false),
        fixed: Some(fixed),
    }
}

fn one_entity_sketches(native: &F3dNative, entity: &SketchEntityId, native_ref: &str) -> Sketches {
    let planar = crate::record_ids::neutral_sketch_id(&native.design_sketch_placements[0]);
    Sketches {
        planar: vec![Sketch {
            id: planar.clone(),
            name: None,
            visible: None,
            frame: crate::design::test_support::sketch_frame(),
            origin: None,
            profiles: Vec::new(),
            native_ref: None,
        }],
        entities: vec![SketchEntity::new(
            entity.clone(),
            planar,
            SketchGeometry::Curve(PlanarCurve::Point(FinitePoint2::ZERO)),
        )
        .with_native_ref(Some(native_ref.to_owned()))],
        ..Sketches::default()
    }
}

#[test]
fn the_sketch_read_decides_the_provenance_of_sketches() {
    let native = F3dNative {
        design_sketch_placements: vec![placement(20), placement(21)],
        sketch_points: vec![point()],
        sketch_relations: vec![memberless_relation(
            "f3d:FusionAssetName[Active]/FusionDesignSegmentType1/BulkStream.dat:sketch-relation#40",
            40,
            0,
        )],
        ..F3dNative::default()
    };
    let [planar, spatial] = &native.design_sketch_placements[..] else {
        panic!("two placements");
    };
    let planar = crate::record_ids::neutral_sketch_id(planar);
    let spatial = crate::record_ids::neutral_spatial_sketch_id(spatial);
    let entity = SketchEntityId::mint("f3d:model:sketch-entity#30").unwrap();
    let relation = &native.sketch_relations[0];
    let constraint =
        cadmpeg_f3d_native::ids::neutral_sketch_constraint_id(&relation.id, relation.record_index);
    let sketches = Sketches {
        planar: vec![Sketch {
            id: planar.clone(),
            name: None,
            visible: None,
            frame: crate::design::test_support::sketch_frame(),
            origin: None,
            profiles: Vec::new(),
            native_ref: None,
        }],
        entities: vec![SketchEntity::new(
            entity.clone(),
            planar.clone(),
            SketchGeometry::Curve(PlanarCurve::Point(FinitePoint2::ZERO)),
        )
        .with_native_ref(Some(native.sketch_points[0].id.clone()))],
        constraints: vec![SketchConstraint {
            id: constraint.clone(),
            sketch: planar.clone(),
            definition: SketchConstraintDefinition::Coincident {
                entities: vec![entity.clone()],
            },
            driving: None,
            native_ref: Some(relation.id.clone()),
        }],
        spatial: vec![SpatialSketch {
            id: spatial.clone(),
            name: None,
            visible: None,
            profiles: Vec::new(),
            native_ref: None,
        }],
        ..Sketches::default()
    };
    let ids = [
        planar.as_str(),
        spatial.as_str(),
        entity.as_str(),
        constraint.as_str(),
    ];
    let archive = crate::test_support::zip_fixture::synthetic_f3d(true);
    let tags = |sketches: &Sketches| {
        let provenance = crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            crate::decode::populate_annotations(&CadIr::empty(), sketches, scan, &native, None, &[])
        })
        .unwrap()
        .provenance;
        for note in provenance.values() {
            assert_eq!(
                note.stream(),
                "f3d:FusionAssetName[Active]/FusionDesignSegmentType1/BulkStream.dat"
            );
            assert_eq!(note.offset, None);
        }
        ids.iter()
            .filter_map(|id| Some(((*id).to_owned(), provenance.get(*id)?.tag.clone()?)))
            .collect::<BTreeMap<_, _>>()
    };
    assert_eq!(
        tags(&sketches),
        ids.into_iter()
            .map(str::to_owned)
            .zip(
                [
                    "sketch",
                    "spatial_sketch",
                    "sketch_entity",
                    "sketch_constraint"
                ]
                .map(str::to_owned)
            )
            .collect::<BTreeMap<_, _>>()
    );
    assert!(tags(&Sketches::default()).is_empty());
}

#[test]
fn derived_only_annotations_keep_planar_z_noise_endpoint_marks() {
    let native = F3dNative {
        design_sketch_placements: vec![placement(20)],
        sketch_curve_identities: vec![line_curve(51, 134, Some([0.0, 0.0, 1.0e-9]), false)],
        ..F3dNative::default()
    };
    let curve = &native.sketch_curve_identities[0];
    let entity = SketchEntityId::mint("f3d:model:sketch-entity#51").unwrap();
    let sketches = one_entity_sketches(&native, &entity, &curve.id);
    let archive = crate::test_support::zip_fixture::synthetic_f3d(true);
    let (full, derived_only) = crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        let full = crate::decode::populate_annotations(
            &CadIr::empty(),
            &sketches,
            scan,
            &native,
            None,
            &[],
        )
        .unwrap();
        let derived_only = crate::decode::derived_only_annotations(
            &CadIr::empty(),
            &sketches,
            scan,
            &native,
            None,
        )
        .unwrap();
        (full, derived_only)
    });
    assert_eq!(derived_only.exactness(), full.exactness());
    let key = cadmpeg_ir::annotations::AnnotationKey::from(&entity);
    let note = derived_only
        .exactness()
        .get(&key)
        .expect("planar z-noise entity should keep an exactness note");
    for field in ["geometry.start", "geometry.end"] {
        assert_eq!(
            note.fields().get(field),
            Some(&cadmpeg_ir::Exactness::Derived),
            "missing derived mark for {field}: {:?}",
            derived_only.exactness()
        );
    }
}

#[test]
fn a_translation_in_a_325_byte_placement_frame_charges_its_assumed_unit() {
    let matrix = |x: f64| {
        [
            [1.0, 0.0, 0.0, x],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ]
        .try_into()
        .unwrap()
    };
    let entity = SketchEntityId::mint("f3d:model:sketch-entity#30").unwrap();
    for (form, projected, expected) in [
        (DesignSketchFrameForm::ScopeLegacy325(matrix(2.5)), true, 1),
        (DesignSketchFrameForm::ScopeLegacy325(matrix(2.5)), false, 0),
        (DesignSketchFrameForm::ScopeLegacy325(matrix(0.0)), true, 0),
        (DesignSketchFrameForm::ScopeLegacy305(matrix(2.5)), true, 0),
        (DesignSketchFrameForm::ScopeExplicit(matrix(2.5)), true, 0),
    ] {
        let native = F3dNative {
            design_sketch_placements: vec![DesignSketchPlacement {
                frame: DesignSketchFrame::new(600, form).unwrap(),
                ..placement(20)
            }],
            sketch_points: vec![point()],
            ..F3dNative::default()
        };
        let mut sketches = one_entity_sketches(&native, &entity, &native.sketch_points[0].id);
        sketches.planar[0].native_ref =
            projected.then(|| native.design_sketch_placements[0].id.clone());
        let mut report =
            cadmpeg_ir::codec::DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
                cadmpeg_core::decode::DecodeDepth::Design,
                true,
            ));
        crate::decode::report_design_projection_gaps(&mut report, &native, &sketches).unwrap();
        let code = crate::loss::F3dLossCode::SketchPlacementUnitAssumed.kind();
        let charged = report
            .losses
            .iter()
            .filter(|loss| loss.code == code)
            .count();
        assert_eq!(charged, expected);
    }
}

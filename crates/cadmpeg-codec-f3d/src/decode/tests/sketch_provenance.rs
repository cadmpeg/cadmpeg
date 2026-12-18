// SPDX-License-Identifier: Apache-2.0
//! The provenance of the sketches that the sketch read states.

use std::collections::BTreeMap;

use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::units::FinitePoint2;
use cadmpeg_ir::CadIr;

use crate::design::sketches::{
    Sketch, SketchConstraint, SketchConstraintDefinition, SketchEntity, SketchGeometry, Sketches,
    SpatialSketch,
};
use crate::native::F3dNative;
use crate::records::identity::ReferenceRun;
use crate::records::sketch_geometry::{
    SketchPoint, SketchPointClosure, SketchPointCompanion, SketchPointDraft, SketchPointRecordForm,
};
use crate::records::sketch_placement::{
    DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
};
use crate::records::sketch_relations::{
    SketchRelation, SketchRelationDefinition, SketchRelationDraft,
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
        id: "f3d:FusionAssetName[Active]/FusionDesignSegmentType1/BulkStream.dat:sketch-point#30"
            .to_owned(),
        record_index: 30,
        owner_reference: None,
        geometry_group: None,
        class_tag: "256".to_owned().try_into().unwrap(),
        byte_offset: 30,
        coordinate_offset: 141,
        companion: SketchPointCompanion {
            incident_curves: Vec::new(),
        },
        record_form: SketchPointRecordForm::version11(
            30,
            SketchPointClosure::Selector0State0,
            Some(2),
            0.0,
        ),
        paired_reference: 0,
        coordinates: Point2::new(0.0, 0.0),
    })
    .unwrap()
}

fn relation() -> SketchRelation {
    SketchRelation::try_new(SketchRelationDraft {
        id:
            "f3d:FusionAssetName[Active]/FusionDesignSegmentType1/BulkStream.dat:sketch-relation#40"
                .to_owned(),
        record_index: 40,
        class_tag: "300".to_owned().try_into().unwrap(),
        byte_offset: 0,
        state_offset: 0,
        owner_reference: 1,
        owner_entity_id: None,
        auxiliary_references: ReferenceRun::located(Vec::new()),
        rectangular_counted_reference_count: None,
        members: Vec::new().try_into().unwrap(),
        owner_reference_offset: 0,
        definition: SketchRelationDefinition::new(0, None).unwrap(),
        entity_genesis: None,
        return_members: Vec::new().try_into().unwrap(),
        raw_bytes: vec![0; 24],
    })
    .unwrap()
}

/// The Fixed relation that a fixed point states has the provenance of the
/// point record.
#[test]
fn a_fixed_point_relation_has_the_provenance_of_its_point() {
    let native = F3dNative {
        design_sketch_placements: vec![placement(20)],
        sketch_points: vec![point()],
        ..F3dNative::default()
    };
    let planar = crate::record_ids::neutral_sketch_id(&native.design_sketch_placements[0]);
    let point = &native.sketch_points[0];
    let entity = SketchEntityId::mint("f3d:model:sketch-entity#30").unwrap();
    let constraint = crate::ids::neutral_sketch_constraint_id(&point.id, point.record_index);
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
        .with_native_ref(Some(point.id.clone()))],
        constraints: vec![SketchConstraint {
            id: constraint.clone(),
            sketch: planar,
            definition: SketchConstraintDefinition::Fixed {
                entity: entity.clone(),
            },
            driving: None,
            native_ref: Some(point.id.clone()),
        }],
        ..Sketches::default()
    };
    let archive = crate::test_support::zip_fixture::synthetic_f3d(true);
    let provenance = crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        crate::decode::populate_annotations(&CadIr::empty(), &sketches, scan, &native, None, &[])
    })
    .unwrap()
    .provenance;
    for (id, tag) in [
        (entity.as_str(), "sketch_entity"),
        (constraint.as_str(), "sketch_constraint"),
    ] {
        assert_eq!(
            provenance.get(id).and_then(|note| note.tag.as_deref()),
            Some(tag),
            "{id}"
        );
    }
}

/// The sketches, entities, and constraints that the read states have the
/// provenance of their records. A document whose read states none has none.
#[test]
fn the_sketch_read_decides_the_provenance_of_sketches() {
    let native = F3dNative {
        design_sketch_placements: vec![placement(20), placement(21)],
        sketch_points: vec![point()],
        sketch_relations: vec![relation()],
        ..F3dNative::default()
    };
    let [planar, spatial] = &native.design_sketch_placements[..] else {
        panic!("two placements");
    };
    let planar = crate::record_ids::neutral_sketch_id(planar);
    let spatial = crate::record_ids::neutral_spatial_sketch_id(spatial);
    let entity = SketchEntityId::mint("f3d:model:sketch-entity#30").unwrap();
    let relation = &native.sketch_relations[0];
    let constraint = crate::ids::neutral_sketch_constraint_id(&relation.id, relation.record_index);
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

/// The Fixed relation that a fixed line states has the provenance of the
/// curve record.
#[test]
fn a_fixed_line_relation_has_the_provenance_of_its_curve() {
    use cadmpeg_ir::math::{Point3, Vector3};

    use crate::records::sketch_geometry::{SketchCurveGeometry, SketchCurveIdentity};

    let curve = SketchCurveIdentity {
        id: "f3d:FusionAssetName[Active]/FusionDesignSegmentType1/BulkStream.dat:sketch-curve-identity#50"
            .to_owned(),
        record_index: 50,
        owner_reference: None,
        geometry_group: None,
        class_tag: "375".to_owned().try_into().unwrap(),
        byte_offset: 50,
        geometry_offset: 133,
        entity_genesis: None,
        primary_id: std::num::NonZeroU64::new(50).unwrap(),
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
        planar_z_noise: None,
        tail_marker: Some(0),
        construction: Some(false),
        fixed: Some(true),
    };
    let native = F3dNative {
        design_sketch_placements: vec![placement(20)],
        sketch_curve_identities: vec![curve],
        ..F3dNative::default()
    };
    let planar = crate::record_ids::neutral_sketch_id(&native.design_sketch_placements[0]);
    let curve = &native.sketch_curve_identities[0];
    let entity = SketchEntityId::mint("f3d:model:sketch-entity#50").unwrap();
    let constraint = crate::ids::neutral_sketch_constraint_id(&curve.id, curve.record_index);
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
        .with_native_ref(Some(curve.id.clone()))],
        constraints: vec![SketchConstraint {
            id: constraint.clone(),
            sketch: planar,
            definition: SketchConstraintDefinition::Fixed {
                entity: entity.clone(),
            },
            driving: None,
            native_ref: Some(curve.id.clone()),
        }],
        ..Sketches::default()
    };
    let archive = crate::test_support::zip_fixture::synthetic_f3d(true);
    let provenance = crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        crate::decode::populate_annotations(&CadIr::empty(), &sketches, scan, &native, None, &[])
    })
    .unwrap()
    .provenance;
    for (id, tag) in [
        (entity.as_str(), "sketch_entity"),
        (constraint.as_str(), "sketch_constraint"),
    ] {
        assert_eq!(
            provenance.get(id).and_then(|note| note.tag.as_deref()),
            Some(tag),
            "{id}"
        );
    }
}

/// Omitting native arenas still preserves the derived exactness marks for
/// planar sketch lines whose admitted z-noise is read as zero.
#[test]
fn derived_only_annotations_keep_planar_z_noise_endpoint_marks() {
    use cadmpeg_ir::math::{Point3, Vector3};

    use crate::records::sketch_geometry::{SketchCurveGeometry, SketchCurveIdentity};

    let curve = SketchCurveIdentity {
        id: "f3d:FusionAssetName[Active]/FusionDesignSegmentType1/BulkStream.dat:sketch-curve-identity#51"
            .to_owned(),
        record_index: 51,
        owner_reference: None,
        geometry_group: None,
        class_tag: "375".to_owned().try_into().unwrap(),
        byte_offset: 51,
        geometry_offset: 134,
        entity_genesis: None,
        primary_id: std::num::NonZeroU64::new(51).unwrap(),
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
        planar_z_noise: Some([0.0, 0.0, 1.0e-9]),
        tail_marker: Some(0),
        construction: Some(false),
        fixed: Some(false),
    };
    let native = F3dNative {
        design_sketch_placements: vec![placement(20)],
        sketch_curve_identities: vec![curve],
        ..F3dNative::default()
    };
    let planar = crate::record_ids::neutral_sketch_id(&native.design_sketch_placements[0]);
    let curve = &native.sketch_curve_identities[0];
    let entity = SketchEntityId::mint("f3d:model:sketch-entity#51").unwrap();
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
            planar,
            SketchGeometry::Curve(PlanarCurve::Point(FinitePoint2::ZERO)),
        )
        .with_native_ref(Some(curve.id.clone()))],
        ..Sketches::default()
    };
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

// SPDX-License-Identifier: Apache-2.0

use crate::decode::feature_history::axes::section_profile_ref;
use crate::decode::holes::placement::CapOutline;
use crate::decode::holes::placement::{
    cylinder_from_single_cap_outline, hole_cylinder_from_cap_outlines, hole_extent_and_direction,
    hole_placement,
};
use crate::decode::holes::sweep::{
    circular_sweep_cylinder_from_cap_outlines, circular_sweep_feature_definition,
    CircularSweepGeometry,
};
use crate::decode::section::relation::{SectionLocus, SectionRelationKind};
use crate::decode::section::test_support::{carriers, entity, forward, section};
use crate::decode::section::{SectionGeometry, SectionUse};
use crate::decode::sketch_transfer::skamp_constraints::sketch_constraint_loci_compatible;
use crate::decode::sweep::circular::circular_section_profile_from_cylinder;
use crate::decode::sweep::profiles::connected_sketch_profile_vertices;
use cadmpeg_ir::features::extents::{ExtrudeExtent, ExtrudeSide, LinearTermination};
use cadmpeg_ir::features::operation_settings::BooleanOp;
use cadmpeg_ir::features::profiles::{PlanarProfileRef, ProfileRef};
use cadmpeg_ir::features::{
    FeatureDefinition as IrFeatureDefinition, FeatureOperation as IrFeatureOperation,
};
use cadmpeg_ir::geometry::analytic::CylinderSurface;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::sketches::{SketchEntityId, SketchId};
use std::collections::BTreeMap;

#[test]
fn circular_sweep_projects_profile_direction_and_extent() {
    let rows = [12, 13].map(|id| super::surface_row(id, 6, crate::surface::SurfaceKind::Cylinder));
    let sweep = CircularSweepGeometry {
        cylinder_rows: rows.iter().collect(),
        section_definition_id: None,
        direction: [0.0, 0.0, -1.0],
        extent: ExtrudeExtent::OneSided {
            side: ExtrudeSide {
                termination: LinearTermination::Blind {
                    length: cadmpeg_ir::scalar::NonZeroLength::new(6.5)
                        .expect("nonzero length fixture"),
                },
                draft: None,
            },
        },
        geometry: CylinderSurface::try_new(
            Point3::new(2.0, 3.0, 4.0),
            Vector3::new(0.0, 0.0, -1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.5,
        )
        .expect("valid cylinder fixture"),
    };

    assert_eq!(
        circular_sweep_feature_definition(
            ProfileRef::Planar(PlanarProfileRef::Sketch(
                SketchId::mint("creo:model:sketch#917".to_string()).expect("valid test fixture")
            )),
            &sweep,
            BooleanOp::Join,
            Some(true),
        ),
        IrFeatureDefinition::Operation(IrFeatureOperation::Extrude {
            profile: ProfileRef::Planar(PlanarProfileRef::Sketch(
                SketchId::mint("creo:model:sketch#917".to_string()).expect("valid test fixture")
            )),
            direction: cadmpeg_ir::features::extents::ExtrudeDirection::Explicit {
                vector: cadmpeg_ir::features::geometry::FeatureDirection3::new(Vector3::new(
                    0.0, 0.0, -1.0
                ))
                .expect("valid direction fixture"),
                source: None,
            },
            extent: ExtrudeExtent::OneSided {
                side: ExtrudeSide {
                    termination: LinearTermination::Blind {
                        length: cadmpeg_ir::scalar::NonZeroLength::new(6.5)
                            .expect("nonzero length fixture"),
                    },
                    draft: None,
                },
            },
            op: BooleanOp::Join,
            start: cadmpeg_ir::features::extents::ExtrudeStart::ProfilePlane {},
            solid: Some(true),
            face_maker: None,
            inner_wire_taper: None,
            length_along_profile_normal: None,
            allow_multi_profile_faces: None,
        })
    );
}

#[test]
fn circular_sweep_cylinder_recovers_its_section_profile() {
    let transform = crate::placement::FeatureSectionTransform::new(
        917,
        Some(40),
        [1.0, 2.0, 3.0],
        [0.0, 0.0, -1.0],
        [1.0, 0.0, 0.0],
        20,
    )
    .expect("valid section frame");
    let cylinder = CylinderSurface::try_new(
        Point3::new(5.0, -14.0, 1.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
        4.5,
    )
    .expect("valid cylinder fixture");

    assert_eq!(
        circular_section_profile_from_cylinder(&transform, &cylinder),
        Some(([2.0, 4.0], 4.5))
    );
    let off_axis = CylinderSurface::try_new(
        Point3::new(5.0, -14.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        4.5,
    )
    .expect("valid cylinder fixture");
    assert_eq!(
        circular_section_profile_from_cylinder(&transform, &off_axis),
        None
    );
}

#[test]
fn typed_center_locus_requires_a_circular_geometry_family() {
    let entity = SketchEntityId::mint("creo:test:entity#1").expect("valid test fixture");
    let definition = SectionRelationKind::CoincidentLoci {
        loci: [
            SectionLocus::Center(entity.clone()),
            SectionLocus::Center(entity.clone()),
        ],
    };
    let unresolved = BTreeMap::from([(
        entity.clone(),
        SectionGeometry::Native {
            native_kind: cadmpeg_core::text::NonBlankString::new("solver_only_section_entity")
                .expect("nonempty source identity"),
        },
    )]);
    assert!(!sketch_constraint_loci_compatible(&definition, &unresolved));

    let native_arc = BTreeMap::from([(
        entity.clone(),
        SectionGeometry::Native {
            native_kind: cadmpeg_core::text::NonBlankString::new("arc")
                .expect("nonempty source identity"),
        },
    )]);
    assert!(sketch_constraint_loci_compatible(&definition, &native_arc));

    let native_line = BTreeMap::from([(
        entity.clone(),
        SectionGeometry::Native {
            native_kind: cadmpeg_core::text::NonBlankString::new("line")
                .expect("nonempty source identity"),
        },
    )]);
    assert!(!sketch_constraint_loci_compatible(
        &definition,
        &native_line
    ));

    let resolved = BTreeMap::from([(
        entity,
        SectionGeometry::circle(
            Point2::new(0.0, 0.0),
            Length::new(1.0).expect("finite length fixture"),
        )
        .expect("valid test fixture"),
    )]);
    assert!(sketch_constraint_loci_compatible(&definition, &resolved));
}

#[test]
fn section_profile_prefers_a_resolved_sketch_chain() {
    let id = SketchId::mint("creo:model:sketch#offset:40".to_string()).expect("valid test fixture");
    let without_profile = carriers(section(&id, Vec::new(), Vec::new()));
    assert_eq!(
        section_profile_ref(
            &without_profile,
            "creo:featdefs:sketch#offset:40".to_string()
        ),
        ProfileRef::Planar(PlanarProfileRef::Native(
            "creo:featdefs:sketch#offset:40".to_string()
        ))
    );

    let entity = SketchEntityId::mint("creo:featdefs:sketch_entity#offset:40:4".to_string())
        .expect("valid test fixture");
    let with_profile = carriers(section(&id, Vec::new(), vec![vec![forward(&entity)]]));
    assert_eq!(
        section_profile_ref(&with_profile, "creo:featdefs:sketch#offset:40".to_string()),
        ProfileRef::Planar(PlanarProfileRef::Sketch(id))
    );
    assert_eq!(
        section_profile_ref(&with_profile, "creo:featdefs:sketch#918".to_string()),
        ProfileRef::Planar(PlanarProfileRef::Native(
            "creo:featdefs:sketch#918".to_string()
        ))
    );
}

#[test]
fn section_profile_lookup_resolves_the_feature_sketch() {
    let id = SketchId::mint("creo:model:sketch#40").expect("sketch ID");
    let entity = SketchEntityId::mint("creo:featdefs:sketch_entity#40:1").expect("entity ID");
    let carriers = carriers(section(&id, Vec::new(), vec![vec![forward(&entity)]]));
    assert_eq!(
        section_profile_ref(&carriers, "creo:featdefs:sketch#40".to_owned()),
        ProfileRef::Planar(PlanarProfileRef::Sketch(id))
    );
}

#[test]
fn connected_profile_vertices_include_open_chain_terminals() {
    let sketch_id =
        SketchId::mint("creo:model:sketch#917".to_string()).expect("valid test fixture");
    let entity_id = |external_id| {
        SketchEntityId::mint(format!("creo:featdefs:sketch_entity#917:{external_id}"))
            .expect("valid test fixture")
    };
    let line = |start: [f64; 2], end: [f64; 2]| {
        SectionGeometry::line(Point2::new(start[0], start[1]), Point2::new(end[0], end[1]))
            .expect("valid test fixture")
    };
    let vertices = |second: SectionGeometry| {
        let carriers = carriers(section(
            &sketch_id,
            vec![
                entity(&entity_id(1), line([0.0, 0.0], [1.0, 0.0])),
                entity(&entity_id(2), second),
            ],
            vec![vec![
                forward(&entity_id(1)),
                SectionUse {
                    entity: entity_id(2),
                    reversed: true,
                },
            ]],
        ));
        crate::decode::with_service_context(|ctx| {
            connected_sketch_profile_vertices(ctx, &carriers, &sketch_id)
                .map(std::iter::Iterator::collect::<Vec<_>>)
        })
        .expect("find the connected sketch profile vertices")
    };

    assert_eq!(
        vertices(line([1.0, 1.0], [1.0, 0.0])),
        vec![(0, vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]])]
    );
    assert_eq!(
        vertices(line([0.0, 0.0], [1.0, 0.0])),
        vec![(0, vec![[0.0, 0.0], [1.0, 0.0]])]
    );
    assert!(vertices(line([0.0, 0.0], [2.0, 0.0])).is_empty());
}

#[test]
fn ordered_hole_cap_planes_define_blind_direction_and_depth() {
    assert_eq!(
        hole_extent_and_direction([
            ([2.0, -21.0, -0.75], [1.0, 0.0, 0.0]),
            ([5.0, -22.5, 0.75], [-1.0, 0.0, 0.0]),
        ]),
        Some((
            [1.0, 0.0, 0.0],
            LinearTermination::Blind {
                length: cadmpeg_ir::scalar::NonZeroLength::new(3.0)
                    .expect("nonzero length fixture"),
            },
        ))
    );
    assert_eq!(
        hole_extent_and_direction([
            ([0.0, 0.5, 0.0], [0.0, 1.0, 0.0]),
            ([0.0, -0.5, 0.0], [0.0, 1.0, 0.0]),
        ]),
        Some((
            [-0.0, -1.0, -0.0],
            LinearTermination::Blind {
                length: cadmpeg_ir::scalar::NonZeroLength::new(1.0)
                    .expect("nonzero length fixture"),
            },
        ))
    );
    assert_eq!(
        hole_extent_and_direction([
            ([0.0; 3], [1.0, 0.0, 0.0]),
            ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ]),
        None
    );

    assert_eq!(
        hole_placement([
            (902, [0.0, 0.0, 0.85], [0.0, 0.0, 1.0]),
            (905, [0.0, 0.0, 7.35], [0.0, 0.0, -1.0]),
        ]),
        Some((
            902,
            [0.0, 0.0, 1.0],
            LinearTermination::Blind {
                length: cadmpeg_ir::scalar::NonZeroLength::new(6.5)
                    .expect("nonzero length fixture"),
            },
        ))
    );
    assert_eq!(
        hole_placement([
            (902, [0.0; 3], [0.0, 0.0, 1.0]),
            (905, [0.0, 0.0, 1.0], [0.0, 0.0, -1.0]),
            (908, [0.0, 0.0, 2.0], [0.0, 0.0, -1.0]),
        ]),
        None
    );
    assert!(matches!(
        hole_cylinder_from_cap_outlines([
            CapOutline { surface_id: 902, origin: [0.0, 0.0, 0.85], normal: [0.0, 0.0, 1.0], corners: [[-1.5, 17.5, 0.85], [1.5, 20.5, 0.85]] },
            CapOutline { surface_id: 905, origin: [0.0, 0.0, 7.35], normal: [0.0, 0.0, -1.0], corners: [[-1.5, 17.5, 7.35], [1.5, 20.5, 7.35]] },
        ]),
        Some(cylinder)
            if *cylinder.origin() == Point3::new(0.0, 19.0, 0.85)
                && *cylinder.frame().axis().as_raw() == Vector3::new(0.0, 0.0, 1.0)
                && cylinder.radius().get() == 1.5
    ));
    assert!(hole_cylinder_from_cap_outlines([
        CapOutline {
            surface_id: 902,
            origin: [0.0, 0.0, 0.0],
            normal: [0.0, 0.0, 1.0],
            corners: [[-1.0, -2.0, 0.0], [1.0, 2.0, 0.0]]
        },
        CapOutline {
            surface_id: 905,
            origin: [0.0, 0.0, 1.0],
            normal: [0.0, 0.0, -1.0],
            corners: [[-1.0, -2.0, 1.0], [1.0, 2.0, 1.0]]
        },
    ])
    .is_none());
    assert!(matches!(
        circular_sweep_cylinder_from_cap_outlines([
            (828, [0.0, 4.0, 0.0], [0.0, 1.0, 0.0]),
            (831, [0.0, -4.0, 0.0], [0.0, 1.0, 0.0]),
        ], [
            CapOutline { surface_id: 828, origin: [0.0, 4.0, 0.0], normal: [0.0, 1.0, 0.0], corners: [[-13.25, 4.0, -0.75], [-11.75, 4.0, 0.75]] },
        ]),
        Some(cylinder)
            if *cylinder.origin() == Point3::new(-12.5, 4.0, 0.0)
                && *cylinder.frame().axis().as_raw() == Vector3::new(0.0, -1.0, 0.0)
                && cylinder.radius().get() == 0.75
    ));
    assert!(matches!(
        cylinder_from_single_cap_outline(
            CapOutline {
                surface_id: 46,
                origin: [0.0, 16.0, 0.0],
                normal: [0.0, 1.0, 0.0],
                corners: [[-4.45, 16.0, -4.45], [4.45, 16.0, 4.45]]
            }
        ),
        Some(cylinder)
            if *cylinder.origin() == Point3::new(0.0, 16.0, 0.0)
                && *cylinder.frame().axis().as_raw() == Vector3::new(0.0, 1.0, 0.0)
                && cylinder.radius().get() == 4.45
    ));
}

// SPDX-License-Identifier: Apache-2.0

use super::{
    chamfer_setback, hole_face_selection, schema_operation, thicken_operation,
    unbounded_feature_plane_operation,
};
use crate::decode::operation::{Operand, Operation, PlaneFrame, Thicken};
use crate::feature::schema::SchemaClass;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::{FaceId, ShellId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{Face, FaceLoops, Sense};

fn resolved_hole_face() -> Face {
    Face {
        id: FaceId::mint("creo:visibgeom:face#11").expect("identity grammar"),
        shell: ShellId::mint("creo:test:shell#1").expect("identity grammar"),
        surface: SurfaceId::mint("creo:visibgeom:surface#11").expect("identity grammar"),
        sense: Sense::Forward,
        loops: FaceLoops::unspecified(Vec::new()),
        name: None,
        color: None,
        tolerance: None,
    }
}

#[test]
fn hole_resolved_face_keeps_its_native_reference() {
    let scan = crate::test_support::empty_container_scan();
    let mut ir = CadIr::empty();
    ir.geometry.faces.push(resolved_hole_face());
    let selection = hole_face_selection(
        &scan,
        &ir,
        9,
        11,
        &std::collections::BTreeMap::new(),
        &std::collections::BTreeSet::new(),
    )
    .expect("resolved hole face");
    assert!(
        matches!(selection, Operand::Current { entities: faces, native }
        if faces == vec![resolved_hole_face().id]
            && native == "creo:visibgeom:surface#11")
    );
}

#[test]
fn hole_generated_face_keeps_its_native_reference() {
    let scan = thicken_scan();
    let result_surface_ids = std::collections::BTreeMap::from([(3, vec![11])]);
    let available_features =
        std::collections::BTreeSet::from([cadmpeg_ir::design::ids::FeatureId::mint(
            "creo:model:feature#3",
        )
        .expect("identity grammar")]);
    let selection = hole_face_selection(
        &scan,
        &CadIr::empty(),
        9,
        11,
        &result_surface_ids,
        &available_features,
    )
    .expect("generated hole face");
    assert!(matches!(selection, Operand::Generated { native, .. }
        if native == "creo:visibgeom:surface#11"));
}

fn thicken_scan() -> crate::container::ContainerScan<'static> {
    let entry =
        |entity_id, class_id, related_entity_id| crate::feature::entity::FeatureEntityTableEntry {
            payload: crate::feature::entity::entry_payload(
                class_id,
                None,
                related_entity_id,
                related_entity_id.map(|_| 0),
            ),
            entity_id,
            prefixed: true,
            offset: usize::try_from(entity_id).expect("fixture index fits usize"),
            end_offset: usize::try_from(entity_id).expect("fixture index fits usize"),
        };
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.entity_tables.push(
        crate::feature::entity::FeatureEntityTable::new(
            17,
            80,
            vec![entry(101, 214, Some(11)), entry(201, 210, Some(101))],
            &std::collections::BTreeSet::new(),
            0,
        )
        .with_surface_ids([201]),
    );
    scan.features.entity_tables.push(
        crate::feature::entity::FeatureEntityTable::new(
            3,
            67,
            vec![entry(11, 0, None)],
            &std::collections::BTreeSet::new(),
            0,
        )
        .with_surface_ids([11]),
    );
    let row = |id, feature_id| crate::surface::SurfaceRow {
        id,
        kind: crate::surface::SurfaceKind::Plane,
        feature_id,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: usize::try_from(id).expect("fixture index fits usize"),
    };
    scan.surfaces.rows = vec![row(11, 3), row(201, 17)];
    scan
}

#[test]
fn thicken_fixture_generates_a_face() {
    let scan = thicken_scan();
    let definition = thicken_operation(&scan, &CadIr::empty(), 17).expect("generated thicken face");
    assert!(matches!(
        definition,
        Operation::Thicken(Thicken {
            faces: Operand::Generated { .. },
            ..
        })
    ));
}

#[test]
fn datum_feature_rejects_conflicting_local_and_transferred_plane_carriers() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces.rows.push(crate::surface::SurfaceRow {
        id: 6,
        kind: crate::surface::SurfaceKind::Plane,
        feature_id: 5,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code01,
        next_surface: 0,
        offset: 0,
    });
    scan.planes
        .positional_frames
        .push(crate::surface::OutlinePlane {
            surface_id: 6,
            origin: [0.0, 1.0, 0.0],
            normal: cadmpeg_ir::units::UnitVector3::Y_AXIS,
            u_axis: cadmpeg_ir::units::UnitVector3::Z_AXIS,
            offset: 1,
        });
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(Surface {
        id: SurfaceId::mint("creo:visibgeom:surface#6".to_string()).expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 1.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .expect("valid PlaneSurface fixture"),
        )),
        source_object: None,
    });
    assert!(matches!(
        crate::decode::with_service_context(|ctx| schema_operation(
            ctx,
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            5,
            Some(SchemaClass::DatumPlane),
            "Datum Plane"
        ))
        .expect("valid test fixture"),
        Operation::DatumPlane(Some(_))
    ));

    match &mut ir.geometry.surfaces[0].geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)) => {
            let origin = plane_surface.origin();
            let normal = plane_surface.frame().axis().as_raw();
            let u_axis = plane_surface.frame().reference().as_raw();
            let mut origin = *origin;
            origin.y = 2.0;
            *plane_surface =
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(origin, *normal, *u_axis)
                    .expect("valid PlaneSurface fixture");
        }
        _ => panic!("transferred datum plane"),
    }
    assert_eq!(
        crate::decode::with_service_context(|ctx| schema_operation(
            ctx,
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            5,
            Some(SchemaClass::DatumPlane),
            "Datum Plane"
        ))
        .expect("valid test fixture"),
        Operation::DatumPlane(None)
    );
}

fn unbounded_plane_scan() -> crate::container::ContainerScan<'static> {
    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces.rows.push(crate::surface::SurfaceRow {
        id: 6,
        kind: crate::surface::SurfaceKind::Plane,
        feature_id: 5,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code01,
        next_surface: 0,
        offset: 0,
    });
    scan
}

fn plane_surface(origin_y: f64) -> Surface {
    Surface {
        id: SurfaceId::mint("creo:visibgeom:surface#6".to_string()).expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, origin_y, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .expect("valid PlaneSurface fixture"),
        )),
        source_object: None,
    }
}

fn placed_plane() -> crate::surface::OutlinePlane {
    crate::surface::OutlinePlane {
        surface_id: 6,
        origin: [0.0, 1.0, 0.0],
        normal: cadmpeg_ir::units::UnitVector3::Y_AXIS,
        u_axis: cadmpeg_ir::units::UnitVector3::Z_AXIS,
        offset: 1,
    }
}

#[test]
fn unbounded_plane_uses_its_placed_carrier_without_model_surface() {
    let mut scan = unbounded_plane_scan();
    scan.planes.positional_frames.push(placed_plane());

    assert_eq!(
        unbounded_feature_plane_operation(
            &scan,
            &CadIr::empty(),
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            5
        )
        .expect("unbounded plane admitted"),
        Some(Operation::DatumPlane(PlaneFrame::new(
            Point3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0)
        )))
    );
}

#[test]
fn unbounded_plane_uses_its_model_carrier_without_placed_surface() {
    let scan = unbounded_plane_scan();
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(plane_surface(1.0));

    assert_eq!(
        unbounded_feature_plane_operation(
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            5
        )
        .expect("unbounded plane admitted"),
        Some(Operation::DatumPlane(PlaneFrame::new(
            Point3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0)
        )))
    );
}

#[test]
fn unbounded_plane_rejects_conflicting_carriers() {
    let mut scan = unbounded_plane_scan();
    scan.planes.positional_frames.push(placed_plane());
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(plane_surface(2.0));

    assert!(unbounded_feature_plane_operation(
        &scan,
        &ir,
        &crate::decode::source_carriers::SourceUnitCarriers::default(),
        5
    )
    .expect("unbounded plane admitted")
    .is_none());
    assert!(matches!(
        crate::decode::with_service_context(|ctx| schema_operation(
            ctx,
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            5,
            None,
            "Unbounded Plane"
        ))
        .expect("valid test fixture"),
        Operation::Native { .. }
    ));
}

fn section_datum_scan() -> crate::container::ContainerScan<'static> {
    use crate::feature::definitions::{
        DefinitionIdentity, FeatureDefinition, FeatureSection3d, FeatureSectionOrientation,
        ReferencePlanes,
    };
    use crate::feature::operations::{
        FeatureOperation, FeatureRecipe, OperationKind, OperationName, RecipeResolution,
    };
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.definitions.push(FeatureDefinition {
        identity: DefinitionIdentity::Parsed {
            schema_id: std::num::NonZeroU32::new(917),
            owner_feature_id: Some(70),
        },
        body: Vec::new(),
        parameter_frames: Vec::new(),
        outlines: Vec::new(),
        variables: None,
        segments: None,
        trim_entities: None,
        trim_vertices: None,
        order_table: None,
        dimensions: None,
        relations: None,
        saved_section: None,
        section_3d: Some(FeatureSection3d {
            sketch_plane_entity_id: Some(72),
            sketch_plane_flip: None,
            reference_planes: ReferencePlanes::Named(Vec::new()),
            reference_plane_datum_geometry_id: None,
            orientation: FeatureSectionOrientation::default(),
            dimension_ids: Vec::new(),
            offset: 7,
        }),
        offset: 0,
    });
    for (feature_id, recipe, offset) in [
        (70, Some(FeatureRecipe::ProtrudeRevolve), 10),
        (71, None, 20),
    ] {
        scan.features.operations.push(FeatureOperation {
            feature_id,
            kind: OperationKind::Stored(String::new()),
            name: OperationName::Derived,
            recipe: RecipeResolution::from(recipe),
            display_state_conflict: false,
            depdb: None,
            offset,
        });
    }
    scan.features
        .entity_tables
        .push(crate::feature::entity::FeatureEntityTable::new(
            71,
            29,
            vec![crate::feature::entity::FeatureEntityTableEntry {
                payload: crate::feature::entity::entry_payload(0, None, None, None),
                entity_id: 72,
                prefixed: true,
                offset: 0,
                end_offset: 0,
            }],
            &std::collections::BTreeSet::new(),
            0,
        ));
    scan.features.section_transforms.push(
        crate::placement::FeatureSectionTransform::new(
            917,
            Some(70),
            [2.0, -4.0, 9.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            7,
        )
        .expect("orthonormal section frame"),
    );
    scan
}

#[test]
fn section_datum_frame_equals_section_placement() {
    let scan = section_datum_scan();
    let transform = &scan.features.section_transforms[0];
    let expected = PlaneFrame::new(
        Point3::from(transform.origin()),
        transform.normal_vector(),
        transform.u_axis_vector(),
    )
    .expect("section frame");
    assert_eq!(
        super::section_datum_frame(&scan.features, 71),
        Some(expected)
    );
}

#[test]
fn section_datum_refuses_competing_definitions_and_nonadjacent_operations() {
    let mut scan = section_datum_scan();
    scan.features
        .definitions
        .push(scan.features.definitions[0].clone());
    assert!(super::section_datum_frame(&scan.features, 71).is_none());
    scan.features.definitions.pop();
    let mut intervening = scan.features.operations[1].clone();
    intervening.feature_id = 80;
    intervening.offset = 15;
    scan.features.operations.push(intervening);
    assert!(super::section_datum_frame(&scan.features, 71).is_none());
}

#[test]
fn section_datum_refuses_unresolved_placement() {
    let mut scan = section_datum_scan();
    scan.features.section_transforms.clear();
    assert!(super::section_datum_frame(&scan.features, 71).is_none());
    assert_eq!(
        crate::decode::with_service_context(|ctx| schema_operation(
            ctx,
            &scan,
            &CadIr::empty(),
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            71,
            Some(SchemaClass::DatumPlane),
            "Datum Plane",
        ))
        .expect("unresolved placement remains decodable"),
        Operation::DatumPlane(None),
    );
}

#[test]
fn cap_direction_retains_only_agreeing_bounded_extent() {
    use crate::decode::operation::ExtrudeExtent;
    use crate::feature::entity::{entry_payload, FeatureEntityTable, FeatureEntityTableEntry};
    use crate::surface::{
        BoundaryType, InlineSurfaceCarrier, InlineType26MinorRadius, PlaneEnvelope,
        PlaneEnvelopeRecord, PositionalCylinderFrame, SurfaceBodyBoundary, SurfaceKind,
        SurfaceParameterCarrier, SurfaceParameterRecord, SurfaceRow,
    };
    use cadmpeg_ir::scalar::NonZeroLength;
    let entry = |entity_id, class_id, source| FeatureEntityTableEntry {
        entity_id,
        payload: entry_payload(class_id, source, None, None),
        prefixed: false,
        offset: 0,
        end_offset: 0,
    };
    let row = |id, kind| SurfaceRow {
        id,
        kind,
        feature_id: 7,
        reversed: false,
        boundary_type: BoundaryType::Code00,
        next_surface: 0,
        offset: 0,
    };
    let envelope = |id, corners, equal| PlaneEnvelopeRecord {
        surface_id: id,
        body: Vec::new(),
        envelope: PlaneEnvelope::Standard {
            bounds_2d: [[None, None], [None, None]],
            corners_3d: corners,
        },
        corner_coordinate_equal: equal,
        scalar_tokens: Vec::new(),
        row_offset: 0,
        offset: 0,
    };
    let cylinder = |z, sign| {
        let origin = [0.0, 0.0, z];
        let axis = [0.0, 0.0, sign];
        let frame = PositionalCylinderFrame::new(origin, axis, [1.0, 0.0, 0.0], 1.0, Some(13.0))
            .expect("cylinder frame");
        let parameter = SurfaceParameterRecord {
            surface_id: 35,
            body: Vec::new(),
            scalar_tokens: Vec::new(),
            opaque_spans: Vec::new(),
            scalar_frames: Vec::new(),
            carrier: SurfaceParameterCarrier::Resolved(InlineSurfaceCarrier::Cylinder {
                frame,
                split_bounds: None,
            }),
            boundary: SurfaceBodyBoundary::CompoundClose,
            offset: 0,
            type26_minor_radius: InlineType26MinorRadius::Absent,
            body_offset: 0,
        };
        let surface = Surface {
            id: SurfaceId::mint("creo:visibgeom:surface#35".to_string()).expect("surface id"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                    Point3::new(0.0, 0.0, z),
                    Vector3::new(0.0, 0.0, sign),
                    Vector3::new(1.0, 0.0, 0.0),
                    1.0,
                )
                .expect("cylinder"),
            )),
            source_object: None,
        };
        (parameter, surface)
    };
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.entity_tables.push(FeatureEntityTable::new(
        7,
        29,
        vec![
            entry(31, 204, None),
            entry(32, 203, None),
            entry(33, 200, Some(4)),
            entry(34, 200, Some(5)),
            entry(35, 200, Some(6)),
        ],
        &std::collections::BTreeSet::new(),
        0,
    ));
    scan.surfaces
        .nonvisible_rows
        .extend([row(31, SurfaceKind::Plane), row(32, SurfaceKind::Plane)]);
    scan.surfaces.rows.extend([
        row(33, SurfaceKind::Plane),
        row(34, SurfaceKind::Plane),
        row(35, SurfaceKind::Cylinder),
    ]);
    scan.planes.nonvisible_envelopes.extend([
        envelope(
            31,
            [
                [Some(-1.0), Some(-1.0), Some(-6.0)],
                [Some(1.0), Some(1.0), Some(-6.0)],
            ],
            [Some(false), Some(false), Some(true)],
        ),
        envelope(
            32,
            [
                [Some(-0.8), Some(-0.8), Some(7.0)],
                [Some(0.8), Some(0.8), Some(7.0)],
            ],
            [Some(false), Some(false), Some(true)],
        ),
    ]);
    scan.planes.envelopes.extend([
        envelope(
            33,
            [
                [Some(0.6), Some(-0.5), Some(-5.0)],
                [Some(0.6), Some(0.5), Some(6.0)],
            ],
            [Some(true), Some(false), Some(false)],
        ),
        envelope(
            34,
            [
                [Some(-0.5), Some(0.6), Some(-5.0)],
                [Some(0.5), Some(0.6), Some(6.0)],
            ],
            [Some(false), Some(true), Some(false)],
        ),
    ]);
    let (parameter, surface) = cylinder(-6.0, 1.0);
    scan.surfaces.parameters.push(parameter);
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(surface);
    let sources = crate::decode::source_carriers::SourceUnitCarriers::default();
    assert_eq!(
        super::linear_extrusion_extent_and_direction(&scan, &ir, &sources, 7).expect("admitted"),
        Some((
            (
                Some(ExtrudeExtent::OneSided(
                    NonZeroLength::new(13.0).expect("length")
                )),
                [0.0, 0.0, 1.0]
            ),
            false
        ))
    );
    let (parameter, surface) = cylinder(7.0, -1.0);
    scan.surfaces.parameters[0] = parameter;
    ir.geometry.surfaces[0] = surface;
    assert_eq!(
        super::linear_extrusion_extent_and_direction(&scan, &ir, &sources, 7).expect("admitted"),
        Some(((None, [0.0, 0.0, 1.0]), false))
    );
    scan.planes.envelopes.clear();
    let (parameter, surface) = cylinder(-6.0, 1.0);
    scan.surfaces.parameters[0] = parameter;
    ir.geometry.surfaces[0] = surface;
    assert_eq!(
        crate::decode::sweep::planes::generated_cap_plane_extent(&scan, &ir, &sources, 7)
            .expect("admitted"),
        Some((None, [0.0, 0.0, 1.0]))
    );
    let (parameter, surface) = cylinder(-5.0, 1.0);
    scan.surfaces.parameters[0] = parameter;
    ir.geometry.surfaces[0] = surface;
    assert!(
        crate::decode::sweep::planes::generated_cap_plane_extent(&scan, &ir, &sources, 7)
            .expect("admitted")
            .is_none()
    );
    let (parameter, surface) = cylinder(-6.0, 1.0);
    scan.surfaces.parameters[0] = parameter;
    ir.geometry.surfaces[0] = surface;
    scan.features.entity_tables[0] = FeatureEntityTable::new(
        7,
        29,
        vec![
            entry(31, 204, None),
            entry(32, 203, None),
            entry(33, 200, Some(4)),
            entry(34, 200, Some(5)),
            entry(35, 200, None),
        ],
        &std::collections::BTreeSet::new(),
        0,
    );
    assert!(
        crate::decode::sweep::planes::generated_cap_plane_extent(&scan, &ir, &sources, 7)
            .expect("admitted")
            .is_none()
    );
    scan.features.entity_tables[0] = FeatureEntityTable::new(
        7,
        29,
        vec![
            entry(31, 204, None),
            entry(32, 203, None),
            entry(33, 200, Some(4)),
            entry(35, 200, None),
        ],
        &std::collections::BTreeSet::new(),
        0,
    );
    assert_eq!(
        crate::decode::sweep::planes::generated_cap_plane_extent(&scan, &ir, &sources, 7)
            .expect("admitted"),
        Some((None, [0.0, 0.0, 1.0]))
    );
    let (parameter, surface) = cylinder(7.0, -1.0);
    scan.surfaces.parameters[0] = parameter;
    ir.geometry.surfaces[0] = surface;
    assert!(
        crate::decode::sweep::planes::generated_cap_plane_extent(&scan, &ir, &sources, 7)
            .expect("admitted")
            .is_none()
    );
    let (parameter, surface) = cylinder(-6.0, 1.0);
    scan.surfaces.parameters[0] = parameter;
    ir.geometry.surfaces[0] = surface;
    if let PlaneEnvelope::Standard { corners_3d, .. } =
        &mut scan.planes.nonvisible_envelopes[0].envelope
    {
        corners_3d[0][0] = Some(-0.5);
        corners_3d[1][0] = Some(0.5);
    }
    assert!(
        crate::decode::sweep::planes::generated_cap_plane_extent(&scan, &ir, &sources, 7)
            .expect("admitted")
            .is_none()
    );
}

#[test]
fn shell_removed_faces_use_the_affected_surface_producer() {
    use crate::decode::feature_history::selections::feature_face_selection;
    use crate::feature::rows::{FeatureRow, FeatureRowBody};
    let mut scan = thicken_scan();
    for (payload, generated) in [
        (
            b"\xe3\x00\xe0\x01geoms_affected\x00\xf8\x01\x0b".as_slice(),
            true,
        ),
        (
            b"\xe3\x00\xe0\x01geoms_affected\x00\xf8\x02\x0b\x0b".as_slice(),
            false,
        ),
        (
            b"\xe3\x00\xe0\x01geoms_affected\x00\xf8\x01\x63".as_slice(),
            false,
        ),
        (
            b"\xe3\x00\xe0\x01geoms_affected\x00\xf8\x01\x80\xc9".as_slice(),
            false,
        ),
        (
            b"\xe3\x00\xe0\x01geoms_affected\x00\xf8\x00".as_slice(),
            false,
        ),
    ] {
        let row = FeatureRow {
            feature_id: 17,
            root_schema_class: Some(SchemaClass::Shell),
            stream_offset: 0,
            body: FeatureRowBody::try_from(payload.to_vec()).expect("synthetic row"),
            body_offset: 0,
            offset: 0,
        };
        scan.features.affected_ids = crate::feature::rows::affected_ids(&[row], &[]);
        let faces = feature_face_selection(&scan, 17).expect("selection");
        if generated {
            assert!(matches!(faces, Operand::Generated { entities, .. }
                if entities == vec![(cadmpeg_ir::design::ids::FeatureId::mint("creo:model:feature#3").expect("id"), 11)]));
        } else {
            assert!(matches!(faces, Operand::Native(_)));
        }
    }
    scan.features.affected_ids.clear();
    assert_eq!(
        feature_face_selection(&scan, 17).expect("selection"),
        Operand::Unread
    );
}

#[test]
fn shell_schema_preserves_wall_dimension_when_direction_is_unread() {
    let prototype = b"\xe3\xe0\x01type\x00\x08\xe0\x01dim_type\x00\x80\xd1\xe0\x01feat_id\x00\x11\xe0\x01attr_arr\x00\xf8\x00\xe0\x00dim_dat_ptr\x00\xe3\xe0\x02value\x00\x2f\x04\x00";
    let (bytes, _) =
        crate::test_support::dim_array(b"", &[crate::test_support::DimSlot::Prototype(prototype)]);
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.dimensions = crate::feature::dimensions::dimensions(&bytes);
    let operation = crate::decode::with_service_context(|ctx| {
        schema_operation(
            ctx,
            &scan,
            &CadIr::empty(),
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            17,
            Some(SchemaClass::Shell),
            "Shell",
        )
    })
    .expect("shell operation");
    assert!(matches!(operation, Operation::Shell {
        removed: Operand::Unread, thickness: Some(value), side: None, ..
    } if value.get() == 2.5));
}

#[test]
fn chamfer_cone_measurement_takes_precedence_over_the_stated_distance() {
    let length = |value| cadmpeg_ir::scalar::PositiveLength::new(value).expect("positive");
    let (distance, from_dimension) = chamfer_setback(Some(length(2.0)), || Some(length(3.0)));
    assert_eq!(distance, Some(length(2.0)));
    assert!(!from_dimension);
    let (distance, from_dimension) = chamfer_setback(None, || Some(length(3.0)));
    assert_eq!(distance, Some(length(3.0)));
    assert!(from_dimension);
    let (distance, from_dimension) = chamfer_setback(None, || None);
    assert_eq!(distance, None);
    assert!(!from_dimension);
}

fn nonvisible_plane_scan() -> crate::container::ContainerScan<'static> {
    nonvisible_plane_scan_after_header(&[])
}

fn nonvisible_plane_scan_after_header(between: &[u8]) -> crate::container::ContainerScan<'static> {
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    payload.extend_from_slice(between);
    payload.extend_from_slice(b"srf_prim_ptr(plane)\0\xe0\x02local_sys\0\xf9\x04\x03");
    payload.extend_from_slice(&[0x0f, 0x18, 0xe6, 0x0f, 0x18, 0x10, 0x18, 0xe6]);
    payload.extend_from_slice(b"\xe0\x00parent_feats\0\xf8\x01\x04");
    payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");
    crate::container::scan_bytes_ok(crate::test_support::build_prt(
        "c",
        &[("ND:0:NovisGeom:0", payload)],
    ))
}

fn datum_operation(scan: &crate::container::ContainerScan<'_>, feature_id: u32) -> Operation {
    crate::decode::with_service_context(|ctx| {
        schema_operation(
            ctx,
            scan,
            &CadIr::empty(),
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
            feature_id,
            Some(SchemaClass::DatumPlane),
            "Datum Plane",
        )
    })
    .expect("valid test fixture")
}

#[test]
fn datum_places_its_owned_nonvisible_plane_from_the_prototype_local_system() {
    let scan = nonvisible_plane_scan();
    assert_eq!(
        datum_operation(&scan, 4),
        Operation::DatumPlane(PlaneFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        ))
    );
}

#[test]
fn datum_without_an_owned_nonvisible_plane_row_stays_unplaced() {
    let scan = nonvisible_plane_scan();
    assert_eq!(datum_operation(&scan, 9), Operation::DatumPlane(None));
}

#[test]
fn datum_with_two_owned_nonvisible_plane_rows_stays_unplaced() {
    let mut scan = nonvisible_plane_scan();
    let mut second = scan
        .surfaces
        .nonvisible_rows
        .first()
        .expect("plane row")
        .clone();
    second.id = 8;
    second.offset += 1;
    scan.surfaces.nonvisible_rows.push(second);
    assert_eq!(datum_operation(&scan, 4), Operation::DatumPlane(None));
}

#[test]
fn datum_whose_nonvisible_plane_row_has_no_prototype_stays_unplaced() {
    let mut scan = nonvisible_plane_scan();
    scan.surfaces.nonvisible_prototype_records.clear();
    assert_eq!(datum_operation(&scan, 4), Operation::DatumPlane(None));
}

#[test]
fn datum_whose_counted_surface_frame_is_incomplete_stays_unplaced() {
    let mut payload = b"srf_array\0\xf8\x02".to_vec();
    payload.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    payload.extend_from_slice(b"srf_prim_ptr(plane)\0\xe0\x02local_sys\0\xf9\x04\x03");
    payload.extend_from_slice(&[0x0f, 0x18, 0xe6, 0x0f, 0x18, 0x10, 0x18, 0xe6]);
    payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");
    let scan = crate::container::scan_bytes_ok(crate::test_support::build_prt(
        "c",
        &[("ND:0:NovisGeom:0", payload)],
    ));
    assert_eq!(datum_operation(&scan, 4), Operation::DatumPlane(None));
}

#[test]
fn datum_with_duplicate_nonvisible_plane_identifiers_stays_unplaced() {
    let mut scan = nonvisible_plane_scan();
    let second = scan
        .surfaces
        .nonvisible_rows
        .first()
        .expect("plane row")
        .clone();
    scan.surfaces.nonvisible_rows.push(second);
    assert_eq!(datum_operation(&scan, 4), Operation::DatumPlane(None));
}

#[test]
fn datum_with_duplicate_nonvisible_plane_prototypes_stays_unplaced() {
    let scan = nonvisible_plane_scan_after_header(b"srf_prim_ptr(plane)\0\xe3");
    assert_eq!(datum_operation(&scan, 4), Operation::DatumPlane(None));
}

#[test]
fn datum_with_incomplete_nonvisible_local_system_stays_unplaced() {
    let payload = b"srf_array\0\xf8\x01\x07\x22\x04\x01\0\0srf_prim_ptr(plane)\0\xe0\x02local_sys\0\xf9\x04\x03\x0fcrv_array\0\xf3\xf8\0".to_vec();
    let scan = crate::container::scan_bytes_ok(crate::test_support::build_prt(
        "c",
        &[("ND:0:NovisGeom:0", payload)],
    ));
    assert_eq!(datum_operation(&scan, 4), Operation::DatumPlane(None));
}

#[test]
fn a_cap_extrusion_starts_on_the_section_plane_only_at_its_start_cap() {
    use crate::decode::operation::ExtrudeExtent;
    use crate::feature::entity::{entry_payload, FeatureEntityTable, FeatureEntityTableEntry};
    use crate::placement::FeatureSectionTransform;
    use crate::surface::{
        BoundaryType, PlaneEnvelope, PlaneEnvelopeRecord, SurfaceKind, SurfaceRow,
    };
    use cadmpeg_ir::scalar::NonZeroLength;

    let entry = |id, class_id, source| FeatureEntityTableEntry {
        entity_id: id,
        payload: entry_payload(class_id, source, None, None),
        prefixed: false,
        offset: 0,
        end_offset: 0,
    };
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.entity_tables.push(FeatureEntityTable::new(
        7,
        29,
        vec![
            entry(31, 204, None),
            entry(32, 203, None),
            entry(33, 200, Some(4)),
        ],
        &std::collections::BTreeSet::new(),
        0,
    ));
    for (id, station) in [(31, 15.0), (32, 20.0)] {
        scan.surfaces.rows.push(SurfaceRow {
            id,
            kind: SurfaceKind::Plane,
            feature_id: 7,
            reversed: false,
            boundary_type: BoundaryType::Code00,
            next_surface: 0,
            offset: 0,
        });
        scan.planes.envelopes.push(PlaneEnvelopeRecord {
            surface_id: id,
            body: Vec::new(),
            envelope: PlaneEnvelope::Standard {
                bounds_2d: [[None, None], [None, None]],
                corners_3d: [
                    [Some(-1.0), Some(station), Some(-1.0)],
                    [Some(1.0), Some(station), Some(1.0)],
                ],
            },
            corner_coordinate_equal: [Some(false), Some(true), Some(false)],
            scalar_tokens: Vec::new(),
            row_offset: 0,
            offset: 0,
        });
    }
    let ir = CadIr::empty();
    let sources = crate::decode::source_carriers::SourceUnitCarriers::default();
    // The section normal is +y: cross of u = +x and v = -z.
    let section_at = |station| {
        FeatureSectionTransform::new(
            917,
            Some(7),
            [0.0, station, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 0.0, -1.0],
            0,
        )
        .expect("section frame")
    };
    let travel = Some(ExtrudeExtent::OneSided(
        NonZeroLength::new(5.0).expect("length"),
    ));
    // The start cap, then neither cap, then the end cap, on the section plane.
    for (station, on_section) in [(15.0, true), (10.0, false), (20.0, false)] {
        scan.features.section_transforms.clear();
        scan.features.section_transforms.push(section_at(station));
        assert_eq!(
            super::linear_extrusion_extent_and_direction(&scan, &ir, &sources, 7)
                .expect("admitted"),
            Some(((travel, [0.0, 1.0, 0.0]), on_section)),
            "section at {station}"
        );
    }
    // A repeated start envelope states no station.
    scan.features.section_transforms[0] = section_at(15.0);
    let repeated = scan.planes.envelopes[0].clone();
    scan.planes.envelopes.push(repeated);
    assert!(!crate::decode::sweep::planes::start_cap_lies_on_section(
        &scan,
        7,
        &scan.features.section_transforms[0],
        [0.0, 1.0, 0.0]
    ));
}

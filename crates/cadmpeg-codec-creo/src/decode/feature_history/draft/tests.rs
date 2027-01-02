// SPDX-License-Identifier: Apache-2.0

use crate::decode::operation::{HoleExtent, Operation};
use crate::decode::tests::service_schema_operation;
use crate::feature::schema::SchemaClass;
use crate::test_support::{model_surface, plane_geometry};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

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
            normal: cadmpeg_ir::scalar::UnitVector3::Y_AXIS,
            u_axis: cadmpeg_ir::scalar::UnitVector3::Z_AXIS,
            offset: 1,
        });
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(model_surface(
        6,
        plane_geometry([0.0, 1.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
    ));
    assert!(matches!(
        service_schema_operation(&scan, &ir, 5, Some(SchemaClass::DatumPlane), "Datum Plane"),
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
        service_schema_operation(&scan, &ir, 5, Some(SchemaClass::DatumPlane), "Datum Plane"),
        Operation::DatumPlane(None)
    );
}

#[test]
fn stored_chamfer_dimensions_decide_the_size() {
    use crate::decode::operation::{ChamferSize, Faces};
    use crate::feature::dimensions::ModelDimension;
    let length = |value| cadmpeg_ir::scalar::PositiveLength::new(value).expect("length");
    let mut scan = crate::test_support::empty_container_scan();
    let row = |dim_type, value| ModelDimension {
        offset: 0,
        dim_type,
        feature_id: Some(5),
        value,
    };
    for (rows, expected) in [
        (
            vec![row(9, Some(2.5)), row(9, Some(2.5))],
            Some(ChamferSize::Distance(length(2.5))),
        ),
        (
            vec![row(9, Some(2.5)), row(9, Some(3.0))],
            Some(ChamferSize::Distances(length(2.5), length(3.0))),
        ),
        (
            vec![row(9, Some(2.5)), row(21, Some(90.0))],
            Some(ChamferSize::DistanceAngle(
                length(2.5),
                cadmpeg_ir::scalar::InteriorAngle::new(std::f64::consts::FRAC_PI_2).expect("angle"),
            )),
        ),
        (vec![row(21, Some(2.5))], None),
        (Vec::new(), None),
    ] {
        scan.features.dimensions = rows;
        let Operation::Chamfer(chamfer) = service_schema_operation(
            &scan,
            &CadIr::empty(),
            5,
            Some(SchemaClass::Chamfer),
            "Chamfer",
        ) else {
            panic!("chamfer");
        };
        assert_eq!(chamfer.size, expected);
        assert_eq!(chamfer.reference, Faces::Unread);
    }
}

fn datum_operation(scan: &crate::container::ContainerScan<'_>, feature_id: u32) -> Operation {
    service_schema_operation(
        scan,
        &CadIr::empty(),
        feature_id,
        Some(SchemaClass::DatumPlane),
        "Datum Plane",
    )
}

fn skewed_local_system_scan(skew: f64) -> crate::container::ContainerScan<'static> {
    use crate::feature::definitions::{
        FeatureParameterFrame, FeatureParameterFrameKind, FeatureParameterFrameOwner,
    };
    let mut definition = crate::test_support::blank_definition(923, Some(4));
    definition.parameter_frames.push(FeatureParameterFrame {
        kind: FeatureParameterFrameKind::LocalSystem,
        owner: FeatureParameterFrameOwner::Other,
        body: Vec::new(),
        decoded_values: cadmpeg_ir::scalar::FiniteVector::new([
            1.0, 0.0, skew, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 4.0, 5.0, 6.0,
        ]),
        offset: 0,
    });
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.definitions.push(definition);
    scan
}

#[test]
fn a_datum_takes_a_local_system_within_the_document_angle() {
    assert!(matches!(
        datum_operation(&skewed_local_system_scan(1.0e-11), 4),
        Operation::DatumPlane(Some(_))
    ));
    assert_eq!(
        datum_operation(&skewed_local_system_scan(1.0e-9), 4),
        Operation::DatumPlane(None)
    );
}

#[test]
fn a_cap_extrusion_lies_between_its_caps_wherever_the_section_plane_is() {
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
    let length = |value| NonZeroLength::new(value).expect("length");
    let (up, down) = ([0.0, 1.0, 0.0], [0.0, -1.0, 0.0]);
    let one_sided = ExtrudeExtent::OneSided(length(5.0));
    let two_sided = ExtrudeExtent::TwoSided {
        first: length(3.0),
        second: length(2.0),
    };
    let symmetric = ExtrudeExtent::Symmetric(length(5.0));
    let definition = crate::test_support::blank_definition(917, Some(7));
    for (station, extent, direction, meets_section, [lower, upper]) in [
        (15.0, one_sided, up, true, [0.0, 5.0]),
        (17.0, two_sided, up, true, [-2.0, 3.0]),
        (17.5, symmetric, up, true, [-2.5, 2.5]),
        (20.0, one_sided, down, true, [-5.0, 0.0]),
        (10.0, one_sided, up, false, [5.0, 10.0]),
    ] {
        scan.features.section_transforms.clear();
        scan.features.section_transforms.push(section_at(station));
        assert_eq!(
            super::linear_extrusion_extent_and_direction(&scan, &ir, &sources, 7)
                .expect("admitted"),
            Some(((Some(extent), direction), meets_section)),
            "section at {station}"
        );
        let span = crate::decode::sweep::extent::resolved_feature_extrusion_span(
            &scan,
            &ir,
            &sources,
            &definition,
            &scan.features.section_transforms[0],
        )
        .expect("admitted")
        .expect("solid");
        assert_eq!(
            [span.lower() + station, span.upper() + station],
            [15.0, 20.0],
            "section at {station}"
        );
        assert_eq!([span.lower(), span.upper()], [lower, upper]);
    }
}

#[test]
fn thicken_operation_names_present_source_surface_as_generated() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces.rows.push(crate::test_support::surface_row(
        1,
        crate::surface::SurfaceKind::Plane,
        10,
        0,
    ));
    scan.surfaces.rows.push(crate::test_support::surface_row(
        2,
        crate::surface::SurfaceKind::Plane,
        20,
        1,
    ));
    for feature_id in [10, 20] {
        scan.features.rows.push(crate::test_support::feature_row(
            feature_id,
            Some(SchemaClass::Surface),
        ));
    }
    scan.features
        .entity_tables
        .push(crate::feature::entity::FeatureEntityTable::new(
            10,
            29,
            vec![crate::feature::entity::FeatureEntityTableEntry {
                entity_id: 1,
                payload: crate::feature::entity::entry_payload(200, None, None, None),
                prefixed: false,
                offset: 0,
                end_offset: 1,
            }],
            &std::collections::BTreeSet::from([1]),
            0,
        ));
    scan.features
        .entity_tables
        .push(crate::feature::entity::FeatureEntityTable::new(
            20,
            29,
            vec![
                crate::feature::entity::FeatureEntityTableEntry {
                    entity_id: 2,
                    payload: crate::feature::entity::entry_payload(210, None, Some(99), Some(0)),
                    prefixed: false,
                    offset: 0,
                    end_offset: 1,
                },
                crate::feature::entity::FeatureEntityTableEntry {
                    entity_id: 99,
                    payload: crate::feature::entity::entry_payload(214, None, Some(1), Some(0)),
                    prefixed: false,
                    offset: 1,
                    end_offset: 2,
                },
            ],
            &std::collections::BTreeSet::from([2]),
            0,
        ));
    let mut ir = CadIr::empty();
    ir.geometry.faces.push(cadmpeg_ir::topology::Face::new(
        cadmpeg_ir::ids::FaceId::mint("creo:visibgeom:face#1".to_owned()).expect("face id"),
        cadmpeg_ir::ids::ShellId::mint("creo:visibgeom:shell#1".to_owned()).expect("shell id"),
        cadmpeg_ir::ids::SurfaceId::mint("creo:visibgeom:surface#1".to_owned())
            .expect("surface id"),
        cadmpeg_ir::topology::Sense::Forward,
        cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new()),
    ));
    let op = super::thicken_operation(&scan, &ir, 20).expect("thicken");
    let Operation::Thicken(thicken) = op else {
        panic!("expected thicken");
    };
    assert!(
        matches!(
            thicken.faces,
            crate::decode::operation::Faces::Generated { .. }
        ),
        "expected Generated faces, got {:?}",
        thicken.faces
    );
}

#[test]
fn hole_plane_span_is_reported_only_when_it_supplies_the_depth() {
    use crate::loss::CreoLossCode;
    use crate::surface::SurfaceKind;
    let mut scan = crate::test_support::empty_container_scan();
    for (id, height) in [(20, 4.0), (21, -8.0)] {
        scan.surfaces.rows.push(crate::test_support::surface_row(
            id,
            SurfaceKind::Plane,
            7,
            0,
        ));
        scan.planes
            .outlines
            .push(crate::test_support::z_outline_plane(id, height, 0));
    }
    let read = |scan: &crate::container::ContainerScan<'_>| {
        let Operation::Hole(hole) =
            service_schema_operation(scan, &CadIr::empty(), 7, Some(SchemaClass::Hole), "Hole")
        else {
            panic!("hole");
        };
        hole
    };
    let mut hole = read(&scan);
    assert_eq!(
        hole.depth.map(cadmpeg_ir::scalar::NonZeroLength::get),
        Some(12.0)
    );
    assert_eq!(
        hole.depth_loss(),
        Some(CreoLossCode::FeatureHoleDepthComputed)
    );
    hole.extent = HoleExtent::SectionLength;
    assert_eq!(
        hole.depth_loss(),
        Some(CreoLossCode::FeatureHoleLengthInferred)
    );
    for extent in [HoleExtent::ThroughAll, HoleExtent::Stored] {
        hole.extent = extent;
        assert_eq!(hole.depth_loss(), None);
    }
    scan.planes
        .outlines
        .push(crate::test_support::z_outline_plane(20, 4.0, 1));
    let refused = read(&scan);
    assert_eq!(refused.depth, None);
    assert_eq!(refused.depth_loss(), None);
}

#[test]
fn hole_extent_choices_stay_with_their_owner_and_require_agreement() {
    let row = |id, choice| {
        let mut row = crate::test_support::feature_row(id, Some(SchemaClass::Hole));
        row.body = vec![
            0x90, 0x01, 0xe3, 0xf6, 0x83, 0x8f, 0xe1, 0x01, 0x00, 0xc1, 0x00, 0x00, 0x00, 0xe4,
            0x04, 0x00, 0xe5, 0x10, 0x00, 0x00, 0x83, 0xdf, 0xf6, 0xe3, 0x00, choice, 0x10, 0x00,
            0x00,
        ]
        .try_into()
        .expect("hole row");
        row
    };
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.ids = vec![7, 8];
    scan.features.rows = vec![row(7, 0xd0), row(8, 0xc4)];
    let extent = |scan: &crate::container::ContainerScan<'_>, id| {
        let Operation::Hole(hole) =
            service_schema_operation(scan, &CadIr::empty(), id, Some(SchemaClass::Hole), "Hole")
        else {
            panic!("hole");
        };
        hole.extent
    };
    assert_eq!(extent(&scan, 7), HoleExtent::ThroughAll);
    assert_eq!(extent(&scan, 8), HoleExtent::Stored);
    scan.features.rows.push(row(7, 0xd0));
    assert_eq!(extent(&scan, 7), HoleExtent::ThroughAll);
    scan.features.rows.push(row(7, 0xc4));
    assert_eq!(extent(&scan, 7), HoleExtent::Stored);
}

#[test]
fn only_reference_geometry_and_unplaced_records_make_no_body_before_a_sweep() {
    use super::super::super::feature_record::FeatureRecord;
    use super::preceding_features_establish_body;
    use crate::decode::operation::{Effect, Extrude, Profile, Revolve, Travel};
    use cadmpeg_ir::design::ids::FeatureId;
    use cadmpeg_ir::design::options::BodyForm;

    let record = |class: Option<u32>, operation| FeatureRecord {
        class: class.map(SchemaClass::from),
        ..FeatureRecord::new(
            FeatureId::mint("creo:model:feature#1").expect("feature id"),
            operation,
        )
    };
    let native = || Operation::Native {
        kind: "unknown".to_owned(),
    };
    for class in [923, 926, 931, 949, 979] {
        assert!(
            !preceding_features_establish_body(&[record(Some(class), native())]),
            "class {class}"
        );
    }
    for class in [None, Some(917), Some(932), Some(942)] {
        assert!(
            preceding_features_establish_body(&[
                record(Some(949), native()),
                record(class, native())
            ]),
            "class {class:?}"
        );
    }
    for operation in [
        Operation::ClassStep(super::super::class_steps::ClassStep::Import {
            bodies: Vec::new(),
            made: vec![6],
        }),
        Operation::Thicken(crate::decode::operation::Thicken {
            faces: crate::decode::operation::Faces::Unread,
            offset: None,
        }),
        Operation::Wall {
            profile: Profile::Unread,
            thickness: None,
        },
    ] {
        assert!(preceding_features_establish_body(&[record(
            None, operation
        )]));
    }
    let extrude = |effect, solid| {
        Operation::Extrude(Extrude {
            profile: Profile::Unread,
            travel: Travel::Unread,
            extent: None,
            measured_from_section: false,
            effect,
            solid,
        })
    };
    let sweeps = |effect| {
        [
            extrude(effect, None),
            Operation::Revolve(Revolve {
                profile: Profile::Unread,
                axis: None,
                angle: None,
                effect,
                solid: None,
            }),
        ]
    };
    for (class, effect, expected) in [
        (None, Effect::Unread, true),
        (Some(917), Effect::Unread, true),
        (Some(916), Effect::Unread, false),
        (Some(916), Effect::Cut, false),
        (Some(917), Effect::NewBody, true),
    ] {
        for sweep in sweeps(effect) {
            assert_eq!(
                preceding_features_establish_body(&[record(class, sweep)]),
                expected,
                "class {class:?} {effect:?}"
            );
        }
    }
    assert!(!preceding_features_establish_body(&[record(
        Some(942),
        extrude(Effect::Unread, None)
    )]));
    for (effect, solid, expected) in [
        (Effect::Unread, None, true),
        (Effect::NewBody, Some(BodyForm::Sheet), false),
        (Effect::NewBody, Some(BodyForm::Solid), true),
    ] {
        let sheet = FeatureRecord {
            outputs: vec![
                cadmpeg_ir::ids::BodyId::mint("creo:feature:extrusion#1:body").expect("body id"),
            ],
            ..record(Some(942), extrude(effect, solid.clone()))
        };
        assert_eq!(
            preceding_features_establish_body(&[sheet]),
            expected,
            "class 942 {effect:?} {solid:?}"
        );
    }
    for operation in [Operation::DatumPlane(None), Operation::StoredGeometry] {
        assert!(!preceding_features_establish_body(&[record(
            None, operation
        )]));
    }
}

#[test]
fn only_an_operation_name_makes_a_surface_feature_a_sheet_extrusion() {
    let mut list = b"\xe3\x07\xf6\xf8\x01\xf7\x2d\xfb\xe3\xf7\x2e\
\x14\x05\x05Extrude 1\0\x14\x14\x00"
        .to_vec();
    for (class, selects) in [(0x2d, false), (0x70, true)] {
        *list.get_mut(6).expect("the array class") = class;
        *list.get_mut(10).expect("the entry class") = class + 1;
        let mut scan = crate::container::scan_bytes_ok(crate::test_support::build_prt(
            "names",
            &[("MdlRefInfo", list.clone())],
        ));
        assert_eq!(scan.features.reference_names.len(), 1);
        scan.features.rows.push(crate::test_support::feature_row(
            5,
            Some(SchemaClass::Surface),
        ));
        assert_eq!(super::feature_is_sheet_extrusion(&scan, 5), selects);
    }
}

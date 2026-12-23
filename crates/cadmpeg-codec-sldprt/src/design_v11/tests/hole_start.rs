// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::selection::{PickTarget, Picks};

use super::dressup::unread;
use super::{noted, timeline_feature};
use crate::test_support::hops::EdgeLane;

pub(super) fn hole_case_setup(
    keywords: &str,
    classes: &[(&str, &str, u32)],
) -> (cadmpeg_ir::document::CadIr, crate::native::SldprtNative) {
    hole_case_setup_on_body(
        keywords,
        classes,
        &crate::test_support::parasolid::triangle_body(),
    )
}

pub(super) fn hole_name_record(
    lane_id: &str,
    ordinal: u32,
    offset: u64,
    value: &str,
    object_id: u32,
) -> crate::records::FeatureInputName {
    crate::records::FeatureInputName {
        id: format!("name-{ordinal}"),
        parent: lane_id.to_owned(),
        ordinal,
        offset,
        object_id: Some(crate::records::ObjectId::Id(
            crate::brep::feature_source::FeatureSourceId::try_from(object_id).unwrap(),
        )),
        value: value.to_owned(),
    }
}

/// [`hole_case_setup`] whose solid is `body`.
pub(super) fn hole_case_setup_on_body(
    keywords: &str,
    classes: &[(&str, &str, u32)],
    body: &[u8],
) -> (cadmpeg_ir::document::CadIr, crate::native::SldprtNative) {
    let ir = super::decode(&super::with_history(
        crate::test_support::container::sldprt_with_body(body),
        keywords.as_bytes(),
        classes,
    ));
    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    (ir, native)
}

/// The identity list the walked face reference of the fixtures names.
fn walked_face_identities(
    ir: &cadmpeg_ir::document::CadIr,
) -> Vec<crate::brep::attrib::NativeIdentity<cadmpeg_ir::ids::FaceId>> {
    vec![crate::brep::attrib::NativeIdentity {
        target: ir.geometry.faces[0].id.clone(),
        values: vec![74, 5, 1_500_000_000, 0, 3],
    }]
}

/// `Hole1` of the fixture whose placement sketch `Sketch1` is placed
/// `placement` and states the point entities `points`, in its own coordinates
/// of millimetres. The walked face of that sketch is the one face of the solid.
fn walked_hole<'a>(
    ir: &cadmpeg_ir::document::CadIr,
    native: &'a crate::native::SldprtNative,
    persistent_faces: &'a [crate::brep::attrib::NativeIdentity<cadmpeg_ir::ids::FaceId>],
    placement: crate::design_read::sketches::SketchPlacement,
    points: &[[f64; 2]],
) -> (super::super::tree::Timeline, super::super::typed::Typed<'a>) {
    use crate::carchive::reader::{
        PlaneObject, SketchPlanePointer, WalkedFaceHop, WalkedFaceReference,
    };
    let mut lane = EdgeLane::new().lane();
    lane.configuration = Some("0".into());
    lane.native_payload = vec![0; 512].into();
    lane.names = vec![
        hole_name_record(&lane.id, 0, 100, "Sketch1", 10),
        hole_name_record(&lane.id, 1, 300, "Hole1", 11),
    ];
    let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
    exact.insert_planes(
        &lane.id,
        vec![SketchPlanePointer {
            site: 260,
            plane: Some(PlaneObject {
                start: 150,
                end: 250,
                feature: Some(2),
            }),
        }],
    );
    exact.insert_face_details(
        &lane.id,
        vec![WalkedFaceReference {
            start: 180,
            end: 245,
            marker: 202,
            hops: vec![WalkedFaceHop {
                class: "moFromSktEntSurfIdRep_c".into(),
                fid: 5,
                ts: 1_500_000_000,
                own: vec![3, 0, 0, 0],
                wraps: None,
            }],
        }],
        std::collections::HashMap::from([(150, vec![0])]),
        std::collections::HashMap::new(),
    );
    let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
    let witnessed = crate::design_v11::Witnessed {
        patterns: &patterns,
        exact_profiles: &exact,
    };
    project_hole(
        ir,
        &native.feature_histories,
        lane,
        persistent_faces,
        witnessed,
        std::collections::HashMap::new(),
        Position::Planar { placement, points },
        "Sketch1",
    )
}

pub(super) fn project_hole_with_witnessed<'a>(
    ir: &cadmpeg_ir::document::CadIr,
    histories: &[crate::records::FeatureHistory],
    lane: crate::records::FeatureInputLane,
    persistent_faces: &'a [crate::brep::attrib::NativeIdentity<cadmpeg_ir::ids::FaceId>],
    witnessed: crate::design_v11::Witnessed<'_>,
) -> (super::super::tree::Timeline, super::super::typed::Typed<'a>) {
    project_hole(
        ir,
        histories,
        lane,
        persistent_faces,
        witnessed,
        std::collections::HashMap::new(),
        Position::Unstated,
        "Sketch1",
    )
}

/// [`project_hole_with_witnessed`] whose position-sketch reference names the
/// sketch `named`.
pub(super) fn project_hole_positioned<'a>(
    ir: &cadmpeg_ir::document::CadIr,
    histories: &[crate::records::FeatureHistory],
    lane: crate::records::FeatureInputLane,
    persistent_faces: &'a [crate::brep::attrib::NativeIdentity<cadmpeg_ir::ids::FaceId>],
    witnessed: crate::design_v11::Witnessed<'_>,
    named: &str,
) -> (super::super::tree::Timeline, super::super::typed::Typed<'a>) {
    project_hole(
        ir,
        histories,
        lane,
        persistent_faces,
        witnessed,
        std::collections::HashMap::new(),
        Position::Bare,
        named,
    )
}

/// The position sketch of a hole fixture.
#[derive(Clone, Copy)]
enum Position<'p> {
    /// A planar sketch placed `placement` that states the points `points`, in
    /// its own coordinates.
    Planar {
        placement: crate::design_read::sketches::SketchPlacement,
        points: &'p [[f64; 2]],
    },
    /// A 3D sketch that states the points `points`, in model space, and no
    /// placement plane.
    Spatial { points: &'p [[f64; 3]] },
    /// A sketch that states no point and no placement.
    Bare,
    /// A sketch that states no point.
    Unstated,
}

/// [`project_hole_with_witnessed`] whose lane's plane table is `plane_frames`,
/// whose placement sketch `Sketch1` is `position`, and whose position-sketch
/// reference names the sketch `named`.
#[allow(clippy::too_many_arguments)]
fn project_hole<'a>(
    ir: &cadmpeg_ir::document::CadIr,
    histories: &[crate::records::FeatureHistory],
    lane: crate::records::FeatureInputLane,
    persistent_faces: &'a [crate::brep::attrib::NativeIdentity<cadmpeg_ir::ids::FaceId>],
    witnessed: crate::design_v11::Witnessed<'_>,
    plane_frames: std::collections::HashMap<
        u32,
        crate::resolved_features::curves::SketchPlaneFrame,
    >,
    position: Position<'_>,
    named: &str,
) -> (super::super::tree::Timeline, super::super::typed::Typed<'a>) {
    use crate::design_read::sketches::{
        Sketch, SketchEntity, SketchGeometry, SketchGeometryDefinition, SketchPlacement,
        SketchProfiles,
    };
    use cadmpeg_ir::design::ids::SketchEntityId;
    use cadmpeg_ir::math::Point2;

    let mut lane = lane;
    let mut spatial_id = None;
    let mut spatial_points: &[[f64; 3]] = &[];
    let mut planar: Option<(SketchPlacement, &[[f64; 2]])> = None;
    match position {
        Position::Spatial { points } => {
            spatial_points = points;
            spatial_id = Some(spatial_position_sketch(&mut lane, histories, points));
        }
        Position::Planar { placement, points } => planar = Some((placement, points)),
        Position::Bare => planar = Some((SketchPlacement::Unresolved {}, &[])),
        Position::Unstated => {}
    }
    let lanes = [lane];
    let persistent = crate::design_v11::Persistent {
        faces: persistent_faces,
        wrapped: &[],
        bodies: &[],
    };
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let datums = crate::resolved_features::datums::Datums::default();
    let mut stated = crate::design_read::DesignRead {
        nodes: crate::design_read::nodes::read(histories, &datums, &lanes).unwrap(),
        parameters: crate::history::parameters::project_parameters(&ctx, histories).unwrap(),
        ..Default::default()
    };
    if let Some(node) = stated
        .nodes
        .iter_mut()
        .find(|node| node.name.as_deref() == Some("Sketch1"))
    {
        if let Some(spatial_id) = spatial_id {
            node.role = crate::design_read::nodes::Role::SpatialSketch(Some(spatial_id.clone()));
            stated
                .spatial_sketches
                .push(crate::design_read::spatial_sketches::SpatialSketch {
                    id: spatial_id.clone(),
                    name: Some("Sketch1".into()),
                    configuration: Some("0".into()),
                    native_ref: None,
                });
            for (ordinal, at) in spatial_points.iter().enumerate() {
                let marker = spatial_position_marker(ordinal);
                stated.spatial_sketch_entities.push(spatial_position_entity(
                    &spatial_id,
                    ordinal,
                    *at,
                    &marker,
                ));
            }
        } else if let Some((placement, points)) = planar {
            let sketch_id = SketchId::mint("sldprt:model:sketch#test:Sketch1").unwrap();
            node.role = crate::design_read::nodes::Role::Sketch(Some(sketch_id.clone()));
            stated.sketches.push(Sketch {
                id: sketch_id.clone(),
                name: Some("Sketch1".into()),
                configuration: Some("0".into()),
                placement,
                profiles: SketchProfiles::default(),
                native_ref: None,
            });
            for (ordinal, at) in points.iter().enumerate() {
                stated.sketch_entities.push(SketchEntity::new(
                    SketchEntityId::mint(format!("sldprt:model:sketch-entity#test:{ordinal}"))
                        .unwrap(),
                    sketch_id.clone(),
                    SketchGeometry::try_from(SketchGeometryDefinition::Point {
                        position: Point2::new(at[0], at[1]),
                    })
                    .unwrap(),
                ));
            }
        }
    }
    let mut timeline = super::super::tree::timeline(histories).unwrap();
    let mut entries =
        super::super::parameters::Entries::new(histories, histories, &timeline).unwrap();
    entries.hold(&super::super::parameters::Readings::new(
        super::super::parameters::Decoded::new(
            &stated.parameters,
            &lanes,
            &crate::resolved_features::assembly::ConfigurationMaps::new(),
        ),
        ir.model
            .product_definitions
            .first()
            .and_then(|definition| definition.units.as_ref().map(|units| units.length)),
        None,
        std::collections::HashMap::new(),
    ));
    let mut objects = super::super::read::objects::Objects::read(
        &ctx,
        &[],
        histories,
        &lanes,
        None,
        witnessed,
        None,
    )
    .unwrap();
    if let (Some(hole_rec), Some(pos_rec)) = (
        histories[0].features.iter().find(|f| f.name == "Hole1"),
        histories[0].features.iter().find(|f| f.name == named),
    ) {
        objects.hole_positions.insert(hole_rec.id.clone(), pos_rec);
    }
    objects
        .plane_frames
        .insert(lanes[0].id.clone(), plane_frames);
    let hops = super::super::read::selections::Hops::read(
        &lanes,
        histories,
        witnessed.exact_profiles,
        None,
        persistent,
        Some(0),
        &mut Vec::new(),
    );
    let datums = crate::resolved_features::datums::Datums::default();
    let read = super::super::read::Read::new(
        histories,
        &lanes,
        &datums,
        &datums,
        hops,
        objects,
        ir.tolerances.angular.get(),
    );
    let scope = super::super::typed::Scope {
        ctx: &ctx,
        definition: &ir.design.scopes[0].definition,
        outside_profile: &std::collections::HashSet::new(),
        geometry: &ir.geometry,
        linear: ir.tolerances.linear.get(),
        configured: &[],
        active: None,
        built: None,
        sheet: crate::design_v11::sheet_metal::Inputs::default(),
    };
    let typed = super::super::typed::project(
        &ir.model.tessellations,
        &stated,
        &read,
        &mut timeline,
        &entries,
        &scope,
        persistent,
    )
    .expect("project hole fixture");
    (timeline, typed)
}

/// The keywords of the fixtures whose walked placement-sketch face is the one
/// face of the solid.
const HOLE_KEYWORDS: &str = r#"<Keywords Name="Part">
        <Feature Name="Front" id="2"/>
        <Extrusion Name="Boss" Type="BossExtrude" id="5"/>
        <Sketch Name="Sketch1" Type="ProfileFeature" id="10"/>
        <HoleWizard Name="Hole1" Type="HoleWizard" id="11" DissectableChildren="10"/>
    </Keywords>"#;

/// The classes of [`HOLE_KEYWORDS`].
const HOLE_CLASSES: &[(&str, &str, u32)] = &[
    ("moRefPlane_c", "Front", 2),
    ("moExtrusion_c", "Boss", 5),
    ("moProfileFeature_c", "Sketch1", 10),
    ("moHoleWzd_c", "Hole1", 11),
];

/// The keywords of [`HOLE_KEYWORDS`] with an extrusion after the hole.
const AFTER_HOLE_KEYWORDS: &str = r#"<Keywords Name="Part">
        <Feature Name="Front" id="2"/>
        <Extrusion Name="Boss" Type="BossExtrude" id="5"/>
        <Sketch Name="Sketch1" Type="ProfileFeature" id="10"/>
        <HoleWizard Name="Hole1" Type="HoleWizard" id="11" DissectableChildren="10"/>
        <Extrusion Name="Boss2" Type="BossExtrude" id="12"/>
    </Keywords>"#;

/// The classes of [`AFTER_HOLE_KEYWORDS`].
const AFTER_HOLE_CLASSES: &[(&str, &str, u32)] = &[
    ("moRefPlane_c", "Front", 2),
    ("moExtrusion_c", "Boss", 5),
    ("moProfileFeature_c", "Sketch1", 10),
    ("moHoleWzd_c", "Hole1", 11),
    ("moExtrusion_c", "Boss2", 12),
];

/// The hole operation of `Hole1`.
fn hole1(timeline: &super::super::tree::Timeline) -> &cadmpeg_ir::design::ops::dressup::Hole {
    let feature = timeline_feature(timeline, "Hole1");
    let FeatureOperation::Hole(hole) = &feature.definition.operation else {
        panic!("hole")
    };
    hole
}

/// The placement of a sketch in the plane at `z = offset`, whose normal is
/// `+z` and whose u axis is `+y`.
fn frame_at(offset: f64) -> crate::design_read::sketches::SketchPlacement {
    crate::design_read::sketches::SketchPlacement::try_resolved(
        cadmpeg_ir::math::Point3::new(0.0, 0.0, offset),
        cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
        cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0),
    )
    .unwrap()
}

/// A walked plane face that holds the placement of the sketch supplies the
/// start, and the decoder charges no loss for it (`sldprt.md` §2).
#[test]
fn hole_start_resolves_walked_plane_face_without_datum_fallback() {
    use cadmpeg_ir::design::names::{NameKind, TopoName};

    let (ir, native) = hole_case_setup(HOLE_KEYWORDS, HOLE_CLASSES);
    let faces = walked_face_identities(&ir);
    let (timeline, typed) = walked_hole(&ir, &native, &faces, frame_at(0.0), &[]);
    assert!(noted(
        &typed.operations,
        crate::loss::SldprtLossCode::DesignHoleStartAssumed
    )
    .is_none());
    let Some(start) = &hole1(&timeline).start else {
        panic!("expected start face");
    };
    let Picks::Named(picks) = &start.picks else {
        panic!("named pick");
    };
    assert_eq!(picks.as_slice().len(), 1);
    assert!(matches!(
        &picks.as_slice()[0].target,
        PickTarget::Entity(TopoName::Generated {
            kind: NameKind::Face,
            ..
        })
    ));
}

/// A plane at an angle to the placement sketch is no plane of that sketch, so
/// it supplies no start. The frame of the sketch can be a plane the decoder
/// assumed, which is why a parallel plane at another offset keeps the start.
#[test]
fn hole_start_keeps_no_walked_plane_face_at_an_angle() {
    let (ir, native) = hole_case_setup_on_body(
        HOLE_KEYWORDS,
        HOLE_CLASSES,
        &crate::test_support::parasolid::tilted_triangle_body(),
    );
    let faces = walked_face_identities(&ir);
    let (timeline, typed) = walked_hole(&ir, &native, &faces, frame_at(0.0), &[]);
    let feature = timeline_feature(&timeline, "Hole1");
    assert!(hole1(&timeline).start.is_none());
    assert!(unread(feature, &typed).contains("the start face of a hole"));
}

/// A hole placed on a cylindrical face keeps its walked start when the points
/// of its placement sketch lie on that cylinder. The cylinder of the fixture
/// has its axis on `+z` and a radius of 1000 mm.
#[test]
fn hole_start_keeps_a_walked_cylinder_face_that_holds_the_placement() {
    let (ir, native) = hole_case_setup_on_body(
        HOLE_KEYWORDS,
        HOLE_CLASSES,
        &crate::test_support::parasolid::closed_cylinder_body(),
    );
    let faces = walked_face_identities(&ir);
    let (timeline, typed) = walked_hole(&ir, &native, &faces, frame_at(0.0), &[[1000.0, 0.0]]);
    assert!(noted(
        &typed.operations,
        crate::loss::SldprtLossCode::DesignHoleStartAssumed
    )
    .is_none());
    assert!(hole1(&timeline).start.is_some());
}

/// A cylinder that holds no point of the placement sketch supplies no start,
/// although it is the face its walked hops name.
#[test]
fn hole_start_keeps_no_walked_cylinder_face_off_the_placement() {
    let (ir, native) = hole_case_setup_on_body(
        HOLE_KEYWORDS,
        HOLE_CLASSES,
        &crate::test_support::parasolid::closed_cylinder_body(),
    );
    let faces = walked_face_identities(&ir);
    let (timeline, typed) = walked_hole(&ir, &native, &faces, frame_at(0.0), &[[500.0, 0.0]]);
    let feature = timeline_feature(&timeline, "Hole1");
    assert!(hole1(&timeline).start.is_none());
    assert!(unread(feature, &typed).contains("the start face of a hole"));
}

/// The decoder measures no placement where the frame of the sketch is unread,
/// so the walked face supplies the start as before that rule.
#[test]
fn hole_start_keeps_a_walked_face_where_the_frame_is_unread() {
    let (ir, native) = hole_case_setup_on_body(
        HOLE_KEYWORDS,
        HOLE_CLASSES,
        &crate::test_support::parasolid::closed_cylinder_body(),
    );
    let faces = walked_face_identities(&ir);
    let (timeline, typed) = walked_hole(
        &ir,
        &native,
        &faces,
        crate::design_read::sketches::SketchPlacement::Unresolved {},
        &[[500.0, 0.0]],
    );
    assert!(noted(
        &typed.operations,
        crate::loss::SldprtLossCode::DesignHoleStartAssumed
    )
    .is_some());
    assert!(hole1(&timeline).start.is_some());
}

#[test]
fn hole_start_resolves_explicit_datum_plane_without_face_reference() {
    use crate::carchive::reader::{PlaneObject, SketchPlanePointer};

    let keywords = r#"<Keywords Name="Part">
        <Feature Name="Plane1" Type="RefPlane" id="30"/>
        <Sketch Name="Sketch1" Type="ProfileFeature" id="10"/>
        <HoleWizard Name="Hole1" Type="HoleWizard" id="11" DissectableChildren="10"/>
    </Keywords>"#;
    let classes = &[
        ("moRefPlane_c", "Plane1", 30),
        ("moProfileFeature_c", "Sketch1", 10),
        ("moHoleWzd_c", "Hole1", 11),
    ];
    let (ir, native) = hole_case_setup(keywords, classes);
    let mut lane = EdgeLane::new().lane();
    lane.configuration = Some("0".into());
    lane.native_payload = vec![0; 512].into();
    lane.names = vec![
        hole_name_record(&lane.id, 0, 100, "Sketch1", 10),
        hole_name_record(&lane.id, 1, 300, "Hole1", 11),
    ];
    let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
    exact.insert_planes(
        &lane.id,
        vec![SketchPlanePointer {
            site: 260,
            plane: Some(PlaneObject {
                start: 150,
                end: 250,
                feature: Some(30),
            }),
        }],
    );
    let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
    let witnessed = crate::design_v11::Witnessed {
        patterns: &patterns,
        exact_profiles: &exact,
    };
    let (timeline, typed) =
        project_hole_with_witnessed(&ir, &native.feature_histories, lane, &[], witnessed);
    let feature = timeline_feature(&timeline, "Hole1");
    let FeatureOperation::Hole(hole) = &feature.definition.operation else {
        panic!("hole");
    };
    let note = noted(
        &typed.operations,
        crate::loss::SldprtLossCode::DesignHoleStartAssumed,
    )
    .expect("the datum plane is charged");
    assert!(note.message.contains(feature.id.as_str()));
    let Some(start) = &hole.start else {
        panic!("expected start datum");
    };
    let Picks::Named(picks) = &start.picks else {
        panic!("named pick");
    };
    assert_eq!(picks.as_slice().len(), 1);
    assert!(matches!(
        &picks.as_slice()[0].target,
        PickTarget::Datum { feature, part: None } if feature.as_str().ends_with(":0")
    ));
}

/// A padded declared `moCompRefPlane_c` record of the principal plane that
/// `selector` names, after the class name and the feature number `before`.
fn padded_plane_record(before: u32, selector: u16) -> Vec<u8> {
    let mut bytes = b"moCompRefPlane_c".to_vec();
    bytes.extend([0; 8]);
    bytes.extend(before.to_le_bytes());
    bytes.extend(0x4f96_6817_u32.to_le_bytes());
    bytes.extend([0; 6]);
    bytes.extend(selector.to_le_bytes());
    bytes.extend([0; 27]);
    bytes.extend(1.0f64.to_le_bytes());
    bytes.extend([
        0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0xf9, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00,
        0x68,
    ]);
    bytes.extend([0; 4]);
    bytes
}

#[test]
fn hole_start_resolves_a_padded_principal_plane_record_through_the_plane_table() {
    use crate::classification::PrincipalPlane;
    use crate::resolved_features::curves::SketchPlaneFrame;

    let keywords = r#"<Keywords Name="Part">
        <Feature Name="Front" Type="RefPlane" id="2"/>
        <Sketch Name="Sketch1" Type="ProfileFeature" id="10"/>
        <HoleWizard Name="Hole1" Type="HoleWizard" id="11" DissectableChildren="10"/>
    </Keywords>"#;
    let classes = &[
        ("moRefPlane_c", "Front", 2),
        ("moProfileFeature_c", "Sketch1", 10),
        ("moHoleWzd_c", "Hole1", 11),
    ];
    let (ir, native) = hole_case_setup(keywords, classes);
    let mut lane = EdgeLane::new().lane();
    lane.configuration = Some("0".into());
    let mut payload = vec![0; 120];
    payload.extend(padded_plane_record(2, 3));
    payload.resize(512, 0);
    lane.native_payload = payload.into();
    lane.names = vec![
        hole_name_record(&lane.id, 0, 100, "Sketch1", 10),
        hole_name_record(&lane.id, 1, 300, "Hole1", 11),
    ];
    let exact = crate::resolved_features::profiles::ExactProfiles::default();
    let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
    let witnessed = crate::design_v11::Witnessed {
        patterns: &patterns,
        exact_profiles: &exact,
    };
    let hole_start = |plane_frames| {
        let (timeline, _) = project_hole(
            &ir,
            &native.feature_histories,
            lane.clone(),
            &[],
            witnessed,
            plane_frames,
            Position::Unstated,
            "Sketch1",
        );
        let feature = timeline_feature(&timeline, "Hole1");
        let FeatureOperation::Hole(hole) = &feature.definition.operation else {
            panic!("hole");
        };
        hole.start.clone()
    };
    let table = std::collections::HashMap::from([
        (2, SketchPlaneFrame::principal(PrincipalPlane::Front)),
        (3, SketchPlaneFrame::principal(PrincipalPlane::Top)),
        (4, SketchPlaneFrame::principal(PrincipalPlane::Right)),
    ]);
    let Some(start) = hole_start(table) else {
        panic!("expected start datum");
    };
    let Picks::Named(picks) = &start.picks else {
        panic!("named pick");
    };
    assert_eq!(picks.as_slice().len(), 1);
    assert!(matches!(
        &picks.as_slice()[0].target,
        PickTarget::Datum { feature, part: None } if feature.as_str().ends_with(":0")
    ));
    assert!(hole_start(std::collections::HashMap::new()).is_none());
}

#[test]
fn hole_start_stays_unread_when_no_face_or_datum_is_stated() {
    let keywords = r#"<Keywords Name="Part">
        <Sketch Name="Sketch1" Type="ProfileFeature" id="10"/>
        <HoleWizard Name="Hole1" Type="HoleWizard" id="11" DissectableChildren="10"/>
    </Keywords>"#;
    let classes = &[
        ("moProfileFeature_c", "Sketch1", 10),
        ("moHoleWzd_c", "Hole1", 11),
    ];
    let (ir, native) = hole_case_setup(keywords, classes);
    let mut lane = EdgeLane::new().lane();
    lane.configuration = Some("0".into());
    lane.native_payload = vec![0; 512].into();
    lane.names = vec![
        hole_name_record(&lane.id, 0, 100, "Sketch1", 10),
        hole_name_record(&lane.id, 1, 300, "Hole1", 11),
    ];
    let exact = crate::resolved_features::profiles::ExactProfiles::default();
    let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
    let witnessed = crate::design_v11::Witnessed {
        patterns: &patterns,
        exact_profiles: &exact,
    };
    let (timeline, typed) =
        project_hole_with_witnessed(&ir, &native.feature_histories, lane, &[], witnessed);
    let feature = timeline_feature(&timeline, "Hole1");
    let FeatureOperation::Hole(hole) = &feature.definition.operation else {
        panic!("hole");
    };
    assert!(hole.start.is_none());
    assert!(unread(feature, &typed).contains("the start face of a hole"));
}

/// The keywords of the fixtures whose placement sketch holds an
/// identity-reference object.
const FACE_REF_KEYWORDS: &str = r#"<Keywords Name="Part">
        <Extrusion Name="Boss" Type="BossExtrude" id="5"/>
        <Sketch Name="Sketch1" Type="ProfileFeature" id="10"/>
        <HoleWizard Name="Hole1" Type="HoleWizard" id="11" DissectableChildren="10"/>
    </Keywords>"#;

/// The classes of [`FACE_REF_KEYWORDS`].
const FACE_REF_CLASSES: &[(&str, &str, u32)] = &[
    ("moExtrusion_c", "Boss", 5),
    ("moProfileFeature_c", "Sketch1", 10),
    ("moHoleWzd_c", "Hole1", 11),
];

/// The stored identity of the one face of the solid: a `moSimpleSurfIdRep_c` hop
/// of the boss whose one own word is `9`.
const FACE_REF_IDENTITY: [u32; 5] = [77, 5, 1_500_000_000, 0, 9];

/// The lane of the fixture whose placement sketch `Sketch1` holds one
/// identity-reference object of the face [`FACE_REF_IDENTITY`] names, the hole's
/// object standing after it, and the stored identities that object names.
///
/// `walked` is the own word of the one hop the walk finds inside the sketch:
/// the walked list is the stored identity only at `9`, so any other word names
/// no stored face and the object's marker supplies the start. `None` leaves the
/// walk no hop inside the sketch.
fn face_ref_lane(
    ir: &cadmpeg_ir::document::CadIr,
    walked: Option<u32>,
) -> (
    crate::records::FeatureInputLane,
    crate::resolved_features::profiles::ExactProfiles,
    Vec<crate::brep::attrib::NativeIdentity<cadmpeg_ir::ids::FaceId>>,
) {
    use crate::carchive::reader::{WalkedFaceHop, WalkedFaceReference};
    use crate::carchive::WalkStop;

    let mut builder = EdgeLane::new();
    // The sketch object's head, and the object that holds the reference.
    builder.append_bytes(&[0; 100]);
    builder.append_words(&[1, 0, 2]);
    builder.append_bytes(&[0; 24]);
    builder.face_ref(
        "moFaceRef_c",
        "moSimpleSurfIdRep_c",
        [FACE_REF_IDENTITY[1], FACE_REF_IDENTITY[2]],
        &FACE_REF_IDENTITY[4..],
    );
    let hole = builder.stream_len();
    builder.pad_to(hole + 64);
    let mut lane = builder.lane();
    lane.configuration = Some("0".into());
    lane.names = vec![
        hole_name_record(&lane.id, 0, 50, "Sketch1", 10),
        hole_name_record(&lane.id, 1, u64::try_from(hole).unwrap(), "Hole1", 11),
    ];
    let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
    if let Some(own) = walked {
        exact.insert_face_details(
            &lane.id,
            vec![WalkedFaceReference {
                start: 60,
                end: 70,
                marker: 64,
                hops: vec![WalkedFaceHop {
                    class: "moSimpleSurfIdRep_c".into(),
                    fid: FACE_REF_IDENTITY[1],
                    ts: FACE_REF_IDENTITY[2],
                    own: own.to_le_bytes().to_vec(),
                    wraps: None,
                }],
            }],
            std::collections::HashMap::new(),
            std::collections::HashMap::new(),
        );
        exact.insert_walk_stop(&lane.id, Some(WalkStop { at: 90, counter: 1 }));
    }
    let faces = vec![crate::brep::attrib::NativeIdentity {
        target: ir.geometry.faces[0].id.clone(),
        values: FACE_REF_IDENTITY.to_vec(),
    }];
    (lane, exact, faces)
}

/// `Hole1`'s timeline of the fixture whose placement sketch holds the object,
/// the walked hop's own word being `walked`.
fn face_ref_hole(walked: Option<u32>) -> super::super::tree::Timeline {
    let (ir, native) = hole_case_setup(FACE_REF_KEYWORDS, FACE_REF_CLASSES);
    let (lane, exact, faces) = face_ref_lane(&ir, walked);
    let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
    let witnessed = crate::design_v11::Witnessed {
        patterns: &patterns,
        exact_profiles: &exact,
    };
    project_hole_with_witnessed(&ir, &native.feature_histories, lane, &faces, witnessed).0
}

/// The native list that `Hole1`'s one start pick keeps, whose target is a
/// generated face.
fn start_face_list(timeline: &super::super::tree::Timeline) -> Vec<i64> {
    use cadmpeg_ir::design::names::{NameKind, NativeNameValue, TopoName};

    let Some(start) = &hole1(timeline).start else {
        panic!("expected a start face");
    };
    let Picks::Named(picks) = &start.picks else {
        panic!("named pick");
    };
    assert_eq!(picks.as_slice().len(), 1);
    let pick = &picks.as_slice()[0];
    assert!(matches!(
        &pick.target,
        PickTarget::Entity(TopoName::Generated {
            kind: NameKind::Face,
            ..
        })
    ));
    let Some(native_name) = &pick.native else {
        panic!("native hop");
    };
    let NativeNameValue::Integers(values) = &native_name.value else {
        panic!("integer hop");
    };
    values.clone()
}

#[test]
fn hole_start_resolves_post_stop_comp_ref_plane_face_marker() {
    let timeline = face_ref_hole(None);
    assert_eq!(
        start_face_list(&timeline),
        FACE_REF_IDENTITY.map(i64::from).to_vec()
    );
}

/// The walked hop's own word is `3`, not the `9` of the stored identity: the
/// walked face names no stored face, and the marker inside the sketch supplies
/// the start.
#[test]
fn hole_start_keeps_the_plane_face_marker_when_the_walk_stops_inside_the_sketch() {
    let timeline = face_ref_hole(Some(3));
    assert_eq!(
        start_face_list(&timeline),
        FACE_REF_IDENTITY.map(i64::from).to_vec()
    );
}

/// The walked hop's own word is the `9` of the stored identity: the walked face
/// names that face and supplies the start itself.
#[test]
fn hole_start_keeps_a_named_face_when_the_walk_stops_inside_the_sketch() {
    let timeline = face_ref_hole(Some(9));
    assert_eq!(
        start_face_list(&timeline),
        FACE_REF_IDENTITY.map(i64::from).to_vec()
    );
}

/// [`walked_hole`] whose placement sketch carries no plane pointer and no
/// walked face reference: its lane names the two features and nothing else.
fn plane_hole<'a>(
    ir: &cadmpeg_ir::document::CadIr,
    native: &'a crate::native::SldprtNative,
    persistent_faces: &'a [crate::brep::attrib::NativeIdentity<cadmpeg_ir::ids::FaceId>],
    placement: crate::design_read::sketches::SketchPlacement,
    points: &[[f64; 2]],
) -> (super::super::tree::Timeline, super::super::typed::Typed<'a>) {
    let mut lane = EdgeLane::new().lane();
    lane.configuration = Some("0".into());
    lane.native_payload = vec![0; 512].into();
    lane.names = vec![
        hole_name_record(&lane.id, 0, 100, "Sketch1", 10),
        hole_name_record(&lane.id, 1, 300, "Hole1", 11),
    ];
    let exact = crate::resolved_features::profiles::ExactProfiles::default();
    let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
    let witnessed = crate::design_v11::Witnessed {
        patterns: &patterns,
        exact_profiles: &exact,
    };
    project_hole(
        ir,
        &native.feature_histories,
        lane,
        persistent_faces,
        witnessed,
        std::collections::HashMap::new(),
        Position::Planar { placement, points },
        "Sketch1",
    )
}

/// A placement sketch that states no surface selection and no walked face
/// leaves the start to the plane of that sketch: the one face of the stored
/// body on it supplies the start, and the decoder charges the reading.
#[test]
fn hole_start_names_the_one_face_on_the_placement_plane() {
    use cadmpeg_ir::design::names::{NameKind, NativeNameValue, TopoName};
    use cadmpeg_ir::design::refs::EntityRef;

    let (ir, native) = hole_case_setup(HOLE_KEYWORDS, HOLE_CLASSES);
    let faces = walked_face_identities(&ir);
    let (timeline, typed) = plane_hole(&ir, &native, &faces, frame_at(0.0), &[[0.0, 0.0]]);
    let feature = timeline_feature(&timeline, "Hole1");
    let Picks::Named(picks) = &hole1(&timeline)
        .start
        .as_ref()
        .expect("the plane face supplies the start")
        .picks
    else {
        panic!("named pick")
    };
    let [pick] = picks.as_slice() else {
        panic!("one pick")
    };
    assert!(matches!(
        &pick.target,
        PickTarget::Entity(TopoName::Generated {
            kind: NameKind::Face,
            ..
        })
    ));
    let Some(native_name) = &pick.native else {
        panic!("the face's stored list names the pick")
    };
    let NativeNameValue::Integers(values) = &native_name.value else {
        panic!("integer hop")
    };
    assert_eq!(
        values,
        &faces[0]
            .values
            .iter()
            .copied()
            .map(i64::from)
            .collect::<Vec<_>>()
    );
    let face = EntityRef::Face(ir.geometry.faces[0].id.clone());
    assert_eq!(pick.resolved.as_deref(), Some(std::slice::from_ref(&face)));
    let note = noted(
        &typed.operations,
        crate::loss::SldprtLossCode::DesignHoleStartPlaneFace,
    )
    .expect("the plane face is charged");
    assert!(note.message.contains(feature.id.as_str()));
}

/// Two faces of the stored body lie on the plane of the placement sketch, and
/// the decoder names neither.
#[test]
fn hole_start_keeps_no_face_where_two_lie_on_the_placement_plane() {
    use crate::test_support::parasolid::{triangle_sheet, Triangle};

    let body = triangle_sheet(&[
        Triangle::at(10, [0.0, 0.0, 0.0]),
        Triangle::at(120, [0.0, 0.0, 0.0]),
    ])
    .stream_body();
    let (ir, native) = hole_case_setup_on_body(HOLE_KEYWORDS, HOLE_CLASSES, &body);
    let faces = walked_face_identities(&ir);
    let (timeline, typed) = plane_hole(&ir, &native, &faces, frame_at(0.0), &[[0.0, 0.0]]);
    let feature = timeline_feature(&timeline, "Hole1");
    assert!(hole1(&timeline).start.is_none());
    assert!(unread(feature, &typed).contains("the start face of a hole"));
}

/// The one face on the plane of the placement sketch is named by a feature
/// after the hole, and the decoder names no start.
#[test]
fn hole_start_keeps_no_plane_face_a_feature_after_the_hole_made() {
    let (ir, native) = hole_case_setup(AFTER_HOLE_KEYWORDS, AFTER_HOLE_CLASSES);
    let faces = vec![crate::brep::attrib::NativeIdentity {
        target: ir.geometry.faces[0].id.clone(),
        values: vec![74, 12, 1_500_000_000, 0, 3],
    }];
    let (timeline, typed) = plane_hole(&ir, &native, &faces, frame_at(0.0), &[[0.0, 0.0]]);
    let feature = timeline_feature(&timeline, "Hole1");
    assert!(hole1(&timeline).start.is_none());
    assert!(unread(feature, &typed).contains("the start face of a hole"));
}

/// The one face on the plane of the placement sketch is a face the hole itself
/// made, and the decoder names no start.
#[test]
fn hole_start_keeps_no_plane_face_the_hole_itself_made() {
    let (ir, native) = hole_case_setup(HOLE_KEYWORDS, HOLE_CLASSES);
    let faces = vec![crate::brep::attrib::NativeIdentity {
        target: ir.geometry.faces[0].id.clone(),
        values: vec![74, 11, 1_500_000_000, 0, 3],
    }];
    let (timeline, typed) = plane_hole(&ir, &native, &faces, frame_at(0.0), &[[0.0, 0.0]]);
    let feature = timeline_feature(&timeline, "Hole1");
    assert!(hole1(&timeline).start.is_none());
    assert!(unread(feature, &typed).contains("the start face of a hole"));
}

/// The one face of the stored body lies at another offset, which is no plane of
/// the placement sketch.
#[test]
fn hole_start_keeps_no_face_off_the_placement_plane() {
    let (ir, native) = hole_case_setup(HOLE_KEYWORDS, HOLE_CLASSES);
    let faces = walked_face_identities(&ir);
    let (timeline, typed) = plane_hole(&ir, &native, &faces, frame_at(25.0), &[[0.0, 0.0]]);
    let feature = timeline_feature(&timeline, "Hole1");
    assert!(hole1(&timeline).start.is_none());
    assert!(unread(feature, &typed).contains("the start face of a hole"));
}

/// The marker id of the 3D position sketch's point `ordinal`.
fn spatial_position_marker(ordinal: usize) -> String {
    format!("synthetic:test:marker#point:{ordinal}")
}

/// Push one object-indexed point marker of the 3D position sketch of `Sketch1`
/// into `lane` for each of `points`, and answer the sketch's id.
fn spatial_position_sketch(
    lane: &mut crate::records::FeatureInputLane,
    histories: &[crate::records::FeatureHistory],
    points: &[[f64; 3]],
) -> cadmpeg_ir::design::ids::SpatialSketchId {
    use crate::records::{SketchInputEntity, SketchInputKind};

    let position = histories
        .iter()
        .flat_map(|history| &history.features)
        .find(|feature| feature.name == "Sketch1")
        .expect("the fixture states Sketch1");
    lane.configuration = Some("0".into());
    for (ordinal, _) in points.iter().enumerate() {
        let mut marker = SketchInputEntity::new(
            spatial_position_marker(ordinal),
            "lane",
            u32::try_from(ordinal).unwrap(),
            u64::try_from(ordinal).unwrap(),
            SketchInputKind::Point,
        )
        .with_test_identity(Some(u32::try_from(ordinal).unwrap() + 1), None);
        marker.feature_ref = Some(position.id.clone());
        lane.sketch_entities.push(marker);
    }
    cadmpeg_ir::design::ids::SpatialSketchId::mint("sldprt:model:spatial-sketch#test:Sketch1")
        .unwrap()
}

/// The 3D sketch entity of point `ordinal` at `at`, which the marker `marker`
/// states.
fn spatial_position_entity(
    sketch: &cadmpeg_ir::design::ids::SpatialSketchId,
    ordinal: usize,
    at: [f64; 3],
    marker: &str,
) -> crate::design_read::spatial_sketches::SpatialSketchEntity {
    use crate::design_read::spatial_sketches::{
        SpatialSketchEntity, SpatialSketchGeometry, SpatialSketchGeometryDefinition,
    };

    SpatialSketchEntity::new(
        cadmpeg_ir::design::ids::SpatialSketchEntityId::mint(format!(
            "sldprt:model:spatial-sketch-entity#test:{ordinal}"
        ))
        .unwrap(),
        sketch.clone(),
        SpatialSketchGeometry::try_from(SpatialSketchGeometryDefinition::Point {
            position: cadmpeg_ir::math::Point3::new(at[0], at[1], at[2]),
        })
        .unwrap(),
    )
    .with_native_ref(Some(marker.to_owned()))
}

/// [`HOLE_CLASSES`] whose position sketch `Sketch1` is a 3D sketch.
const POINT_HOLE_CLASSES: &[(&str, &str, u32)] = &[
    ("moRefPlane_c", "Front", 2),
    ("moExtrusion_c", "Boss", 5),
    ("mo3DProfileFeature_c", "Sketch1", 10),
    ("moHoleWzd_c", "Hole1", 11),
];

/// `Hole1` of the fixture whose position sketch `Sketch1` is a 3D sketch that
/// states the points `points` in model space.
fn point_hole<'a>(
    ir: &cadmpeg_ir::document::CadIr,
    native: &'a crate::native::SldprtNative,
    persistent_faces: &'a [crate::brep::attrib::NativeIdentity<cadmpeg_ir::ids::FaceId>],
    points: &[[f64; 3]],
) -> (super::super::tree::Timeline, super::super::typed::Typed<'a>) {
    let mut lane = EdgeLane::new().lane();
    lane.configuration = Some("0".into());
    lane.native_payload = vec![0; 512].into();
    lane.names = vec![
        hole_name_record(&lane.id, 0, 100, "Sketch1", 10),
        hole_name_record(&lane.id, 1, 300, "Hole1", 11),
    ];
    let exact = crate::resolved_features::profiles::ExactProfiles::default();
    let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
    let witnessed = crate::design_v11::Witnessed {
        patterns: &patterns,
        exact_profiles: &exact,
    };
    project_hole(
        ir,
        &native.feature_histories,
        lane,
        persistent_faces,
        witnessed,
        std::collections::HashMap::new(),
        Position::Spatial { points },
        "Sketch1",
    )
}

/// A hole placed by the points of a 3D sketch takes its start face from the one
/// planar face of the stored body that holds every point: that face supplies
/// the start and the decoder charges the reading.
#[test]
fn hole_start_names_the_one_face_that_holds_every_point_of_a_3d_sketch() {
    use cadmpeg_ir::design::names::{NameKind, NativeNameValue, TopoName};
    use cadmpeg_ir::design::refs::EntityRef;

    let (ir, native) = hole_case_setup(HOLE_KEYWORDS, POINT_HOLE_CLASSES);
    let faces = walked_face_identities(&ir);
    let (timeline, typed) = point_hole(&ir, &native, &faces, &[[0.0, 0.0, 0.0]]);
    let feature = timeline_feature(&timeline, "Hole1");
    let Picks::Named(picks) = &hole1(&timeline)
        .start
        .as_ref()
        .expect("the face that holds the point supplies the start")
        .picks
    else {
        panic!("named pick")
    };
    let [pick] = picks.as_slice() else {
        panic!("one pick")
    };
    assert!(matches!(
        &pick.target,
        PickTarget::Entity(TopoName::Generated {
            kind: NameKind::Face,
            ..
        })
    ));
    let Some(native_name) = &pick.native else {
        panic!("the face's stored list names the pick")
    };
    let NativeNameValue::Integers(values) = &native_name.value else {
        panic!("integer hop")
    };
    assert_eq!(
        values,
        &faces[0]
            .values
            .iter()
            .copied()
            .map(i64::from)
            .collect::<Vec<_>>()
    );
    let face = EntityRef::Face(ir.geometry.faces[0].id.clone());
    assert_eq!(pick.resolved.as_deref(), Some(std::slice::from_ref(&face)));
    let note = noted(
        &typed.operations,
        crate::loss::SldprtLossCode::DesignHoleStartPointFace,
    )
    .expect("the point face is charged");
    assert!(note.message.contains(feature.id.as_str()));
}

/// Two faces of the stored body hold the points of the 3D sketch, and the
/// decoder names neither.
#[test]
fn hole_start_keeps_no_face_where_two_hold_the_points_of_a_3d_sketch() {
    use crate::test_support::parasolid::{triangle_sheet, Triangle};

    let body = triangle_sheet(&[
        Triangle::at(10, [0.0, 0.0, 0.0]),
        Triangle::at(120, [0.5, 0.5, 0.0]),
    ])
    .stream_body();
    let (ir, native) = hole_case_setup_on_body(HOLE_KEYWORDS, POINT_HOLE_CLASSES, &body);
    let faces = walked_face_identities(&ir);
    let (timeline, typed) = point_hole(&ir, &native, &faces, &[[0.0, 0.0, 0.0]]);
    let feature = timeline_feature(&timeline, "Hole1");
    assert!(hole1(&timeline).start.is_none());
    assert!(unread(feature, &typed).contains("the start face of a hole"));
}

/// The one face of the stored body lies off the point of the 3D sketch.
#[test]
fn hole_start_keeps_no_face_off_the_points_of_a_3d_sketch() {
    let (ir, native) = hole_case_setup(HOLE_KEYWORDS, POINT_HOLE_CLASSES);
    let faces = walked_face_identities(&ir);
    let (timeline, typed) = point_hole(&ir, &native, &faces, &[[0.0, 0.0, 25.0]]);
    let feature = timeline_feature(&timeline, "Hole1");
    assert!(hole1(&timeline).start.is_none());
    assert!(unread(feature, &typed).contains("the start face of a hole"));
}

/// A 3D sketch that states two points on one face names that face, and a second
/// point off it leaves the start unread.
#[test]
fn hole_start_reads_every_point_of_the_3d_sketch() {
    let (ir, native) = hole_case_setup(HOLE_KEYWORDS, POINT_HOLE_CLASSES);
    let faces = walked_face_identities(&ir);
    let (timeline, _) = point_hole(&ir, &native, &faces, &[[0.0, 0.0, 0.0], [0.4, 0.4, 0.0]]);
    assert!(hole1(&timeline).start.is_some());
    let (timeline, _) = point_hole(&ir, &native, &faces, &[[0.0, 0.0, 0.0], [0.0, 0.0, 25.0]]);
    assert!(hole1(&timeline).start.is_none());
}

/// The one face that holds the points is named by a feature after the hole.
#[test]
fn hole_start_keeps_no_face_a_feature_after_the_hole_made() {
    let (ir, native) = hole_case_setup(HOLE_KEYWORDS, POINT_HOLE_CLASSES);
    let faces = vec![crate::brep::attrib::NativeIdentity {
        target: ir.geometry.faces[0].id.clone(),
        values: vec![74, 11, 1_500_000_000, 0, 3],
    }];
    let (timeline, typed) = point_hole(&ir, &native, &faces, &[[0.0, 0.0, 0.0]]);
    let feature = timeline_feature(&timeline, "Hole1");
    assert!(hole1(&timeline).start.is_none());
    assert!(unread(feature, &typed).contains("the start face of a hole"));
}

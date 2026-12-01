//! Resource admission on the hole-axis projection route.

use super::{cylinder, lane_with_position_reference, model_hole, native_history};
use crate::records::{FeatureSource, SketchInputEntity, SketchInputKind};
use crate::resolved_features::holes::{project_hole_axes, HoleTopology};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation, SketchFeatureBinding};
use cadmpeg_ir::geometry::Surface;
use cadmpeg_ir::sketches::SketchId;

fn topology(surfaces: &[Surface]) -> HoleTopology<'_> {
    HoleTopology {
        surfaces,
        faces: &[],
        loops: &[],
        coedges: &[],
        edges: &[],
        vertices: &[],
        points: &[],
    }
}

#[test]
fn hole_position_axes_refuse_nesting_limit() {
    let mut history = native_history();
    let mut position = history.features[0].clone();
    position.id = "native-position".into();
    position.source_id = FeatureSource::from_value(12);
    position.ordinal = 1;
    position.xml_tag = "Sketch".into();
    position.kind = "Sketch".into();
    position.input_class = Some("moProfileFeature_c".into());
    history.features.push(position);
    let mut lane = lane_with_position_reference(12);
    for (ordinal, x) in [(0, -0.005), (1, 0.005)] {
        let mut marker = SketchInputEntity::new(
            format!("position-{ordinal}"),
            "lane",
            ordinal,
            u64::from(ordinal),
            SketchInputKind::Arc,
        )
        .with_test_identity(Some(ordinal + 1), None);
        marker.feature_ref = Some("native-position".into());
        marker.coordinates_m = cadmpeg_ir::units::FiniteVector::new([x, 0.0]);
        lane.sketch_entities.push(marker);
    }
    let surfaces = [cylinder(0, -5.0), cylinder(1, 5.0)];
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&lane.native_payload, &arena, &DecodePolicy::service())
            .unwrap();
    let mut features = [model_hole()];
    let read_nodes = crate::test_support::design_read::nodes(&features);
    project_hole_axes(
        &ctx,
        &mut features,
        &read_nodes,
        &[],
        &topology(&surfaces),
        std::slice::from_ref(&history),
        std::slice::from_ref(&lane),
    )
    .unwrap();
    assert!(matches!(features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Hole { placements: Some(placements), .. }) if placements.len() == 2));
    let mut policy = DecodePolicy::default();
    policy.limits.max_recursion_depth = 2;
    let (limited, _) =
        DecodeContext::from_root_bytes(&lane.native_payload, &arena, &policy).unwrap();
    let read_nodes = crate::test_support::design_read::nodes(&[model_hole()]);
    let error = project_hole_axes(
        &limited,
        &mut [model_hole()],
        &read_nodes,
        &[],
        &topology(&surfaces),
        std::slice::from_ref(&history),
        std::slice::from_ref(&lane),
    )
    .unwrap_err();
    assert!(matches!(error, CodecError::ResourceLimit(limit)
        if limit.dimension == ResourceDimension::RecursionDepth
            && limit.operation == "search SLDPRT congruent bore subsets"));
}

#[test]
fn bore_backed_position_projection_projects_one_point_sketch() {
    use crate::design_read::sketches::SketchGeometryDefinition;
    use crate::resolved_features::holes::{project_bore_backed_position_sketches, IdentifiedFaces};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::ids::{FaceId, ShellId, SurfaceId};
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use cadmpeg_ir::topology::{Face, Sense};

    let mut history = native_history();
    let mut position = history.features[0].clone();
    position.id = "native-position".into();
    position.source_id = FeatureSource::from_value(12);
    position.ordinal = 1;
    position.name = "Position".into();
    position.xml_tag = "Sketch".into();
    position.kind = "Sketch".into();
    position.input_class = Some("moProfileFeature_c".into());
    history.features.push(position);
    let lane = lane_with_position_reference(12);
    let hole = model_hole();
    let mut position = model_hole();
    position.id = cadmpeg_ir::features::FeatureId::mint("synthetic:test:id#position").unwrap();
    position.native_ref = Some("native-position".into());
    position.name = Some("Position".into());
    position
        .evaluation
        .set_definition(FeatureDefinition::Operation(FeatureOperation::Sketch {
            sketch: SketchFeatureBinding::Planar(None),
        }));
    let mut bore = cylinder(0, 0.0);
    bore.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
            Point3::new(2.0, 3.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .unwrap(),
    ));
    let face = Face {
        id: FaceId::mint("test:model:entity#face").unwrap(),
        shell: ShellId::mint("test:model:entity#shell").unwrap(),
        surface: bore.id.clone(),
        sense: Sense::Forward,
        loops: cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new()),
        name: None,
        color: None,
        tolerance: None,
    };
    let identities = [(
        face.id.clone(),
        crate::brep::PersistentFaceIdentity {
            feature_source_id: 7_u32.try_into().unwrap(),
            local_id: 2,
            trailing_fields: Vec::new(),
        },
    )];
    let plane = Surface {
        id: SurfaceId::mint("synthetic:test:id#plane").unwrap(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
        source_object: None,
    };
    let surfaces = [plane, bore];
    let mut features = [hole, position];
    let mut sketches = Vec::new();
    let mut entities = Vec::new();
    crate::test_support::design_read::on_nodes(&mut features, |nodes| {
        project_bore_backed_position_sketches(
            nodes,
            &mut sketches,
            &mut entities,
            &IdentifiedFaces::new(&identities, std::slice::from_ref(&face), &surfaces),
            std::slice::from_ref(&history),
            std::slice::from_ref(&lane),
        );
    });
    let expected = SketchId::mint("sldprt:model:sketch#bore:lane:1").unwrap();
    assert_eq!(sketches.len(), 1);
    assert_eq!(sketches[0].id, expected);
    assert_eq!(sketches[0].name.as_deref(), Some("Position"));
    assert_eq!(sketches[0].native_ref.as_deref(), Some("lane"));
    assert_eq!(entities.len(), 1);
    assert_eq!(entities[0].sketch, expected);
    assert!(
        matches!(entities[0].geometry.definition(), SketchGeometryDefinition::Point { position } if position.get() == Point2::new(2.0, 3.0))
    );
    assert!(matches!(
        features[1].evaluation.definition(),
        FeatureDefinition::Operation(
            FeatureOperation::Sketch { sketch: SketchFeatureBinding::Planar(Some(id)) }
        )
            if id == &expected
    ));
}

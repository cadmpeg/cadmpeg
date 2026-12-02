//! Position sketches recovered from generated bore faces.

use super::{cylinder, lane_with_position_reference, native_history};
use crate::records::FeatureSource;
use cadmpeg_ir::geometry::Surface;
use cadmpeg_ir::sketches::SketchId;

#[test]
fn bore_backed_position_projection_projects_one_point_sketch() {
    use crate::design_read::nodes::{Node, Role};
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
    let hole = Node {
        id: cadmpeg_ir::features::FeatureId::mint("synthetic:test:id#hole").unwrap(),
        name: Some("Hole".into()),
        suppressed: false,
        native_ref: "native-hole".into(),
        role: Role::Other,
        component: None,
        references: Vec::new(),
        repeats: None,
    };
    let position = Node {
        id: cadmpeg_ir::features::FeatureId::mint("synthetic:test:id#position").unwrap(),
        name: Some("Position".into()),
        suppressed: false,
        native_ref: "native-position".into(),
        role: Role::Sketch(None),
        component: None,
        references: Vec::new(),
        repeats: None,
    };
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
    project_bore_backed_position_sketches(
        &mut features,
        &mut sketches,
        &mut entities,
        &IdentifiedFaces::new(&identities, std::slice::from_ref(&face), &surfaces),
        std::slice::from_ref(&history),
        std::slice::from_ref(&lane),
    );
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
        &features[1].role,
        Role::Sketch(Some(id)) if id == &expected
    ));
}

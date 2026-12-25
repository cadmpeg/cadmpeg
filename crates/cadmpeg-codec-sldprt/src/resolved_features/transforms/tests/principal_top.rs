use crate::classification::PrincipalPlane;
use crate::design_read::sketches::{Sketch, SketchPlacement};
use crate::resolved_features::compact_reference_planes::principal_sketch_frame;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_test_support::ids::mint;

fn sketch() -> Sketch {
    let (origin, normal, u_axis) = principal_sketch_frame(PrincipalPlane::Top);
    Sketch {
        id: mint::<SketchId>("synthetic:test:id#top-component"),
        name: None,
        configuration: None,
        placement: SketchPlacement::try_resolved(origin, normal, u_axis).unwrap(),
        profiles: crate::design_read::sketches::SketchProfiles::default(),
        native_ref: None,
    }
}

/// The assumed-binding loss names the sketches whose frame the Top plane
/// reference gave, by the route recorded where the frame was chosen. A compact
/// sketch that a principal-plane component record placed, the unbound twin of
/// a marker sketch of the same name, is not named; nor is a recorded sketch
/// that no longer lies on the Top frame.
#[test]
fn top_plane_binding_names_only_sketches_the_plane_reference_placed() {
    use crate::resolved_features::compact_reference_planes::{PlaneBinding, PlaneBindings};
    let named = |id: &str, name: &str| Sketch {
        id: SketchId::mint(id).unwrap(),
        name: Some(name.into()),
        ..sketch()
    };
    let marker = named("sldprt:model:sketch#markers:1:7", "Sketch3");
    let twin = named("sldprt:model:sketch#compact:1:7", "Sketch3");
    let mut routes = PlaneBindings::default();
    routes.record(&marker.id, PlaneBinding::Stored);
    routes.record(&twin.id, PlaneBinding::Stored);
    assert!(routes.note(&[marker.clone(), twin.clone()]).is_none());

    let referenced = named("sldprt:model:sketch#markers:1:9", "Sketch5");
    let moved = Sketch {
        id: mint::<SketchId>("sldprt:model:sketch#markers:1:11"),
        placement: SketchPlacement::try_resolved(
            Point3::new(0.0, 4.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        ..referenced.clone()
    };
    routes.record(&referenced.id, PlaneBinding::TopReference);
    routes.record(&moved.id, PlaneBinding::TopReference);
    let note = routes
        .note(&[marker, twin, referenced, moved])
        .expect("one note");
    assert_eq!(
        note.code,
        crate::loss::SldprtLossCode::SketchPlaneBindingAssumed.kind()
    );
    assert_eq!(
        note.message,
        "1 profile sketch(es) lie on a plane the decoder assumes (sldprt-open-items.md DI-73): \
         1 lie on the Top plane (origin 0,0,0, normal +Y, u-axis +X) that their feature-input \
         plane reference names, and the B-rep of some sketches bound this way lies on another \
         principal plane (Sketch5)."
    );
}

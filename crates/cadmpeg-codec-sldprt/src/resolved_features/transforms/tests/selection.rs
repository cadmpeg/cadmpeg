//! Marker-transform selection tests.

use crate::design_read::nodes::{Node, Role};
use crate::design_read::parameters::{DimensionDisplay, Parameter, ParameterValue};
use crate::design_read::sketches::{
    Sketch, SketchEntity, SketchGeometry, SketchGeometryDefinition,
};
use crate::resolved_features::projections::bind_circular_profile_by_dimension;
use crate::resolved_features::transforms::dimensioned_circle_surface_transforms;
use crate::resolved_features::transforms::dimensioned_circle_transform;
use crate::resolved_features::transforms::unique_marker_transform;
use crate::resolved_features::transforms::Axes;
use crate::resolved_features::transforms::MarkerTransform;
use crate::resolved_features::transforms::Sign;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::Length;
use cadmpeg_test_support::ids::mint;
use std::collections::{BTreeMap, HashSet};

#[test]
fn unique_axis_swap_maps_marker_coordinates_to_profile_loci() {
    let markers = [(0, 0), (2, 1), (7, 4), (3, 9)].into_iter().collect();
    let loci = [(0, 0), (1, 2), (4, 7), (9, 3)].into_iter().collect();
    let transform = unique_marker_transform(&markers, &loci).expect("unique transform");
    assert_eq!(
        transform.axes,
        Axes::Aligned {
            swap: true,
            u: Sign::Positive,
            v: Sign::Positive
        }
    );
    assert!(markers
        .into_iter()
        .all(|point| loci.contains(&transform.apply(point).expect("required invariant"))));
}

#[test]
fn symmetric_frames_require_the_same_dimensioned_circle_set() {
    let identity = MarkerTransform {
        axes: Axes::Aligned {
            swap: false,
            u: Sign::Positive,
            v: Sign::Positive,
        },
        translation: (0, 0),
    };
    let swap = MarkerTransform {
        axes: Axes::Aligned {
            swap: true,
            u: Sign::Positive,
            v: Sign::Positive,
        },
        ..identity
    };
    assert_eq!(
        dimensioned_circle_transform(
            &[swap, identity],
            &[
                (
                    (10, 20),
                    crate::resolved_features::grid::GridCoordinate::Cell(5)
                ),
                (
                    (20, 10),
                    crate::resolved_features::grid::GridCoordinate::Cell(5)
                )
            ]
        ),
        Some(identity)
    );
    assert_eq!(
        dimensioned_circle_transform(
            &[identity, swap],
            &[
                (
                    (10, 20),
                    crate::resolved_features::grid::GridCoordinate::Cell(5)
                ),
                (
                    (20, 10),
                    crate::resolved_features::grid::GridCoordinate::Cell(7)
                )
            ]
        ),
        None
    );
}

#[test]
fn cylinder_centers_resolve_dimensioned_circle_frame() {
    let sketch = Sketch {
        id: mint::<SketchId>("synthetic:test:id#sketch"),
        name: None,
        configuration: None,
        placement: crate::design_read::sketches::SketchPlacement::try_resolved(
            Point3::new(20.0, 20.0, 0.0),
            Vector3::new(-1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        )
        .unwrap(),
        profiles: crate::design_read::sketches::SketchProfiles::default(),
        native_ref: None,
    };
    let circles =
        [((6, 14), 3), ((14, 14), 3), ((14, 7), 3), ((6, 7), 3)].map(|(center, radius)| {
            (
                center,
                crate::resolved_features::grid::GridCoordinate::Cell(radius),
            )
        });
    let surfaces = [(14.0, -6.0), (14.0, -14.0), (7.0, -14.0), (7.0, -6.0)]
        .into_iter()
        .enumerate()
        .map(|(index, (y, z))| Surface {
            id: SurfaceId::mint(format!("test:model:entity#cylinder-{index}"))
                .expect("identity grammar"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                    Point3::new(19.5, y, z),
                    Vector3::new(1.0, 0.0, 0.0),
                    Vector3::new(0.0, 1.0, 0.0),
                    3.0,
                )
                .unwrap(),
            )),
            source_object: None,
        })
        .collect::<Vec<_>>();
    let candidates = dimensioned_circle_surface_transforms(&sketch, &surfaces, &circles, 1.0);
    let transform =
        dimensioned_circle_transform(&candidates, &circles).expect("required invariant");
    let transformed = circles
        .iter()
        .map(|(center, _)| transform.apply(*center).expect("required invariant"))
        .collect::<HashSet<_>>();
    assert_eq!(
        transformed,
        HashSet::from([(-6, -6), (-14, -6), (-14, -13), (-6, -13)])
    );
}

#[test]
fn circular_profile_binds_by_unique_diameter_signature() {
    let sketch_id = mint::<SketchId>("synthetic:test:id#circle-profile");
    let entity_id = mint::<SketchEntityId>("synthetic:test:id#circle");
    let feature = |id: &str, name: &str, sketch| Node {
        id: FeatureId::mint(id).expect("identity grammar"),
        name: Some(name.into()),
        suppressed: false,
        native_ref: format!("native-{id}"),
        role: Role::Sketch(sketch),
        references: Vec::new(),
        repeats: None,
    };
    let mut features = vec![
        feature("synthetic:test:id#first", "Sketch1", None),
        feature(
            "synthetic:test:id#second",
            "Sketch2",
            Some(sketch_id.clone()),
        ),
    ];
    let parameter = |id: &str, owner: &str, diameter: f64| Parameter {
        id: ParameterId::mint(id).expect("identity grammar"),
        owner: Some(FeatureId::mint(owner).expect("identity grammar")),
        ordinal: 0,
        name: "D1".into(),
        expression: format!("<MOD-DIAM>{diameter}"),
        display: Some(DimensionDisplay::Diameter),
        value: Some(ParameterValue::Length(Length::new(diameter).unwrap())),
        dependencies: Vec::new(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    };
    let parameters = [
        parameter(
            "synthetic:test:id#first-diameter",
            "synthetic:test:id#first",
            4.0,
        ),
        parameter(
            "synthetic:test:id#second-diameter",
            "synthetic:test:id#second",
            5.0,
        ),
    ];
    let mut sketches = [Sketch {
        id: sketch_id.clone(),
        name: Some("Sketch2".into()),
        configuration: None,
        placement: crate::design_read::sketches::SketchPlacement::try_resolved(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        profiles: crate::design_read::sketches::SketchProfiles::try_from(vec![vec![
            crate::design_read::sketches::SketchEntityUse {
                entity: entity_id.clone(),
                reversed: false,
            },
        ]])
        .unwrap(),
        native_ref: None,
    }];
    let entities = [SketchEntity::new(
        entity_id,
        sketch_id.clone(),
        SketchGeometry::try_from(SketchGeometryDefinition::Circle {
            center: Point2::new(0.0, 0.0),
            radius: Length::new(2.0).unwrap(),
        })
        .unwrap(),
    )];

    bind_circular_profile_by_dimension(
        &mut features,
        &mut sketches,
        &entities,
        &parameters,
        |_| true,
    );

    assert!(matches!(&features[0].role, Role::Sketch(Some(id)) if id == &sketch_id));
    assert!(matches!(&features[1].role, Role::Sketch(None)));
    assert_eq!(sketches[0].name.as_deref(), Some("Sketch1"));
}

#[test]
fn dimensioned_circle_matching_keeps_large_radius_identity() {
    use crate::resolved_features::grid::GridCoordinate;

    let sketch = crate::design_read::sketches::Sketch {
        id: mint::<cadmpeg_ir::design::ids::SketchId>("test:model:sketch#large-radius"),
        name: None,
        configuration: None,
        native_ref: None,
        placement: crate::design_read::sketches::SketchPlacement::try_resolved(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        profiles: crate::design_read::sketches::SketchProfiles::default(),
    };
    let surface = Surface {
        id: mint::<SurfaceId>("test:model:surface#large-cylinder"),
        source_object: None,
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2e20,
            )
            .unwrap(),
        )),
    };
    let circles = [((0, 0), GridCoordinate::new(1e20, 1.0))];
    assert!(dimensioned_circle_surface_transforms(&sketch, &[surface], &circles, 1.0).is_empty());
}

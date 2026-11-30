use super::dimension_nominal;
use super::entity;
use super::length;
use super::reference;
use super::semantic_root;
use crate::swift::approximately_equal;
use crate::swift::decode_rendered_utf16;
use crate::swift::enrich_implicit_nominals;
use crate::swift::pmi_id;
use crate::swift::project;
use crate::swift::project_with_topology;
use crate::swift::rendered_nominal;
use crate::swift::rendered_projections;
use crate::swift::unique_diameter;
use crate::swift::Entity;
use crate::swift::Reference;
use crate::swift::RelatedObject;
use crate::swift::RenderedDimension;
use crate::swift::RenderedDimensionKind;
use crate::swift::ROOT_CLASS;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::design::parameter::{Deviations, Tolerance as DimensionTolerance};
use cadmpeg_ir::pmi::PmiAnnotation;
use cadmpeg_ir::pmi::PmiDefinition;
use cadmpeg_ir::pmi::PmiDimensionKind as DimensionKind;
use cadmpeg_ir::pmi::PmiQuantity;

fn assert_dimension_kind(annotations: &[PmiAnnotation], id: &str, expected: &DimensionKind) {
    let annotation = annotations
        .iter()
        .find(|annotation| annotation.id == pmi_id(id).unwrap())
        .expect("dimension annotation");
    let PmiDefinition::Dimension(dimension) = &annotation.definition else {
        panic!("dimension definition")
    };
    assert_eq!((&dimension.dimension), expected);
}

#[test]
fn approximate_measurement_refuses_nonfinite_values() {
    for value in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
        assert!(!approximately_equal(value, 1.0));
        assert!(!approximately_equal(1.0, value));
        assert!(!approximately_equal(value, value));
    }
}

fn cylinder_with_radius(radius: f64) -> Entity {
    let mut cylinder = entity("GdtCylinder");
    let mut geometry = Entity {
        class: "PrizMetrik.Geometry.GeoCylinder".into(),
        ..Entity::default()
    };
    geometry.doubles.insert("R".into(), radius);
    geometry.doubles.insert("I".into(), 0.0);
    geometry.doubles.insert("J".into(), 0.0);
    geometry.doubles.insert("K".into(), 1.0);
    cylinder.related.push(RelatedObject {
        name: "NomCylinder".into(),
        class: geometry.class.clone(),
        entity: geometry,
    });
    cylinder
}

fn cylinder_with_radius_and_depth(radius: f64, depth: f64) -> Entity {
    let mut cylinder = cylinder_with_radius(radius);
    for (name, z) in [("NomTop", depth), ("NomBottom", 0.0)] {
        let mut plane = Entity {
            class: "PrizMetrik.Geometry.GeoPlane".into(),
            ..Entity::default()
        };
        plane.doubles.insert("X".into(), 0.0);
        plane.doubles.insert("Y".into(), 0.0);
        plane.doubles.insert("Z".into(), z);
        cylinder.related.push(RelatedObject {
            name: name.into(),
            class: plane.class.clone(),
            entity: plane,
        });
    }
    cylinder
}

fn cone_with_angle_and_top(angle: f64, top: f64) -> Entity {
    let mut cone = entity("GdtCone");
    let mut geometry = Entity {
        class: "PrizMetrik.Geometry.GeoCone".into(),
        ..Entity::default()
    };
    for (name, value) in [
        ("FullAngle", angle),
        ("I", 0.0),
        ("J", 0.0),
        ("K", 1.0),
        ("X", 0.0),
        ("Y", 0.0),
        ("Z", 0.0),
    ] {
        geometry.doubles.insert(name.into(), value);
    }
    cone.related.push(RelatedObject {
        name: "NomCone".into(),
        class: geometry.class.clone(),
        entity: geometry,
    });
    let mut plane = Entity {
        class: "PrizMetrik.Geometry.GeoPlane".into(),
        ..Entity::default()
    };
    for (name, value) in [
        ("I", 0.0),
        ("J", 0.0),
        ("K", -1.0),
        ("X", 0.0),
        ("Y", 0.0),
        ("Z", top),
    ] {
        plane.doubles.insert(name.into(), value);
    }
    cone.related.push(RelatedObject {
        name: "NomTop".into(),
        class: plane.class.clone(),
        entity: plane,
    });
    cone
}

fn plane_with_origin(origin_z: f64) -> Entity {
    let mut feature = entity("GdtPlane");
    let mut plane = Entity {
        class: "PrizMetrik.Geometry.GeoPlane".into(),
        ..Entity::default()
    };
    for (name, value) in [
        ("I", 0.0),
        ("J", 0.0),
        ("K", 1.0),
        ("X", 5.0),
        ("Y", 0.0),
        ("Z", 0.0),
    ] {
        plane.doubles.insert(name.into(), value);
    }
    feature.related.push(RelatedObject {
        name: "NomPlane".into(),
        class: plane.class.clone(),
        entity: plane,
    });
    let mut origin = Entity {
        class: "PrizMetrik.Geometry.GeoPoint".into(),
        ..Entity::default()
    };
    for (name, value) in [("X", 0.0), ("Y", 0.0), ("Z", origin_z)] {
        origin.doubles.insert(name.into(), value);
    }
    feature.related.push(RelatedObject {
        name: "NomOrigin".into(),
        class: origin.class.clone(),
        entity: origin,
    });
    feature
}

fn plane_at(point: [f64; 3], normal: [f64; 3]) -> Entity {
    let mut feature = entity("GdtPlane");
    let mut plane = Entity {
        class: "PrizMetrik.Geometry.GeoPlane".into(),
        ..Entity::default()
    };
    for (name, value) in ["X", "Y", "Z"].into_iter().zip(point) {
        plane.doubles.insert(name.into(), value);
    }
    for (name, value) in ["I", "J", "K"].into_iter().zip(normal) {
        plane.doubles.insert(name.into(), value);
    }
    feature.related.push(RelatedObject {
        name: "NomPlane".into(),
        class: plane.class.clone(),
        entity: plane,
    });
    feature
}

fn cylinder_at(point: [f64; 3], axis: [f64; 3]) -> Entity {
    let mut feature = cylinder_with_radius(3.0);
    let cylinder = &mut feature
        .related
        .first_mut()
        .expect("nominal cylinder")
        .entity;
    for (name, value) in ["X", "Y", "Z"].into_iter().zip(point) {
        cylinder.doubles.insert(name.into(), value);
    }
    for (name, value) in ["I", "J", "K"].into_iter().zip(axis) {
        cylinder.doubles.insert(name.into(), value);
    }
    feature
}

fn distance_annotation(first: Reference, second: Reference, direction: [f64; 3]) -> Entity {
    let mut annotation = entity("GdtDistanceBetween");
    annotation.doubles.insert("Nominal".into(), 0.0);
    annotation.doubles.insert("MinusTolerance".into(), -0.5);
    annotation.doubles.insert("PlusTolerance".into(), 0.5);
    annotation.doubles.insert("LowerLimit".into(), 0.0);
    annotation.doubles.insert("UpperLimit".into(), 0.0);
    annotation.integers.insert("ComputeAnswerBy".into(), 0);
    annotation.integers.insert("Dimension".into(), 0);
    annotation.integers.insert("Direction".into(), 4);
    annotation.integers.insert("NormalTo".into(), 1);
    annotation.features.references = vec![first, second];
    let mut transform = Entity {
        class: "PrizMetrik.Geometry.GeoTransform".into(),
        ..Entity::default()
    };
    for (name, value) in [
        ("R1C1", 1.0),
        ("R1C2", 0.0),
        ("R1C3", 0.0),
        ("R2C1", 0.0),
        ("R2C2", 1.0),
        ("R2C3", 0.0),
        ("R3C1", 0.0),
        ("R3C2", 0.0),
        ("R3C3", 1.0),
        ("X", 0.0),
        ("Y", 0.0),
        ("Z", 0.0),
    ] {
        transform.doubles.insert(name.into(), value);
    }
    annotation.related.push(RelatedObject {
        name: "NominalTransform".into(),
        class: transform.class.clone(),
        entity: transform,
    });
    let mut vector = Entity {
        class: "PrizMetrik.Geometry.GeoUnitVector".into(),
        ..Entity::default()
    };
    for (name, value) in ["I", "J", "K"].into_iter().zip(direction) {
        vector.doubles.insert(name.into(), value);
    }
    annotation.related.push(RelatedObject {
        name: "DirectionVector".into(),
        class: vector.class.clone(),
        entity: vector,
    });
    annotation
}

fn feature_with_nominal_measurement(
    feature_class: &str,
    object_name: &str,
    geometry_class: &str,
    field: &str,
    value: f64,
) -> Entity {
    let mut feature = entity(feature_class);
    let mut geometry = Entity {
        class: format!("PrizMetrik.Geometry.{geometry_class}"),
        ..Entity::default()
    };
    geometry.doubles.insert(field.into(), value);
    feature.related.push(RelatedObject {
        name: object_name.into(),
        class: geometry.class.clone(),
        entity: geometry,
    });
    feature
}

#[test]
fn rendered_diameter_resolves_rounded_applied_geometry() {
    let mut root = semantic_root();
    *root.features.entities.get_mut(1).expect("first cylinder") = cylinder_with_radius(1.984_375);
    *root.features.entities.get_mut(2).expect("second cylinder") = cylinder_with_radius(1.984_375);
    let diameter = root.annotations.entities.get_mut(2).expect("diameter");
    diameter
        .integers
        .insert("BlockToleranceDecimalPlaces".into(), 3);
    diameter.doubles.insert("MinusTolerance".into(), 0.0);
    diameter.doubles.insert("PlusTolerance".into(), 0.0);
    diameter.doubles.insert("LowerLimit".into(), 3.8);
    diameter.doubles.insert("UpperLimit".into(), 4.1);
    let displayed = [RenderedDimension {
        kind: RenderedDimensionKind::Diameter,
        value: cadmpeg_ir::scalar::PositiveReal::new(0.156).unwrap(),
        decimal_places: 3,
    }];
    let mut annotations = project(&root);
    enrich_implicit_nominals(&root, &displayed, &mut annotations);
    let diameter = annotations
        .iter()
        .find(|annotation| annotation.name.as_deref() == Some("Diameter 1"))
        .expect("diameter annotation");
    let PmiDefinition::Dimension(relation) = &diameter.definition else {
        panic!("dimension definition");
    };
    let nominal = relation.literal_nominal().expect("dimension nominal");
    let Some(DimensionTolerance::Deviations(Deviations {
        lower: lower_deviation,
        upper: upper_deviation,
    })) = relation.tolerance.as_ref()
    else {
        panic!("dimension tolerance");
    };
    assert!(approximately_equal(nominal.value.get(), 3.962_4));
    assert!(approximately_equal(lower_deviation.get(), -0.162_4));
    assert!(approximately_equal(upper_deviation.get(), 0.137_6));

    root.annotations
        .entities
        .get_mut(2)
        .expect("diameter")
        .features
        .references = vec![reference("FP", "GdtPattern")];
    let mut annotations = project(&root);
    enrich_implicit_nominals(&root, &displayed, &mut annotations);
    let diameter = annotations
        .iter()
        .find(|annotation| annotation.name.as_deref() == Some("Diameter 1"))
        .expect("diameter annotation");
    let PmiDefinition::Dimension(relation) = &diameter.definition else {
        panic!("dimension definition");
    };
    let nominal = relation.literal_nominal().expect("dimension nominal");
    assert!(approximately_equal(nominal.value.get(), 3.962_4));
}

#[test]
fn conflicting_pattern_sizes_do_not_resolve_a_nominal() {
    let mut root = semantic_root();
    *root.features.entities.get_mut(1).expect("first cylinder") = cylinder_with_radius(2.5);
    *root.features.entities.get_mut(2).expect("second cylinder") = cylinder_with_radius(3.0);
    let diameter = root.annotations.entities.get_mut(2).expect("diameter");
    diameter
        .integers
        .insert("BlockToleranceDecimalPlaces".into(), 1);
    diameter.features.references = vec![reference("FP", "GdtPattern")];
    let mut annotations = project(&root);
    enrich_implicit_nominals(
        &root,
        &[RenderedDimension {
            kind: RenderedDimensionKind::Diameter,
            value: cadmpeg_ir::scalar::PositiveReal::new(5.0).unwrap(),
            decimal_places: 1,
        }],
        &mut annotations,
    );
    assert_eq!(dimension_nominal(&annotations, "A30"), None);
}

#[test]
fn numerically_equivalent_pattern_sizes_supply_diameter_without_rendered_text() {
    let mut root = semantic_root();
    *root.features.entities.get_mut(1).expect("first cylinder") = cylinder_with_radius(2.5);
    *root.features.entities.get_mut(2).expect("second cylinder") =
        cylinder_with_radius(2.500_002_5);
    root.annotations
        .entities
        .get_mut(2)
        .expect("diameter")
        .features
        .references = vec![reference("FP", "GdtPattern")];
    let mut annotations = project(&root);
    enrich_implicit_nominals(&root, &[], &mut annotations);
    let PmiDefinition::Dimension(relation) = &annotations
        .iter()
        .find(|annotation| annotation.id == pmi_id("A30").unwrap())
        .expect("pattern diameter")
        .definition
    else {
        panic!("dimension definition");
    };
    let nominal = relation.literal_nominal().expect("dimension nominal");
    assert_eq!(nominal, length(5.0).expect("finite length"));
}

#[test]
fn diameter_equivalence_does_not_merge_distinct_sizes() {
    assert_eq!(unique_diameter([10.0, 10.000_005].into_iter()), Some(10.0));
    assert_eq!(unique_diameter([10.0, 10.000_02].into_iter()), None);
}

#[test]
fn empty_pattern_does_not_bind_an_unrelated_rendered_diameter() {
    let mut root = semantic_root();
    root.features
        .entities
        .first_mut()
        .and_then(|pattern| pattern.related.first_mut())
        .expect("pattern members")
        .entity
        .related
        .clear();
    root.annotations
        .entities
        .get_mut(2)
        .expect("diameter")
        .features
        .references = vec![reference("FP", "GdtPattern")];

    let mut annotations = project(&root);
    enrich_implicit_nominals(
        &root,
        &[RenderedDimension {
            kind: RenderedDimensionKind::Diameter,
            value: cadmpeg_ir::scalar::PositiveReal::new(0.25).unwrap(),
            decimal_places: 3,
        }],
        &mut annotations,
    );
    assert_eq!(dimension_nominal(&annotations, "A30"), None);
}

#[test]
fn counterbore_pattern_supplies_distinct_hole_diameter() {
    let mut root = semantic_root();
    *root
        .features
        .entities
        .get_mut(1)
        .expect("counterbore cylinder") = cylinder_with_radius(5.0);
    *root.features.entities.get_mut(2).expect("hole cylinder") = cylinder_with_radius(3.0);
    root.annotations
        .entities
        .get_mut(2)
        .expect("diameter")
        .features
        .references = vec![reference("FP", "GdtPattern")];

    let mut counterbore = entity("GdtCounterBore");
    counterbore.doubles.insert("Nominal".into(), 0.0);
    counterbore.features.references = vec![
        reference("FP", "GdtPattern"),
        reference("F20", "GdtCylinder"),
    ];
    root.annotations
        .references
        .push(reference("A50", "GdtCounterBore"));
    root.annotations.entities.push(counterbore);

    let mut annotations = project(&root);
    enrich_implicit_nominals(&root, &[], &mut annotations);
    let PmiDefinition::Dimension(relation) = &annotations
        .iter()
        .find(|annotation| annotation.id == pmi_id("A30").unwrap())
        .expect("pattern diameter")
        .definition
    else {
        panic!("dimension definition");
    };
    let nominal = relation.literal_nominal().expect("dimension nominal");
    assert_eq!(nominal, length(6.0).expect("finite length"));
}

#[test]
fn unrelated_counterbore_size_does_not_select_a_pattern_diameter() {
    let mut root = semantic_root();
    *root.features.entities.get_mut(1).expect("first cylinder") = cylinder_with_radius(5.0);
    *root.features.entities.get_mut(2).expect("second cylinder") = cylinder_with_radius(3.0);
    root.annotations
        .entities
        .get_mut(2)
        .expect("diameter")
        .features
        .references = vec![reference("FP", "GdtPattern")];
    root.features
        .references
        .push(reference("FCB", "GdtCylinder"));
    root.features.entities.push(cylinder_with_radius(4.0));

    let mut counterbore = entity("GdtCounterBore");
    counterbore.doubles.insert("Nominal".into(), 0.0);
    counterbore.features.references = vec![
        reference("FP", "GdtPattern"),
        reference("FCB", "GdtCylinder"),
    ];
    root.annotations
        .references
        .push(reference("A50", "GdtCounterBore"));
    root.annotations.entities.push(counterbore);

    let mut annotations = project(&root);
    enrich_implicit_nominals(&root, &[], &mut annotations);
    assert_eq!(dimension_nominal(&annotations, "A30"), None);
}

#[test]
fn direct_cylinder_and_sphere_supply_diameter_without_rendered_text() {
    let mut root = semantic_root();
    *root.features.entities.get_mut(1).expect("direct cylinder") = cylinder_with_radius(17.5);
    root.annotations
        .entities
        .get_mut(2)
        .expect("diameter annotation")
        .integers
        .insert("Type".into(), 3);
    let mut annotations = project(&root);
    enrich_implicit_nominals(&root, &[], &mut annotations);
    assert_dimension_kind(&annotations, "A30", &DimensionKind::Diameter);
    let PmiDefinition::Dimension(relation) = &annotations
        .iter()
        .find(|annotation| annotation.id == pmi_id("A30").unwrap())
        .expect("direct diameter")
        .definition
    else {
        panic!("dimension definition");
    };
    let nominal = relation.literal_nominal().expect("dimension nominal");
    assert_eq!(nominal, length(35.0).expect("finite length"));

    *root.features.entities.get_mut(1).expect("direct sphere") =
        feature_with_nominal_measurement("GdtSphere", "NomSphere", "GeoSphere", "R", 15.875);
    root.features
        .references
        .get_mut(1)
        .expect("direct feature reference")
        .class = "PrizMetrik.GdtAnalysis.GdtSphere,gdtanalysis.net".into();
    root.annotations
        .entities
        .get_mut(2)
        .and_then(|diameter| diameter.features.references.first_mut())
        .expect("diameter feature reference")
        .class = "PrizMetrik.GdtAnalysis.GdtSphere,gdtanalysis.net".into();
    let mut annotations = project(&root);
    enrich_implicit_nominals(&root, &[], &mut annotations);
    assert_dimension_kind(&annotations, "A30", &DimensionKind::SphericalDiameter);
    let PmiDefinition::Dimension(relation) = &annotations
        .iter()
        .find(|annotation| annotation.id == pmi_id("A30").unwrap())
        .expect("direct diameter")
        .definition
    else {
        panic!("dimension definition");
    };
    let nominal = relation.literal_nominal().expect("dimension nominal");
    assert_eq!(nominal, length(31.75).expect("finite length"));

    *root.features.entities.get_mut(2).expect("mixed cylinder") = cylinder_with_radius(15.875);
    root.annotations
        .entities
        .get_mut(2)
        .expect("diameter annotation")
        .features
        .references
        .push(reference("F21", "GdtCylinder"));
    let mut annotations = project(&root);
    enrich_implicit_nominals(&root, &[], &mut annotations);
    assert_dimension_kind(&annotations, "A30", &DimensionKind::Diameter);

    root.annotations
        .entities
        .get_mut(2)
        .expect("diameter annotation")
        .features
        .references = vec![reference("FP", "GdtPattern")];
    let mut annotations = project(&root);
    enrich_implicit_nominals(&root, &[], &mut annotations);
    assert_dimension_kind(&annotations, "A30", &DimensionKind::Diameter);
}

#[test]
fn unresolved_spherical_diameter_nominal_is_reported() {
    let mut root = Entity {
        class: ROOT_CLASS.into(),
        ..Entity::default()
    };
    root.features.references.push(reference("F30", "GdtSphere"));
    root.features.entities.push(entity("GdtSphere"));

    let mut diameter = entity("GdtDiameter");
    diameter.doubles.insert("Nominal".into(), 0.0);
    diameter
        .features
        .references
        .push(reference("F30", "GdtSphere"));
    root.annotations
        .references
        .push(reference("A30", "GdtDiameter"));
    root.annotations.entities.push(diameter);

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("empty test root fits policy");
    let projection =
        project_with_topology(&ctx, &root, None, &[]).expect("spherical PMI projection");
    assert_dimension_kind(
        &projection.annotations,
        "A30",
        &DimensionKind::SphericalDiameter,
    );
    assert_eq!(dimension_nominal(&projection.annotations, "A30"), None);

    let mut losses = Vec::new();
    projection.append_losses(&mut losses);
    assert_eq!(
        losses
            .iter()
            .filter(|loss| {
                loss.code == crate::loss::SldprtLossCode::PmiSwiftImplicitNominalUnresolved.kind()
            })
            .count(),
        1,
        "unresolved spherical diameter nominal is reported"
    );
}

#[test]
fn conflicting_rendered_units_do_not_resolve_a_nominal() {
    assert_eq!(
        rendered_nominal(
            cadmpeg_ir::scalar::PositiveReal::new(5.0).unwrap(),
            1,
            RenderedDimensionKind::Diameter,
            &[
                RenderedDimension {
                    kind: RenderedDimensionKind::Diameter,
                    value: cadmpeg_ir::scalar::PositiveReal::new(5.0).unwrap(),
                    decimal_places: 1,
                },
                RenderedDimension {
                    kind: RenderedDimensionKind::Diameter,
                    value: cadmpeg_ir::scalar::PositiveReal::new(0.2).unwrap(),
                    decimal_places: 1,
                },
            ],
        ),
        None
    );
}

#[test]
fn directional_plane_distance_supplies_location_nominal() {
    let mut root = semantic_root();
    root.features.references.push(reference("FL1", "GdtPlane"));
    root.features
        .entities
        .push(plane_at([3.0, 4.0, 5.0], [0.0, 0.0, 1.0]));
    root.features.references.push(reference("FL2", "GdtPlane"));
    root.features
        .entities
        .push(plane_at([8.0, 9.0, 25.0], [0.0, 0.0, 1.0]));
    root.annotations
        .references
        .push(reference("A50", "GdtDistanceBetween"));
    root.annotations.entities.push(distance_annotation(
        reference("FL1", "GdtPlane"),
        reference("FL2", "GdtPlane"),
        [0.0, 0.0, -1.0],
    ));

    let mut annotations = project(&root);
    enrich_implicit_nominals(&root, &[], &mut annotations);
    let PmiDefinition::Dimension(relation) = &annotations
        .iter()
        .find(|annotation| annotation.id == pmi_id("A50").unwrap())
        .expect("location dimension")
        .definition
    else {
        panic!("dimension definition");
    };
    let nominal = relation.literal_nominal().expect("dimension nominal");
    let Some(DimensionTolerance::Deviations(Deviations {
        lower: lower_deviation,
        upper: upper_deviation,
    })) = relation.tolerance.as_ref()
    else {
        panic!("dimension tolerance");
    };
    assert_eq!(nominal, length(20.0).expect("finite length"));
    assert_eq!(lower_deviation.get(), -0.5);
    assert_eq!(upper_deviation.get(), 0.5);

    *root.features.entities.last_mut().expect("second plane") =
        plane_at([8.0, 9.0, 25.0], [1.0, 0.0, 0.0]);
    let mut annotations = project(&root);
    enrich_implicit_nominals(&root, &[], &mut annotations);
    assert_eq!(dimension_nominal(&annotations, "A50"), None);
}

#[test]
fn directional_compound_hole_axes_supply_location_nominal() {
    let mut root = semantic_root();
    for (hole_id, cylinder_id, y) in [("FH1", "FC1", 210.0), ("FH2", "FC2", 285.0)] {
        let mut hole = entity("GdtCompoundHole");
        hole.features
            .references
            .push(reference(cylinder_id, "GdtCylinder"));
        root.features
            .references
            .push(reference(hole_id, "GdtCompoundHole"));
        root.features.entities.push(hole);
        root.features
            .references
            .push(reference(cylinder_id, "GdtCylinder"));
        root.features
            .entities
            .push(cylinder_at([230.0, y, 27.0], [0.0, 0.0, 1.0]));
    }
    root.annotations
        .references
        .push(reference("A50", "GdtDistanceBetween"));
    root.annotations.entities.push(distance_annotation(
        reference("FH1", "GdtCompoundHole"),
        reference("FH2", "GdtCompoundHole"),
        [0.0, 1.0, 0.0],
    ));

    let mut annotations = project(&root);
    enrich_implicit_nominals(&root, &[], &mut annotations);
    let PmiDefinition::Dimension(relation) = &annotations
        .iter()
        .find(|annotation| annotation.id == pmi_id("A50").unwrap())
        .expect("hole-axis location")
        .definition
    else {
        panic!("dimension definition");
    };
    let nominal = relation.literal_nominal().expect("dimension nominal");
    assert_eq!(nominal, length(75.0).expect("finite length"));
}

#[test]
fn closed_slot_end_feature_supplies_length_location_nominal() {
    let mut root = semantic_root();
    root.features
        .references
        .push(reference("FSC", "GdtCylinder"));
    root.features
        .entities
        .push(cylinder_at([38.1, 3.037_84, -95.25], [0.0, 1.0, 0.0]));
    root.features
        .entities
        .last_mut()
        .and_then(|cylinder| cylinder.related.first_mut())
        .expect("nominal cylinder")
        .entity
        .doubles
        .insert("R".into(), 3.175);
    let mut slot = entity("GdtCompoundClosedSlot3D");
    slot.features
        .references
        .push(reference("FSC", "GdtCylinder"));
    let mut geometry = Entity {
        class: "PrizMetrik.Geometry.GeoClosedSlot".into(),
        ..Entity::default()
    };
    for (name, value) in [
        ("I", 0.0),
        ("J", -1.0),
        ("K", 0.0),
        ("LongitudeI", -1.0),
        ("LongitudeJ", 0.0),
        ("LongitudeK", 0.0),
        ("X", 47.625),
        ("Y", 3.037_84),
        ("Z", -95.25),
        ("Length", 25.4),
        ("Width", 6.35),
    ] {
        geometry.doubles.insert(name.into(), value);
    }
    slot.related.push(RelatedObject {
        name: "NomClosedSlot".into(),
        class: geometry.class.clone(),
        entity: geometry,
    });
    root.features
        .references
        .push(reference("FS", "GdtCompoundClosedSlot3D"));
    root.features.entities.push(slot);
    root.annotations
        .references
        .push(reference("A50", "GdtDistanceBetween"));
    let mut distance = distance_annotation(
        reference("FSC", "GdtCylinder"),
        reference("FS", "GdtCompoundClosedSlot3D"),
        [-1.0, 0.0, 0.0],
    );
    distance.integers.insert("FeatureFosUsage".into(), 2);
    distance.integers.insert("OriginFeatureFosUsage".into(), 2);
    root.annotations.entities.push(distance);

    let mut annotations = project(&root);
    enrich_implicit_nominals(&root, &[], &mut annotations);
    let PmiDefinition::Dimension(relation) = &annotations
        .iter()
        .find(|annotation| annotation.id == pmi_id("A50").unwrap())
        .expect("slot length location")
        .definition
    else {
        panic!("dimension definition");
    };
    let nominal = relation.literal_nominal().expect("dimension nominal");
    assert_eq!(nominal, length(25.4).expect("finite length"));

    root.features
        .entities
        .last_mut()
        .and_then(|slot| slot.related.first_mut())
        .expect("nominal slot")
        .entity
        .doubles
        .insert("Width".into(), 7.0);
    let mut annotations = project(&root);
    enrich_implicit_nominals(&root, &[], &mut annotations);
    assert_eq!(dimension_nominal(&annotations, "A50"), None);
}

#[test]
fn rendered_depth_resolves_axial_nominal_planes() {
    let mut root = semantic_root();
    *root.features.entities.get_mut(1).expect("first cylinder") =
        cylinder_with_radius_and_depth(2.5, 7.625);
    let mut depth = entity("GdtDepth");
    depth.strings.insert("ObjectName".into(), "Depth 1".into());
    depth
        .integers
        .insert("BlockToleranceDecimalPlaces".into(), 2);
    depth.doubles.insert("Nominal".into(), 0.0);
    depth.doubles.insert("MinusTolerance".into(), -0.254);
    depth.doubles.insert("PlusTolerance".into(), 0.254);
    depth.doubles.insert("LowerLimit".into(), 0.0);
    depth.doubles.insert("UpperLimit".into(), 0.0);
    depth
        .features
        .references
        .push(reference("F20", "GdtCylinder"));
    root.annotations
        .references
        .push(reference("A50", "GdtDepth"));
    root.annotations.entities.push(depth);

    let mut annotations = project(&root);
    enrich_implicit_nominals(
        &root,
        &[RenderedDimension {
            kind: RenderedDimensionKind::Depth,
            value: cadmpeg_ir::scalar::PositiveReal::new(0.3).unwrap(),
            decimal_places: 2,
        }],
        &mut annotations,
    );
    let depth = annotations
        .iter()
        .find(|annotation| annotation.name.as_deref() == Some("Depth 1"))
        .expect("depth annotation");
    let PmiDefinition::Dimension(relation) = &depth.definition else {
        panic!("dimension definition");
    };
    let nominal = relation.literal_nominal().expect("dimension nominal");
    assert!(approximately_equal(nominal.value.get(), 7.62));
}

#[test]
fn direct_and_thread_cylinders_supply_depth_without_rendered_text() {
    let mut root = semantic_root();
    *root.features.entities.get_mut(1).expect("direct cylinder") =
        cylinder_with_radius_and_depth(5.0, 14.2875);
    let mut depth = entity("GdtDepth");
    depth.doubles.insert("Nominal".into(), 0.0);
    depth
        .features
        .references
        .push(reference("F20", "GdtCylinder"));
    root.annotations
        .references
        .push(reference("A50", "GdtDepth"));
    root.annotations.entities.push(depth);

    let mut annotations = project(&root);
    enrich_implicit_nominals(&root, &[], &mut annotations);
    let PmiDefinition::Dimension(relation) = &annotations
        .iter()
        .find(|annotation| annotation.id == pmi_id("A50").unwrap())
        .expect("direct depth annotation")
        .definition
    else {
        panic!("dimension definition");
    };
    let nominal = relation.literal_nominal().expect("dimension nominal");
    assert!(approximately_equal(nominal.value.get(), 14.2875));

    root.annotations
        .entities
        .last_mut()
        .expect("thread-depth annotation")
        .integers
        .insert("IsThreadDepth".into(), 1);
    let cylinder = root
        .features
        .entities
        .get_mut(1)
        .expect("threaded cylinder");
    cylinder.integers.insert("IsThreaded".into(), 1);
    cylinder.doubles.insert("ThreadDepth".into(), 12.0);
    let mut annotations = project(&root);
    enrich_implicit_nominals(&root, &[], &mut annotations);
    let PmiDefinition::Dimension(relation) = &annotations
        .iter()
        .find(|annotation| annotation.id == pmi_id("A50").unwrap())
        .expect("thread depth annotation")
        .definition
    else {
        panic!("dimension definition");
    };
    let nominal = relation.literal_nominal().expect("dimension nominal");
    assert_eq!(nominal, length(12.0).expect("finite length"));
}

#[test]
fn counterbore_bottom_plane_resolves_sibling_cylinder_depth() {
    let mut root = semantic_root();
    root.features
        .references
        .push(reference("FCB", "GdtCylinder"));
    root.features
        .entities
        .push(cylinder_with_radius_and_depth(5.0, 12.7));
    root.features.references.push(reference("FDP", "GdtPlane"));
    root.features.entities.push(plane_with_origin(0.0));

    let mut counterbore = entity("GdtCounterBore");
    counterbore.doubles.insert("Nominal".into(), 0.0);
    counterbore.features.references = vec![
        reference("FP", "GdtPattern"),
        reference("FCB", "GdtCylinder"),
    ];
    root.annotations
        .references
        .push(reference("ACB", "GdtCounterBore"));
    root.annotations.entities.push(counterbore);
    let mut depth = entity("GdtDepth");
    depth.doubles.insert("Nominal".into(), 0.0);
    depth.features.references = vec![reference("FP", "GdtPattern"), reference("FDP", "GdtPlane")];
    root.annotations
        .references
        .push(reference("AD", "GdtDepth"));
    root.annotations.entities.push(depth);

    let mut annotations = project(&root);
    enrich_implicit_nominals(&root, &[], &mut annotations);
    let PmiDefinition::Dimension(relation) = &annotations
        .iter()
        .find(|annotation| annotation.id == pmi_id("AD").unwrap())
        .expect("counterbore depth")
        .definition
    else {
        panic!("dimension definition");
    };
    let nominal = relation.literal_nominal().expect("dimension nominal");
    assert_eq!(nominal, length(12.7).expect("finite length"));

    root.features
        .entities
        .last_mut()
        .and_then(|plane| plane.related.get_mut(1))
        .expect("depth-plane origin")
        .entity
        .doubles
        .insert("Z".into(), 1.0);
    let mut annotations = project(&root);
    enrich_implicit_nominals(&root, &[], &mut annotations);
    assert_eq!(dimension_nominal(&annotations, "AD"), None);
}

#[test]
fn semantic_slot_dimensions_resolve_exact_nominals() {
    let mut root = semantic_root();
    root.features
        .references
        .push(reference("FW", "GdtCompoundWidth"));
    root.features
        .entities
        .push(feature_with_nominal_measurement(
            "GdtCompoundWidth",
            "NomCompoundWidth",
            "GeoOpenSlot",
            "Width",
            12.7,
        ));
    root.features
        .references
        .push(reference("FL", "GdtCompoundClosedSlot3D"));
    root.features
        .entities
        .push(feature_with_nominal_measurement(
            "GdtCompoundClosedSlot3D",
            "NomClosedSlot",
            "GeoClosedSlot",
            "Length",
            38.1,
        ));
    let mut width = entity("GdtWidth");
    width.strings.insert("ObjectName".into(), "Width 1".into());
    width.doubles.insert("Nominal".into(), 0.0);
    width.doubles.insert("MinusTolerance".into(), 0.0);
    width.doubles.insert("PlusTolerance".into(), 0.0);
    width.doubles.insert("LowerLimit".into(), 12.5);
    width.doubles.insert("UpperLimit".into(), 12.9);
    width
        .features
        .references
        .push(reference("FW", "GdtCompoundWidth"));
    root.annotations
        .references
        .push(reference("A50", "GdtWidth"));
    root.annotations.entities.push(width);
    let mut length = entity("GdtLength");
    length
        .strings
        .insert("ObjectName".into(), "Length 1".into());
    length.doubles.insert("Nominal".into(), 0.0);
    length
        .features
        .references
        .push(reference("FL", "GdtCompoundClosedSlot3D"));
    root.annotations
        .references
        .push(reference("A60", "GdtLength"));
    root.annotations.entities.push(length);

    let mut annotations = project(&root);
    enrich_implicit_nominals(&root, &[], &mut annotations);
    let width = annotations
        .iter()
        .find(|annotation| annotation.name.as_deref() == Some("Width 1"))
        .expect("width annotation");
    let PmiDefinition::Dimension(relation) = &width.definition else {
        panic!("dimension definition");
    };
    let nominal = relation.literal_nominal().expect("dimension nominal");
    let Some(DimensionTolerance::Deviations(Deviations {
        lower: lower_deviation,
        upper: upper_deviation,
    })) = relation.tolerance.as_ref()
    else {
        panic!("dimension tolerance");
    };
    assert!(approximately_equal(nominal.value.get(), 12.7));
    assert!(approximately_equal(lower_deviation.get(), -0.2));
    assert!(approximately_equal(upper_deviation.get(), 0.2));
    let length = annotations
        .iter()
        .find(|annotation| annotation.name.as_deref() == Some("Length 1"))
        .expect("length annotation");
    let PmiDefinition::Dimension(relation) = &length.definition else {
        panic!("dimension definition");
    };
    let nominal = relation.literal_nominal().expect("dimension nominal");
    assert!(approximately_equal(nominal.value.get(), 38.1));
}

#[test]
fn compound_hole_dimensions_use_direct_operation_geometry() {
    let mut root = semantic_root();
    *root
        .features
        .entities
        .get_mut(1)
        .expect("first pattern member") = cylinder_with_radius(3.0);
    *root
        .features
        .entities
        .get_mut(2)
        .expect("second pattern member") = cylinder_with_radius(3.0);
    root.features
        .references
        .push(reference("FCB", "GdtCylinder"));
    root.features.entities.push(cylinder_with_radius(7.9375));
    root.features.references.push(reference("FCS", "GdtCone"));
    root.features
        .entities
        .push(cone_with_angle_and_top(std::f64::consts::FRAC_PI_2, 10.0));

    for (id, class, feature) in [
        ("ACB", "GdtCounterBore", "FCB"),
        ("ACSD", "GdtCounterSinkDiameter", "FCS"),
        ("ACSA", "GdtCounterSinkAngle", "FCS"),
    ] {
        let mut annotation = entity(class);
        annotation.doubles.insert("Nominal".into(), 0.0);
        annotation
            .features
            .references
            .push(reference("FP", "GdtPattern"));
        annotation.features.references.push(reference(
            feature,
            if feature == "FCB" {
                "GdtCylinder"
            } else {
                "GdtCone"
            },
        ));
        root.annotations.references.push(reference(id, class));
        root.annotations.entities.push(annotation);
    }

    let mut annotations = project(&root);
    enrich_implicit_nominals(&root, &[], &mut annotations);
    for (id, expected, quantity, kind) in [
        ("ACB", 15.875, PmiQuantity::Length, DimensionKind::Diameter),
        ("ACSD", 20.0, PmiQuantity::Length, DimensionKind::Diameter),
        (
            "ACSA",
            std::f64::consts::FRAC_PI_2,
            PmiQuantity::Angle,
            DimensionKind::Angular,
        ),
    ] {
        let PmiDefinition::Dimension(relation) = &annotations
            .iter()
            .find(|annotation| annotation.id == pmi_id(id).unwrap())
            .expect("compound-hole annotation")
            .definition
        else {
            panic!("dimension definition");
        };
        let nominal = relation.literal_nominal().expect("dimension nominal");
        assert_eq!(relation.dimension, kind);
        assert_eq!(nominal.quantity, quantity);
        assert!(approximately_equal(nominal.value.get(), expected));
    }
}

#[test]
fn semantic_slot_width_traverses_patterns_and_rejects_disagreement() {
    let mut root = semantic_root();
    for (index, value) in [(1, 9.525), (2, 9.525)] {
        *root
            .features
            .entities
            .get_mut(index)
            .expect("pattern member") = feature_with_nominal_measurement(
            "GdtCompoundClosedSlot3D",
            "NomClosedSlot",
            "GeoClosedSlot",
            "Width",
            value,
        );
    }
    let pattern_members = root
        .features
        .entities
        .first_mut()
        .and_then(|pattern| pattern.related.first_mut())
        .expect("pattern members");
    for applied in &mut pattern_members.entity.related {
        applied
            .entity
            .features
            .references
            .first_mut()
            .expect("pattern member reference")
            .class = "PrizMetrik.GdtAnalysis.GdtCompoundClosedSlot3D,gdtanalysis.net".into();
    }
    let mut width = entity("GdtWidth");
    width.doubles.insert("Nominal".into(), 0.0);
    width
        .features
        .references
        .push(reference("FP", "GdtPattern"));
    root.annotations
        .references
        .push(reference("A50", "GdtWidth"));
    root.annotations.entities.push(width);

    let mut annotations = project(&root);
    enrich_implicit_nominals(&root, &[], &mut annotations);
    let PmiDefinition::Dimension(relation) = &annotations
        .iter()
        .find(|annotation| annotation.id == pmi_id("A50").unwrap())
        .expect("width annotation")
        .definition
    else {
        panic!("dimension definition");
    };
    let nominal = relation.literal_nominal().expect("dimension nominal");
    assert!(approximately_equal(nominal.value.get(), 9.525));

    root.features
        .entities
        .get_mut(2)
        .and_then(|feature| feature.related.first_mut())
        .expect("second nominal slot")
        .entity
        .doubles
        .insert("Width".into(), 6.35);
    let mut annotations = project(&root);
    enrich_implicit_nominals(&root, &[], &mut annotations);
    assert_eq!(dimension_nominal(&annotations, "A50"), None);
}

#[test]
fn semantic_radius_resolves_fillets_cylinders_and_spheres() {
    let mut root = semantic_root();
    let mut fillet = entity("GdtFillet");
    fillet.doubles.insert("Radius".into(), 3.175);
    *root.features.entities.get_mut(1).expect("first member") = fillet;
    *root.features.entities.get_mut(2).expect("second member") = cylinder_with_radius(3.175);
    root.features
        .references
        .get_mut(1)
        .expect("first feature reference")
        .class = "PrizMetrik.GdtAnalysis.GdtFillet,gdtanalysis.net".into();
    let pattern_members = root
        .features
        .entities
        .first_mut()
        .and_then(|pattern| pattern.related.first_mut())
        .expect("pattern members");
    for (applied, class) in pattern_members
        .entity
        .related
        .iter_mut()
        .zip(["GdtFillet", "GdtCylinder"])
    {
        applied
            .entity
            .features
            .references
            .first_mut()
            .expect("pattern member reference")
            .class = format!("PrizMetrik.GdtAnalysis.{class},gdtanalysis.net");
    }
    let mut radius = entity("GdtRadius");
    radius.integers.insert("Type".into(), 3);
    radius.doubles.insert("Nominal".into(), 0.0);
    radius.doubles.insert("MinusTolerance".into(), -0.1);
    radius.doubles.insert("PlusTolerance".into(), 0.0);
    radius.doubles.insert("UpperLimit".into(), 0.0);
    radius
        .features
        .references
        .push(reference("FP", "GdtPattern"));
    root.annotations
        .references
        .push(reference("A50", "GdtRadius"));
    root.annotations.entities.push(radius);

    let mut annotations = project(&root);
    enrich_implicit_nominals(&root, &[], &mut annotations);
    assert_dimension_kind(&annotations, "A50", &DimensionKind::Radius);
    let PmiDefinition::Dimension(relation) = &annotations
        .iter()
        .find(|annotation| annotation.id == pmi_id("A50").unwrap())
        .expect("radius annotation")
        .definition
    else {
        panic!("dimension definition");
    };
    let nominal = relation.literal_nominal().expect("dimension nominal");
    let Some(DimensionTolerance::Deviations(Deviations {
        upper: upper_deviation,
        ..
    })) = relation.tolerance.as_ref()
    else {
        panic!("dimension tolerance");
    };
    assert!(approximately_equal(nominal.value.get(), 3.175));
    assert_eq!(upper_deviation.get(), 0.0);

    *root.features.entities.get_mut(2).expect("second member") =
        feature_with_nominal_measurement("GdtSphere", "NomSphere", "GeoSphere", "R", 4.0);
    root.features
        .references
        .get_mut(2)
        .expect("second feature reference")
        .class = "PrizMetrik.GdtAnalysis.GdtSphere,gdtanalysis.net".into();
    root.features
        .entities
        .first_mut()
        .and_then(|pattern| pattern.related.first_mut())
        .and_then(|members| members.entity.related.get_mut(1))
        .and_then(|applied| applied.entity.features.references.first_mut())
        .expect("second pattern member reference")
        .class = "PrizMetrik.GdtAnalysis.GdtSphere,gdtanalysis.net".into();
    let mut annotations = project(&root);
    enrich_implicit_nominals(&root, &[], &mut annotations);
    assert_eq!(dimension_nominal(&annotations, "A50"), None);
    assert_dimension_kind(&annotations, "A50", &DimensionKind::Radius);

    root.annotations
        .entities
        .get_mut(4)
        .expect("radius annotation")
        .features
        .references = vec![reference("F21", "GdtSphere")];
    root.annotations
        .entities
        .get_mut(4)
        .expect("radius annotation")
        .integers
        .insert("Type".into(), 0);
    let mut annotations = project(&root);
    enrich_implicit_nominals(&root, &[], &mut annotations);
    assert_dimension_kind(&annotations, "A50", &DimensionKind::SphericalRadius);
    let nominal = dimension_nominal(&annotations, "A50").expect("spherical radius nominal");
    assert_eq!(nominal.quantity, PmiQuantity::Length);
    assert!(approximately_equal(nominal.value.get(), 4.0));
}

#[test]
fn scans_explicit_rendered_diameter_literals() {
    let mut payload = Vec::new();
    for text in [
        "<COUNT=#X ><MOD-DIAM> .156",
        "<MOD-DIAM> <sft_holeDia>",
        "<MOD-DIAM> .281<HOLE-SPOT><MOD-DIAM> .438",
        "<MOD-DIAM> .250 <HOLE-DEPTH> .30",
    ] {
        payload.extend_from_slice(&[0xff, 0xfe, 0xff]);
        payload.push(u8::try_from(text.encode_utf16().count()).expect("fixture length"));
        for unit in text.encode_utf16() {
            payload.extend_from_slice(&unit.to_le_bytes());
        }
    }
    assert_eq!(
        rendered_projections(&payload).0,
        [
            RenderedDimension {
                kind: RenderedDimensionKind::Diameter,
                value: cadmpeg_ir::scalar::PositiveReal::new(0.156).unwrap(),
                decimal_places: 3,
            },
            RenderedDimension {
                kind: RenderedDimensionKind::Diameter,
                value: cadmpeg_ir::scalar::PositiveReal::new(0.281).unwrap(),
                decimal_places: 3,
            },
            RenderedDimension {
                kind: RenderedDimensionKind::Diameter,
                value: cadmpeg_ir::scalar::PositiveReal::new(0.438).unwrap(),
                decimal_places: 3,
            },
            RenderedDimension {
                kind: RenderedDimensionKind::Diameter,
                value: cadmpeg_ir::scalar::PositiveReal::new(0.25).unwrap(),
                decimal_places: 3,
            },
            RenderedDimension {
                kind: RenderedDimensionKind::Depth,
                value: cadmpeg_ir::scalar::PositiveReal::new(0.3).unwrap(),
                decimal_places: 2,
            },
        ]
    );
}

#[test]
fn swift_rendered_utf16_preserves_surrogate_pairs_and_rejects_invalid_pairs() {
    let mut text = String::new();
    assert_eq!(
        decode_rendered_utf16(&[0x3d, 0xd8, 0x00, 0xde], 0, 2, &mut text),
        Some(())
    );
    assert_eq!(text, "😀");
    text.clear();
    assert_eq!(decode_rendered_utf16(&[0x00, 0xd8], 0, 1, &mut text), None);
}
fn zero_nominal_angle_root() -> Entity {
    let mut angle = entity("GdtAngleBetween");
    angle.strings.insert("ObjectName".into(), "Angle 1".into());
    angle.integers.insert("Dimension".into(), 0);
    angle.doubles.insert("Nominal".into(), 0.0);
    angle.doubles.insert("MinusTolerance".into(), -0.5);
    angle.doubles.insert("PlusTolerance".into(), 0.5);

    let mut root = Entity {
        class: ROOT_CLASS.into(),
        ..Entity::default()
    };
    root.annotations.references = vec![reference("A60", "GdtAngleBetween")];
    root.annotations.entities = vec![angle];
    root
}

#[test]
fn zero_nominal_dimension_keeps_the_annotation_without_a_nominal() {
    let root = zero_nominal_angle_root();
    let annotations = project(&root);
    let annotation = annotations
        .iter()
        .find(|annotation| annotation.id == pmi_id("A60").unwrap())
        .expect("zero nominal angle");
    let PmiDefinition::Dimension(relation) = &annotation.definition else {
        panic!("dimension definition");
    };
    assert_eq!(relation.dimension, DimensionKind::Angular);
    assert_eq!(relation.literal_nominal(), None);
    assert_eq!(
        relation.tolerance.as_ref(),
        Some(&DimensionTolerance::Deviations(Deviations {
            lower: cadmpeg_ir::scalar::FiniteReal::new(-0.5).expect("finite angle"),
            upper: cadmpeg_ir::scalar::FiniteReal::new(0.5).expect("finite angle"),
        }))
    );
}

#[test]
fn dimension_without_a_nominal_key_is_skipped() {
    let mut root = zero_nominal_angle_root();
    root.annotations
        .entities
        .get_mut(0)
        .expect("angle")
        .doubles
        .remove("Nominal");
    let annotations = project(&root);
    assert!(!annotations
        .iter()
        .any(|annotation| annotation.id == pmi_id("A60").unwrap()));
}

fn bestfit_distance_root() -> Entity {
    let mut root = semantic_root();
    for (id, height) in [("BF1", 2.0), ("BF2", 15.0)] {
        let mut plane = plane_at([6.0, -4.0, height], [0.0, 0.0, 1.0]);
        plane.class = entity("GdtBestfitPlane").class;
        let mut origin = entity("GeoPoint");
        for coordinate in ["X", "Y", "Z"] {
            origin.doubles.insert(coordinate.into(), 0.0);
        }
        plane.related.push(RelatedObject {
            name: "NomOrigin".into(),
            class: origin.class.clone(),
            entity: origin,
        });
        root.features
            .references
            .push(reference(id, "GdtBestfitPlane"));
        root.features.entities.push(plane);
    }
    root.annotations
        .references
        .push(reference("AD", "GdtDistanceBetween"));
    root.annotations.entities.push(distance_annotation(
        reference("BF1", "GdtBestfitPlane"),
        reference("BF2", "GdtBestfitPlane"),
        [0.0, 0.0, -1.0],
    ));
    root
}

/// The first side that `class` states between `first` and `second`, where the
/// pattern `P` holds the planes `A`, `B` and `C`, and `D` is another plane.
fn first_side_between(class: &str, first: &str, second: &str) -> Option<u32> {
    let mut root = semantic_root();
    let mut subfeatures = entity("GdtAppliedFeatureCollection");
    for id in ["A", "B", "C", "D"] {
        root.features.references.push(reference(id, "GdtPlane"));
        root.features.entities.push(entity("GdtPlane"));
    }
    for id in ["A", "B", "C"] {
        let mut applied = entity("GdtAppliedFeature");
        applied.features.references.push(reference(id, "GdtPlane"));
        subfeatures.related.push(RelatedObject {
            name: format!("SubFeature{id}"),
            class: "PrizMetrik.GdtAnalysis.GdtAppliedFeature".into(),
            entity: applied,
        });
    }
    let mut pattern = entity("GdtPattern");
    pattern.related.push(RelatedObject {
        name: "SubFeatures".into(),
        class: "PrizMetrik.GdtAnalysis.GdtAppliedFeatureCollection".into(),
        entity: subfeatures,
    });
    root.features.references.push(reference("P", "GdtPattern"));
    root.features.entities.push(pattern);
    let mut annotation = entity(class);
    annotation.doubles.insert("Nominal".into(), 5.0);
    annotation.features.references = [first, second]
        .into_iter()
        .filter(|id| !id.is_empty())
        .map(|id| reference(id, if id == "P" { "GdtPattern" } else { "GdtPlane" }))
        .collect();
    root.annotations.references.push(reference("AS", class));
    root.annotations.entities.push(annotation);
    let annotations = project(&root);
    let annotation = annotations
        .iter()
        .find(|annotation| annotation.id == pmi_id("AS").unwrap())
        .expect("dimension");
    let PmiDefinition::Dimension(dimension) = &annotation.definition else {
        panic!("dimension definition");
    };
    dimension.first_side.map(std::num::NonZeroU32::get)
}

#[test]
fn two_ordered_references_state_the_first_side() {
    for class in ["GdtDistanceBetween", "GdtAngleBetween"] {
        assert_eq!(first_side_between(class, "P", "D"), Some(3));
        assert_eq!(first_side_between(class, "D", "P"), Some(1));
        // One reference, two references of one target each, and references
        // that share a feature state no division.
        assert_eq!(first_side_between(class, "P", ""), None);
        assert_eq!(first_side_between(class, "A", "D"), None);
        assert_eq!(first_side_between(class, "P", "A"), None);
        assert_eq!(first_side_between(class, "A", "P"), None);
        assert_eq!(first_side_between(class, "P", "P"), None);
    }
    assert_eq!(first_side_between("GdtAngle", "P", "D"), None);
    assert_eq!(first_side_between("GdtWidth", "P", "D"), None);
}

#[test]
fn directional_bestfit_distance_uses_solved_plane_not_feature_origin() {
    let root = bestfit_distance_root();
    let mut annotations = project(&root);
    enrich_implicit_nominals(&root, &[], &mut annotations);
    assert_eq!(dimension_nominal(&annotations, "AD"), length(13.0));
}

#[test]
fn directional_bestfit_distance_refuses_invalid_or_duplicate_solved_planes() {
    for mode in 0..3 {
        let mut root = bestfit_distance_root();
        let index = root
            .features
            .references
            .iter()
            .position(|r| r.id == "BF2")
            .unwrap();
        let feature = root.features.entities.get_mut(index).expect("feature");
        let plane_index = feature
            .related
            .iter()
            .position(|r| r.name == "NomPlane")
            .unwrap();
        match mode {
            0 => {
                feature
                    .related
                    .get_mut(plane_index)
                    .expect("plane")
                    .entity
                    .doubles
                    .insert("K".into(), 2.0);
            }
            1 => {
                let plane = feature.related.get_mut(plane_index).expect("plane");
                plane.entity.doubles.insert("K".into(), 0.0);
                plane.entity.doubles.insert("I".into(), 1.0);
            }
            _ => {
                let plane = feature.related.get(plane_index).expect("plane").clone();
                feature.related.push(plane);
            }
        }
        let mut annotations = project(&root);
        enrich_implicit_nominals(&root, &[], &mut annotations);
        assert_eq!(dimension_nominal(&annotations, "AD"), None);
    }
}

#[test]
fn directional_distance_refuses_every_nonidentity_transform() {
    for (field, value) in [("X", 1e-12), ("R1C2", 1e-12), ("R1C1", 1.0 + 1e-12)] {
        let mut root = bestfit_distance_root();
        let index = root
            .annotations
            .references
            .iter()
            .position(|r| r.id == "AD")
            .unwrap();
        root.annotations
            .entities
            .get_mut(index)
            .expect("annotation")
            .related
            .iter_mut()
            .find(|r| r.name == "NominalTransform")
            .unwrap()
            .entity
            .doubles
            .insert(field.into(), value);
        let mut annotations = project(&root);
        enrich_implicit_nominals(&root, &[], &mut annotations);
        assert_eq!(dimension_nominal(&annotations, "AD"), None);
    }
}

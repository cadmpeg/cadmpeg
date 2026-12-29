// SPDX-License-Identifier: Apache-2.0
//! The records that the writer keeps on a prim, and the losses that name the
//! ones it leaves out.

use cadmpeg_core::decode::test_support::service_decode_context;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::codec::write::SceneOptions;
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::physics::{Collider, ColliderShape, MassProperties, PhysicsTarget};
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::topology::{Body, BodyKind, Color, FaceLoops};
use cadmpeg_ir::CadIr;
use cadmpeg_ir::ExternalDocument;
use cadmpeg_test_support::appearance::bind_color;

use crate::test_support::{decode, encode, encode_with, has, losses};

const MESH: &str = "int[] faceVertexCounts = [3]\n    int[] faceVertexIndices = [0, 1, 2]\n    point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]\n    uniform token subdivisionScheme = \"none\"";
const CURVE: &str = "#usda 1.0\ndef BasisCurves \"C\"\n{\n    int[] curveVertexCounts = [2]\n    point3f[] points = [(0, 0, 0), (1, 0, 0)]\n    uniform token type = \"linear\"\n}\n";
const SQUARE: &str = "    int uVertexCount = 2\n    int vVertexCount = 2\n    int uOrder = 2\n    int vOrder = 2\n    double[] uKnots = [0, 0, 10, 10]\n    double[] vKnots = [0, 0, 10, 10]\n    point3f[] points = [(0, 0, 0), (10, 0, 0), (0, 10, 0), (10, 10, 0)]\n";
const TRIANGLE_IN_SQUARE: &str = "    int[] trimCurve:counts = [4, 3]\n    int[] trimCurve:orders = [2, 2, 2, 2, 2, 2, 2]\n    int[] trimCurve:vertexCounts = [2, 2, 2, 2, 2, 2, 2]\n    double[] trimCurve:knots = [0, 0, 1, 1, 0, 0, 1, 1, 0, 0, 1, 1, 0, 0, 1, 1, 0, 0, 1, 1, 0, 0, 1, 1, 0, 0, 1, 1]\n    double2[] trimCurve:ranges = [(0, 1), (0, 1), (0, 1), (0, 1), (0, 1), (0, 1), (0, 1)]\n    double3[] trimCurve:points = [(1, 1, 1), (9, 1, 1), (9, 1, 1), (9, 9, 1), (9, 9, 1), (1, 9, 1), (1, 9, 1), (1, 1, 1), (4, 4, 1), (4, 6, 1), (4, 6, 1), (6, 4, 1), (6, 4, 1), (4, 4, 1)]\n";

fn patch(body: &str) -> CadIr {
    decode(&format!(
        "#usda 1.0\n(\n    metersPerUnit = 0.001\n)\ndef NurbsPatch \"P\"\n{{\n{body}}}\n"
    ))
    .ir()
    .clone()
}

fn red() -> Option<Color> {
    Color::new(1.0, 0.0, 0.0, 1.0)
}

fn collider(body: BodyId, shape: ColliderShape) -> Collider {
    Collider::new(
        crate::ids::collider("collider"),
        PhysicsTarget::Body { body }.into(),
        shape,
        true,
    )
}

fn rooted(document: ExternalDocument) -> CadIr {
    let mut ir = unit_cube().unwrap();
    let id = "test:model:product-definition#root".try_into().unwrap();
    ir.state_root_definition(&service_decode_context(), id, document)
        .unwrap();
    let definition = ir.model.product_definitions[0].id.clone();
    ir.model.mass_properties.push(MassProperties {
        mass: PositiveReal::new(2.0),
        ..MassProperties::new(
            "test:model:mass-properties#root"
                .to_owned()
                .try_into()
                .unwrap(),
            PhysicsTarget::Definition { definition }.into(),
        )
    });
    ir
}

#[test]
fn each_binding_that_is_not_written_is_named_once() {
    let mut ir = unit_cube().unwrap();
    let body = AppearanceTarget::Body(ir.geometry.bodies[0].id.clone());
    let edge = AppearanceTarget::Edge(ir.geometry.edges[0].id.clone());
    let written = bind_color(&mut ir, body.clone(), "first", red()).id.clone();
    let shadowed = bind_color(&mut ir, body, "second", red()).id.clone();
    let of_edge = bind_color(&mut ir, edge, "edge", red()).id.clone();
    let notes = losses(&ir);
    let named = |id: &str| {
        notes
            .iter()
            .filter(|(code, text)| code.ends_with("export.appearance-reduced") && text.contains(id))
            .count()
    };
    assert_eq!(named(written.as_str()), 0, "{notes:?}");
    assert_eq!(named(shadowed.as_str()), 1, "{notes:?}");
    assert_eq!(named(of_edge.as_str()), 1, "{notes:?}");
}

#[test]
fn a_material_of_a_shared_definition_is_bound_on_its_prototype() {
    let mut ir = decode(&format!(
        "#usda 1.0\nclass \"Proto\"\n{{\n    def Mesh \"Part\"\n    {{\n    {MESH}\n    }}\n}}\ndef Xform \"Asm\"\n{{\n    def \"I1\" (\n        instanceable = true\n        references = </Proto>\n    )\n    {{\n    }}\n    def \"I2\" (\n        instanceable = true\n        references = </Proto>\n    )\n    {{\n    }}\n}}\n"
    ))
    .ir()
    .clone();
    let shared = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| {
            let placed = |id: &_| {
                ir.model
                    .occurrences
                    .iter()
                    .filter(|o| o.prototype == *id)
                    .count()
            };
            placed(&definition.id) == 2
        })
        .expect("a definition that two occurrences place")
        .id
        .clone();
    bind_color(&mut ir, AppearanceTarget::Definition(shared), "red", red());
    let (text, _) = encode(&ir);
    let (_, prototypes) = text.split_once("class \"Prototypes\"").expect("prototypes");
    assert_eq!(
        prototypes.matches("rel material:binding").count(),
        1,
        "{text}"
    );
    assert!(!has(&losses(&ir), "export.appearance-reduced"), "{text}");
}

#[test]
fn a_material_of_a_definition_that_one_occurrence_places_is_bound_on_the_occurrence() {
    let mut ir = decode(&format!("#usda 1.0\ndef Mesh \"A\"\n{{\n    {MESH}\n}}\n"))
        .ir()
        .clone();
    let definition = ir.model.occurrences[0].prototype.clone();
    bind_color(
        &mut ir,
        AppearanceTarget::Definition(definition),
        "red",
        red(),
    );
    let (text, _) = encode(&ir);
    assert_eq!(text.matches("rel material:binding").count(), 1, "{text}");
    assert!(!has(&losses(&ir), "export.appearance-reduced"), "{text}");
}

#[test]
fn the_feature_edges_and_the_deflection_of_a_mesh_are_named() {
    let mut ir = decode(&format!("#usda 1.0\ndef Mesh \"A\"\n{{\n    {MESH}\n}}\n"))
        .ir()
        .clone();
    assert!(!has(&losses(&ir), "export.mesh-property-not-written"));
    let mesh = ir.model.tessellations.remove(0);
    let id = mesh.id.clone();
    let mesh = mesh
        .with_chordal_deflection(Some(0.1))
        .unwrap()
        .with_feature_edges(vec![[0, 1]])
        .unwrap();
    ir.model.tessellations.push(mesh);
    let named: Vec<_> = losses(&ir)
        .into_iter()
        .filter(|(code, _)| code.ends_with("export.mesh-property-not-written"))
        .collect();
    assert_eq!(named.len(), 2, "{named:?}");
    assert!(named.iter().all(|(_, text)| text.contains(id.as_str())));
}

#[test]
fn a_trim_that_leaves_the_knot_domain_is_not_written_on_a_patch() {
    let mut ir = patch(&format!("{SQUARE}{TRIANGLE_IN_SQUARE}"));
    let scene = SceneOptions {
        exact_brep: false,
        ..SceneOptions::DEFAULT
    };
    assert!(encode_with(&ir, scene).0.contains("trimCurve:points"));
    for pcurve in &mut ir.geometry.pcurves {
        let PcurveGeometry::Nurbs { nurbs } = &mut pcurve.geometry else {
            panic!("a NURBS trim");
        };
        let past = (5.0 + 1e-5) / 4.0;
        nurbs
            .try_map_control_points_in_place(|point| {
                let out = |value: f64| 5.0 + (value - 5.0) * past;
                let point = point.get();
                FinitePoint2::new(Point2::new(out(point.u), out(point.v))).ok_or(())
            })
            .unwrap();
    }
    let (text, _) = encode_with(&ir, scene);
    assert!(!text.contains("def NurbsPatch"), "{text}");
    assert!(text.contains("def Mesh"), "{text}");
}

#[test]
fn a_body_with_no_prim_is_named() {
    let mut ir = unit_cube().unwrap();
    assert!(!has(&losses(&ir), "export.body-not-written"));
    let id: BodyId = "test:model:body#empty".try_into().unwrap();
    ir.geometry.bodies.push(Body {
        name: Some("Empty".to_owned()),
        ..Body::new(id.clone(), BodyKind::Sheet)
    });
    ir.model
        .colliders
        .push(collider(id.clone(), ColliderShape::Exact));
    let notes = losses(&ir);
    for code in ["export.body-not-written", "export.physics-not-written"] {
        let named =
            |(found, text): &(String, String)| found.ends_with(code) && text.contains(id.as_str());
        assert!(notes.iter().any(named), "{code}: {notes:?}");
    }
}

#[test]
fn a_collider_of_a_wire_body_is_named() {
    let mut ir = decode(CURVE).ir().clone();
    let body = ir.geometry.bodies[0].id.clone();
    assert!(!has(&losses(&ir), "export.physics-not-written"));
    ir.model
        .colliders
        .push(collider(body, ColliderShape::Exact));
    assert!(has(&losses(&ir), "export.physics-not-written"));
}

#[test]
fn an_approximation_is_written_on_a_mesh_only_and_a_split_one_is_named() {
    let mut ir = patch(SQUARE);
    let body = ir.geometry.bodies[0].id.clone();
    ir.model
        .colliders
        .push(collider(body, ColliderShape::ConvexHull));
    let (text, _) = encode(&ir);
    let (_, head) = text.split_once("def NurbsPatch").expect("a patch");
    let (head, _) = head.split_once("point3f[] points").expect("its points");
    assert!(head.contains("PhysicsCollisionAPI"), "{text}");
    assert!(!head.contains("PhysicsMeshCollisionAPI"), "{text}");
    assert!(!head.contains("physics:approximation"), "{text}");
    assert!(has(&losses(&ir), "export.physics-not-written"));

    let mut cube = unit_cube().unwrap();
    let body = cube.geometry.bodies[0].id.clone();
    cube.model
        .colliders
        .push(collider(body, ColliderShape::ConvexHull));
    let (text, _) = encode(&cube);
    assert_eq!(text.matches("physics:approximation").count(), 1, "{text}");
    assert!(!has(&losses(&cube), "export.physics-not-written"));
}

#[test]
fn a_name_that_is_no_identifier_comes_back() {
    let mut ir = unit_cube().unwrap();
    let body = AppearanceTarget::Body(ir.geometry.bodies[0].id.clone());
    ir.geometry.bodies[0].name = Some("Lid (left)".to_owned());
    let binding = bind_color(&mut ir, body, "red", red()).appearance.clone();
    let appearance = ir
        .model
        .appearances
        .iter_mut()
        .find(|appearance| appearance.id == binding)
        .unwrap();
    appearance.name = Some("Paint #1".to_owned());
    let (text, _) = encode(&ir);
    let read = decode(&text);
    let geometry = &read.ir().geometry;
    assert_eq!(
        geometry.bodies[0].name.as_deref(),
        Some("Lid (left)"),
        "{text}"
    );
    let model = &read.ir().model;
    assert_eq!(
        model.appearances[0].name.as_deref(),
        Some("Paint #1"),
        "{text}"
    );
}

#[test]
fn a_shared_definition_keeps_its_name_and_the_names_of_its_placements() {
    let mut ir = decode(&format!(
        "#usda 1.0\nclass \"Proto\"\n{{\n    {MESH_PRIM}\n}}\ndef \"I1\" (\n    instanceable = true\n    references = </Proto>\n)\n{{\n}}\ndef \"I2\" (\n    instanceable = true\n    references = </Proto>\n)\n{{\n}}\n"
    ))
    .ir()
    .clone();
    let shared = ir.model.occurrences[0].prototype.clone();
    ir.model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.id == shared)
        .unwrap()
        .source_name = Some("Lid (left)".to_owned());
    let names = |ir: &CadIr| {
        let mut names: Vec<_> = ir
            .model
            .occurrences
            .iter()
            .filter_map(|occurrence| occurrence.name.clone())
            .collect();
        names.sort();
        names
    };
    let (text, _) = encode(&ir);
    let read = decode(&text);
    assert_eq!(names(read.ir()), names(&ir), "{text}");
    let definitions = &read.ir().model.product_definitions;
    assert!(
        definitions
            .iter()
            .any(|definition| definition.source_name.as_deref() == Some("Lid (left)")),
        "{text}"
    );
}

const MESH_PRIM: &str = "def Mesh \"Part\"\n    {\n        int[] faceVertexCounts = [3]\n        int[] faceVertexIndices = [0, 1, 2]\n        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]\n        uniform token subdivisionScheme = \"none\"\n    }";

#[test]
fn a_mass_of_the_root_definition_is_on_the_root_prim_or_named() {
    let mut ir = rooted(ExternalDocument::default());
    let (text, _) = encode(&ir);
    assert!(!text.contains("PhysicsMassAPI"), "{text}");
    assert!(has(&losses(&ir), "export.physics-not-written"), "{text}");
    ir.model.product_definitions[0].source_name = Some("Bracket".to_owned());
    let (text, _) = encode(&ir);
    assert_eq!(text.matches("PhysicsMassAPI").count(), 1, "{text}");
    assert!(text.contains("float physics:mass = 2"), "{text}");
    assert!(!has(&losses(&ir), "export.physics-not-written"), "{text}");
}

#[test]
fn the_outer_loop_of_an_unclassified_face_is_written_first() {
    let read = patch(&format!("{SQUARE}{TRIANGLE_IN_SQUARE}"));
    let sizes = |ir: &CadIr| -> Vec<usize> {
        let loops = ir.geometry.faces[0].loops.stated();
        loops
            .map(|id| {
                let found = ir.geometry.loops.iter().find(|loop_| loop_.id == *id);
                found.expect("a loop of the face").coedges().len()
            })
            .collect()
    };
    assert_eq!(sizes(&read), [4, 3]);
    let plane = SurfaceGeometry::Solved(cadmpeg_test_support::model::xy_plane());
    for surface in [read.geometry.surfaces[0].geometry.clone(), plane] {
        let mut ir = read.clone();
        ir.geometry.surfaces[0].geometry = surface;
        let mut loops: Vec<_> = ir.geometry.faces[0].loops.stated().cloned().collect();
        loops.reverse();
        ir.geometry.faces[0].loops = FaceLoops::unspecified(loops);
        assert_eq!(sizes(&ir), [3, 4]);
        let (text, _) = encode(&ir);
        assert!(text.contains("def PrelimBrep"), "{text}");
        assert_eq!(sizes(decode(&text).ir()), [4, 3], "{text}");
    }
}

#[test]
fn an_external_occurrence_with_physics_keeps_a_prim() {
    let source = "#usda 1.0\ndef Xform \"Root\"\n{\n    def Xform \"Child\" (\n        prepend references = @./part.usda@\n    )\n    {\n    }\n}\n";
    let base = decode(source).ir().clone();
    let child = base
        .model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.name.as_deref() == Some("./part.usda"))
        .expect("external occurrence");
    let occurrence_target = PhysicsTarget::Occurrence {
        occurrence: child.id.clone(),
    };
    let definition_target = PhysicsTarget::Definition {
        definition: child.prototype.clone(),
    };
    for (label, target) in [
        ("occurrence", occurrence_target),
        ("definition", definition_target),
    ] {
        let mut ir = base.clone();
        ir.model.mass_properties.push(MassProperties {
            mass: PositiveReal::new(3.0),
            ..MassProperties::new(
                "test:model:mass-properties#child"
                    .to_owned()
                    .try_into()
                    .unwrap(),
                target.into(),
            )
        });
        let (text, _) = encode(&ir);
        assert!(
            text.contains("PhysicsMassAPI") && text.contains("float physics:mass = 3"),
            "{label}: {text}"
        );
        assert!(
            !has(&losses(&ir), "export.physics-not-written"),
            "{label}: {text}"
        );
    }
}

#[test]
fn an_unshared_definition_name_is_written_or_reported() {
    let source = format!("#usda 1.0\ndef Xform \"Part\"\n{{\n    def Mesh \"M\"\n    {{\n        {MESH}\n    }}\n}}\n");
    let base = decode(&source).ir().clone();
    let part = base
        .model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.name.as_deref() == Some("Part"))
        .expect("Part occurrence");
    let mut unnamed = base.clone();
    unnamed
        .model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.id == part.prototype)
        .unwrap()
        .source_name = Some("Bolt (M6)".to_owned());
    unnamed
        .model
        .occurrences
        .iter_mut()
        .find(|occurrence| occurrence.id == part.id)
        .unwrap()
        .name = None;
    let (text, _) = encode(&unnamed);
    assert!(
        text.contains("displayName = \"Bolt (M6)\""),
        "unnamed occurrence should carry definition displayName:\n{text}"
    );

    let mut named = unnamed;
    named
        .model
        .occurrences
        .iter_mut()
        .find(|occurrence| occurrence.id == part.id)
        .unwrap()
        .name = Some("Bolt:1".to_owned());
    let (text, report) = encode(&named);
    let kept = text.contains("Bolt (M6)");
    let reported = report.losses.iter().any(|loss| {
        loss.message.contains("Bolt (M6)") || loss.message.contains(part.prototype.as_str())
    });
    assert!(
        kept || reported,
        "named occurrence dropped definition name without report:\n{text}\n{:?}",
        report.losses
    );
}

#[test]
fn a_collider_approximation_on_an_occurrence_is_written_on_a_mesh_or_reported() {
    let source = format!(
        "#usda 1.0\ndef Xform \"Group\"\n{{\n    def Mesh \"A\"\n    {{\n        {MESH}\n    }}\n    def Mesh \"B\"\n    {{\n        {MESH}\n    }}\n}}\n"
    );
    let base = decode(&source).ir().clone();
    let group = base
        .model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.name.as_deref() == Some("Group"))
        .expect("Group occurrence");
    for (label, target) in [
        (
            "occurrence",
            PhysicsTarget::Occurrence {
                occurrence: group.id.clone(),
            },
        ),
        (
            "definition",
            PhysicsTarget::Definition {
                definition: group.prototype.clone(),
            },
        ),
    ] {
        let mut ir = base.clone();
        ir.model.colliders.push(Collider::new(
            crate::ids::collider("group_hull"),
            target.into(),
            ColliderShape::ConvexHull,
            true,
        ));
        let (text, _) = encode(&ir);
        assert!(
            !text.contains("PhysicsMeshCollisionAPI"),
            "{label}: put PhysicsMeshCollisionAPI on an Xform:\n{text}"
        );
        assert!(
            has(&losses(&ir), "export.physics-not-written"),
            "{label}: expected export.physics-not-written:\n{text}"
        );
    }
}

#[test]
fn a_collapsed_single_mesh_occurrence_writes_or_reports_approximations() {
    use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};

    let make_body_under_root = || {
        let mut ir = unit_cube().unwrap();
        let body = ir.geometry.bodies[0].id.clone();
        ir.geometry.bodies[0].name = Some("Part".to_owned());
        let root_def: cadmpeg_ir::ids::ProductDefinitionId =
            "test:model:product-definition#root".try_into().unwrap();
        let part_def: cadmpeg_ir::ids::ProductDefinitionId =
            "test:model:product-definition#part".try_into().unwrap();
        let part_occ: cadmpeg_ir::ids::OccurrenceId =
            "test:model:occurrence#part".try_into().unwrap();
        ir.state_root_definition(
            &service_decode_context(),
            root_def.clone(),
            ExternalDocument::default(),
        )
        .unwrap();
        ir.model.product_definitions[0].bodies.clear();
        ir.model.product_definitions[0].source_name = Some("Root".to_owned());
        ir.model.product_definitions[0]
            .occurrences
            .push(part_occ.clone());
        let mut child_def = ProductDefinition::new(part_def.clone(), Storage::Embedded);
        child_def.bodies.push(body.clone());
        ir.model.product_definitions.push(child_def);
        let mut occ = Occurrence::new(part_occ.clone(), part_def, None);
        occ.name = Some("Part".to_owned());
        ir.model.occurrences.push(occ);
        (ir, body, part_occ)
    };

    let options = SceneOptions {
        exact_brep: false,
        ..SceneOptions::DEFAULT
    };
    let encode_mesh = |ir: &CadIr| encode_with(ir, options);
    let losses_mesh = |ir: &CadIr| -> Vec<(String, String)> {
        encode_with(ir, options)
            .1
            .losses
            .into_iter()
            .map(|loss| (loss.code.to_string(), loss.message))
            .collect()
    };

    // Collapsed single-Mesh occurrence with no body approximation writes the approximation.
    let (mut ir, _, part_occ) = make_body_under_root();
    ir.model.colliders.push(Collider::new(
        crate::ids::collider("occ_box"),
        PhysicsTarget::Occurrence {
            occurrence: part_occ.clone(),
        }
        .into(),
        ColliderShape::BoundingBox,
        true,
    ));
    let (text, _) = encode_mesh(&ir);
    assert!(
        text.contains("def Mesh \"Part\"")
            && text.contains("PhysicsMeshCollisionAPI")
            && text.contains("uniform token physics:approximation = \"boundingCube\""),
        "single-Mesh occurrence should write boundingCube:\n{text}"
    );
    assert!(
        !has(&losses_mesh(&ir), "export.physics-not-written"),
        "unexpected export.physics-not-written:\n{:?}",
        losses_mesh(&ir)
    );

    // Collapsed single-Mesh occurrence whose body already has its own approximation reports the occurrence collider.
    let (mut ir, body, part_occ) = make_body_under_root();
    ir.model
        .colliders
        .push(collider(body.clone(), ColliderShape::ConvexHull));
    let occ_box = crate::ids::collider("occ_box");
    ir.model.colliders.push(Collider::new(
        occ_box.clone(),
        PhysicsTarget::Occurrence {
            occurrence: part_occ.clone(),
        }
        .into(),
        ColliderShape::BoundingBox,
        true,
    ));
    let (text, _) = encode_mesh(&ir);
    assert!(
        text.contains("uniform token physics:approximation = \"convexHull\""),
        "{text}"
    );
    assert!(
        !text.contains("boundingCube"),
        "should keep body approximation:\n{text}"
    );
    let notes = losses_mesh(&ir);
    assert!(
        notes.iter().any(|(code, msg)| {
            code.ends_with("export.physics-not-written") && msg.contains(occ_box.as_str())
        }),
        "expected dropped occurrence approximation to be reported, got {notes:?}"
    );

    // Two different approximations on one occurrence report the second.
    let (mut ir, _, part_occ) = make_body_under_root();
    let second_occ = crate::ids::collider("occ_box_second");
    ir.model.colliders.push(Collider::new(
        crate::ids::collider("occ_hull_first"),
        PhysicsTarget::Occurrence {
            occurrence: part_occ.clone(),
        }
        .into(),
        ColliderShape::ConvexHull,
        true,
    ));
    ir.model.colliders.push(Collider::new(
        second_occ.clone(),
        PhysicsTarget::Occurrence {
            occurrence: part_occ,
        }
        .into(),
        ColliderShape::BoundingBox,
        true,
    ));
    let (text, _) = encode_mesh(&ir);
    assert!(
        text.contains("uniform token physics:approximation = \"convexHull\""),
        "{text}"
    );
    let notes = losses_mesh(&ir);
    assert!(
        notes.iter().any(|(code, msg)| {
            code.ends_with("export.physics-not-written") && msg.contains(second_occ.as_str())
        }),
        "expected second occurrence approximation to be reported, got {notes:?}"
    );

    // Two different approximations on one body report the second.
    let (mut ir, body, _) = make_body_under_root();
    let second_body = crate::ids::collider("body_box_second");
    ir.model.colliders.push(Collider::new(
        crate::ids::collider("body_hull_first"),
        PhysicsTarget::Body { body: body.clone() }.into(),
        ColliderShape::ConvexHull,
        true,
    ));
    ir.model.colliders.push(Collider::new(
        second_body.clone(),
        PhysicsTarget::Body { body }.into(),
        ColliderShape::BoundingBox,
        true,
    ));
    let (text, _) = encode_mesh(&ir);
    assert!(
        text.contains("uniform token physics:approximation = \"convexHull\""),
        "{text}"
    );
    let notes = losses_mesh(&ir);
    assert!(
        notes.iter().any(|(code, msg)| {
            code.ends_with("export.physics-not-written") && msg.contains(second_body.as_str())
        }),
        "expected second body approximation to be reported, got {notes:?}"
    );
}

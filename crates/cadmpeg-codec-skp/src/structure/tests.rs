// SPDX-License-Identifier: Apache-2.0
//! Unit tests for `SketchUp` structure conversion (`src/structure.rs`).

use std::f64::consts::PI;
use std::num::NonZeroU64;

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::design::units::{Quantity, UnitSymbol};
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::presentation::hidden_layers;
use cadmpeg_ir::products::ProductDefinitionKind;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::{
    Body, BodyKind, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Point, Region, Sense, Shell,
    Vertex,
};
use cadmpeg_ir::up_axis::UpAxis;
use cadmpeg_ir::CadIr;

use super::apply_structure;
use crate::ids;
use crate::loss::SkpLossCode;
use crate::model::builder::ModelBuilder;
use crate::model::{
    AttrValue, DefBehaviour, DefIdx, DefinitionKind, DrawFlags, InstanceKind, LayerFolder,
    LayerFolderIdx, LineStyle, LineStyleIdx, OptionsProvider, Rgba, ShadowInfo, SkpFamily,
    SkpTransform,
};

fn approx(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

#[test]
fn converts_definitions_occurrences_transforms_and_body_ownership() {
    let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.571");
    b.metadata_mut().name = Some("Assembly Model".to_owned());
    b.metadata_mut().description = Some("Model description".to_owned());
    b.metadata_mut().guid = Some([
        0x53, 0xB1, 0xFE, 0xE9, 0x3C, 0xB4, 0x4E, 0xF5, 0x8F, 0x87, 0x4B, 0x70, 0x90, 0xA0, 0x15,
        0xCD,
    ]);

    let comp_def = b.add_definition(10, DefinitionKind::Component, "Bracket");
    let mut behaviour = DefBehaviour::default();
    behaviour.set_cuts_opening(true);
    behaviour.set_is_2d(true);
    behaviour.set_always_face_camera(true);
    behaviour.set_shadows_face_sun(true);
    behaviour.snap_to = 2;
    behaviour.no_scale_mask = 0x7f;
    b.set_definition_behaviour(comp_def, behaviour);
    let group_def = b.add_definition(20, DefinitionKind::Group, "Subgroup");
    let img_def = b.add_definition(30, DefinitionKind::Image, "Logo");
    let _unused_def = b.add_definition(40, DefinitionKind::Component, "Unused");

    // Non-uniform scale + shear + mirror + scale term (1/w = 0.01, tx = 2000 in -> 20 in = 508 mm)
    let scaled_13 = SkpTransform::from_skp_13([
        1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 2000.0, 0.0, 0.0, 0.01,
    ]);
    let shear_mirror = SkpTransform::from_skp_13([
        -2.0, 0.5, 0.0, 0.0, 3.0, 0.0, 0.0, 0.0, 1.5, 10.0, -4.0, 2.0, 1.0,
    ]);

    b.add_instance(
        DefIdx::ROOT,
        100,
        InstanceKind::Component,
        comp_def,
        scaled_13,
        (Some("ScaledBracket"), None, None),
    );
    b.add_instance(
        comp_def,
        101,
        InstanceKind::Group,
        group_def,
        shear_mirror,
        (Some("MirroredGroup"), None, None),
    );
    b.add_instance(
        DefIdx::ROOT,
        102,
        InstanceKind::Image,
        img_def,
        SkpTransform::identity(),
        (Some("Decal"), None, None),
    );
    // Missing definition target (out of bounds)
    let missing_def_idx = DefIdx(999);
    b.add_instance(
        DefIdx::ROOT,
        103,
        InstanceKind::Component,
        missing_def_idx,
        SkpTransform::identity(),
        (Some("Missing"), None, None),
    );
    // Cycle edge: group_def -> comp_def
    b.add_instance(
        group_def,
        104,
        InstanceKind::Component,
        comp_def,
        SkpTransform::identity(),
        (Some("CycleBack"), None, None),
    );
    // Invalid zero scale term
    b.add_instance(
        DefIdx::ROOT,
        105,
        InstanceKind::Component,
        comp_def,
        SkpTransform::from_skp_13([
            1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 5.0, 0.0, 0.0, 0.0,
        ]),
        (Some("BadScale"), None, None),
    );

    let mut model = b.build();
    model.definitions[comp_def.index()].path = Some("models/private/secret.skp".to_owned());
    model.definitions[comp_def.index()].description = "Steel bracket".to_owned();
    model.definitions[comp_def.index()].guid = Some([
        0x78, 0x56, 0x34, 0x12, 0x34, 0x12, 0x78, 0x46, 0x90, 0xAB, 0xCD, 0xEF, 0x01, 0x23, 0x45,
        0x67,
    ]);
    model.definitions[comp_def.index()].persistent_id = NonZeroU64::new(500);
    model.definitions[comp_def.index()].internal = true;

    let mut ir = CadIr::empty();
    let root_body = ids::body_id(0, 1);
    let comp_body = ids::body_id(10, 7);
    ir.geometry
        .bodies
        .push(Body::new(root_body.clone(), BodyKind::Sheet));
    ir.geometry
        .bodies
        .push(Body::new(comp_body.clone(), BodyKind::Sheet));

    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut losses = Vec::new();
    apply_structure(&ctx, &model, &mut ir, &mut losses).unwrap();

    assert_eq!(ir.up_axis, Some(UpAxis::Z));
    // Root + comp + group + img + unused = 5 definitions
    assert_eq!(ir.model.product_definitions.len(), 5);
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::InstanceDefinitionMissing.matches(l)));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::InstanceCycleSkipped.matches(l)));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::InstanceTransformInvalid.matches(l)));

    let root = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.is_root())
        .unwrap();
    assert_eq!(root.title.as_deref(), Some("Assembly Model"));
    assert_eq!(root.description.as_deref(), Some("Model description"));
    assert_eq!(root.bodies, vec![root_body]);
    assert_eq!(root.kind, Some(ProductDefinitionKind::Assembly));

    let comp = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.id == ids::definition_id(10))
        .unwrap();
    assert_eq!(comp.kind, Some(ProductDefinitionKind::Assembly));
    assert_eq!(comp.description.as_deref(), Some("Steel bracket"));
    assert_eq!(comp.bodies, vec![comp_body]);

    let unused = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.id == ids::definition_id(40))
        .unwrap();
    assert!(!ir
        .model
        .occurrences
        .iter()
        .any(|o| o.prototype == unused.id));

    let scaled_occ = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.id == ids::occurrence_id(0, 100))
        .unwrap();
    let rows = scaled_occ.transform.unwrap().affine_rows();
    assert!(approx(rows[0][0], 0.01, 1e-12));
    assert!(approx(rows[1][1], 0.01, 1e-12));
    assert!(approx(rows[2][2], 0.01, 1e-12));
    assert!(approx(rows[0][3], 20.0 * 25.4, 1e-9));

    let shear_occ = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.id == ids::occurrence_id(10, 101))
        .unwrap();
    let srows = shear_occ.transform.unwrap().affine_rows();
    assert!(approx(srows[0][0], -2.0, 1e-12));
    assert!(approx(srows[0][1], 0.5, 1e-12));
    assert!(approx(srows[1][1], 3.0, 1e-12));
    assert!(approx(srows[2][2], 1.5, 1e-12));
    assert!(approx(srows[0][3], 10.0 * 25.4, 1e-9));
    assert_eq!(shear_occ.transform.unwrap().orientation(), Some(-1.0));

    let bad_scale_occ = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.id == ids::occurrence_id(0, 105))
        .unwrap();
    assert!(bad_scale_occ.transform.is_none());

    // Stored source path is preserved as a definition attribute (matching peer codecs).
    assert!(ir.model.attributes.iter().any(|a| {
        a.target.entity == AttributeTarget::ProductDefinition(ids::definition_id(10))
            && a.name == "skp.definition.source_path"
            && a.values
                == vec![Some(AttributeValue::String(
                    "models/private/secret.skp".to_owned(),
                ))]
    }));
    // Behaviour & mixed-endian GUID
    assert!(ir.model.attributes.iter().any(|a| {
        a.target.entity == AttributeTarget::ProductDefinition(ids::definition_id(10))
            && a.name == "skp.behaviour.cuts_opening"
    }));
    assert!(ir.model.attributes.iter().any(|a| {
        a.target.entity == AttributeTarget::ProductDefinition(ids::definition_id(10))
            && a.name == "skp.guid"
            && a.values
                == vec![Some(AttributeValue::String(
                    "12345678-1234-4678-90ab-cdef01234567".to_owned(),
                ))]
    }));

    crate::decode::sort_ir_arenas(&mut ir);
    let report = validate_neutral(&ir).unwrap();
    assert!(
        report.findings.is_empty(),
        "validation findings: {:?}",
        report.findings
    );
}

#[test]
fn converts_tags_folders_visibility_line_styles_and_attributes() {
    let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.571");
    let untagged = b.add_layer(4, "Layer0", true, None);
    let walls = b.add_layer(
        20,
        "Walls",
        true,
        Some(Rgba {
            r: 200,
            g: 100,
            b: 50,
            a: 255,
        }),
    );
    let hidden_tag = b.add_layer(21, "HiddenTag", false, None);

    let comp = b.add_definition(10, DefinitionKind::Component, "WallComp");
    let inst_visible = b.add_instance(
        DefIdx::ROOT,
        100,
        InstanceKind::Component,
        comp,
        SkpTransform::identity(),
        (Some("OnHiddenFolder"), None, Some(walls)),
    );
    let inst_hidden_flag = b.add_instance(
        DefIdx::ROOT,
        101,
        InstanceKind::Component,
        comp,
        SkpTransform::identity(),
        (Some("HiddenDirect"), None, Some(untagged)),
    );
    let inst_hidden_tag = b.add_instance(
        DefIdx::ROOT,
        102,
        InstanceKind::Component,
        comp,
        SkpTransform::identity(),
        (Some("OnHiddenTag"), None, Some(hidden_tag)),
    );

    let nested_arr = vec![AttrValue::Int32(1), AttrValue::String("two".to_owned())];
    let mut model = b.build();
    model.definitions[0].instances[inst_hidden_flag.index()].flags =
        DrawFlags::from_bits(DrawFlags::HIDDEN);
    let inner_arr_span = model.push_attr_array(nested_arr);
    let outer_arr_span =
        model.push_attr_array([AttrValue::Int32(0), AttrValue::Array(inner_arr_span)]);
    let flat_arr_span =
        model.push_attr_array([AttrValue::Bool(true), AttrValue::Int32(7), AttrValue::Nil]);
    let doc_dicts = model.push_attr_dicts(vec![
        (
            "ModelProperties".to_owned(),
            vec![
                ("Name".to_owned(), AttrValue::String("DocTitle".to_owned())),
                (
                    "Contributors".to_owned(),
                    AttrValue::String("private-person".to_owned()),
                ),
                ("IsClassified".to_owned(), AttrValue::Bool(true)),
            ],
        ),
        (
            "GSU_ContributorsInfo".to_owned(),
            vec![(
                "LastModifiedByKey".to_owned(),
                AttrValue::String("private-user".to_owned()),
            )],
        ),
        (
            "dynamic_attributes".to_owned(),
            vec![
                ("lenx".to_owned(), AttrValue::Length(10.0)),
                ("flat".to_owned(), AttrValue::Array(flat_arr_span)),
                ("nested".to_owned(), AttrValue::Array(outer_arr_span)),
                ("ts".to_owned(), AttrValue::Time(1_700_000_000)),
                ("pt".to_owned(), AttrValue::Point3d([1.0, 2.0, 3.0])),
                ("vec".to_owned(), AttrValue::Vector3d([0.0, 0.0, 1.0])),
            ],
        ),
    ]);
    model.model_attr_dicts = doc_dicts;

    let classif_dicts = model.push_attr_dicts(vec![(
        "AppliedSchemaTypes".to_owned(),
        vec![(
            "IFC 2x3".to_owned(),
            AttrValue::String("IfcWall".to_owned()),
        )],
    )]);
    model.definitions[comp.index()].attr_dicts = classif_dicts;

    model.line_styles.push(LineStyle {
        entity_id: 50,
        persistent_id: NonZeroU64::new(50),
        name: "Dash".to_owned(),
        pattern: "12.0, -6.0".to_owned(),
        width_scale: Some(2.0),
        length_scale: Some(1.0),
        line_type: Some(0),
        user_flag: true,
    });
    model.layer_folders.push(LayerFolder {
        entity_id: 30,
        persistent_id: NonZeroU64::new(30),
        name: "Arch".to_owned(),
        visible: false,
        parent: None,
        layers: vec![walls],
    });
    model.layers[walls.index()].folder = Some(LayerFolderIdx(0));
    model.layers[walls.index()].line_style = Some(LineStyleIdx(0));
    model.active_layer = Some(walls);

    model.shadows = Some(ShadowInfo {
        shadow_time: Some(1_700_000_000),
        daylight_savings: Some(false),
        city: Some("Example City".to_owned()),
        country: Some("Exampleland".to_owned()),
        longitude: Some(-105.24),
        latitude: Some(40.02),
        tz_offset_hours: Some(-7.0),
        north_vector: Some([0.5, 0.866_025_403_784_438_6, 0.0]),
        north_angle_deg: None,
        display_shadows: Some(true),
        light: Some(80),
        dark: Some(20),
        ..ShadowInfo::default()
    });
    model.options.push(OptionsProvider {
        name: "UnitsOptions".to_owned(),
        entries: [
            ("LengthUnit".to_owned(), AttrValue::Int32(2)),
            ("LengthPrecision".to_owned(), AttrValue::Int32(1)),
            (
                "LengthSnapLength".to_owned(),
                AttrValue::Float64(1.0 / 25.4),
            ),
            ("SnapAngle".to_owned(), AttrValue::Float64(15.0)),
        ]
        .into_iter()
        .collect(),
    });

    let mut ir = CadIr::empty();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut losses = Vec::new();
    apply_structure(&ctx, &model, &mut ir, &mut losses).unwrap();

    // Folder hides `Walls` via `presentation::hidden_layers`.
    let hidden = hidden_layers(&ir.model.presentation_layers);
    assert!(hidden.iter().any(|id| id.as_str() == "skp:tag:layer#t20"));

    // All three instances are hidden (hidden folder, hidden flag, hidden tag).
    let _ = (inst_visible, inst_hidden_tag);
    assert_eq!(ir.model.occurrences.len(), 3);
    assert!(ir
        .model
        .occurrences
        .iter()
        .all(|occ| occ.visible == Some(false)));

    // Units & title fallback from ModelProperties
    let root = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.is_root())
        .unwrap();
    assert_eq!(root.title.as_deref(), Some("DocTitle"));
    assert_eq!(root.units.as_ref().map(|u| u.length), Some(UnitSymbol::Mm));

    // Snap length converted inches -> mm; SnapAngle deg -> rad; dynamic Length inches -> mm
    let len_attr = ir
        .model
        .attributes
        .iter()
        .find(|a| a.name == "dynamic_attributes.lenx")
        .unwrap();
    assert_eq!(
        len_attr.values,
        vec![AttributeValue::quantity(254.0, Quantity::LENGTH)]
    );
    let snap_ang = ir
        .model
        .attributes
        .iter()
        .find(|a| a.name == "skp.units.snap_angle")
        .unwrap();
    assert!(matches!(
        snap_ang.values.as_slice(),
        [Some(AttributeValue::Quantity { value, quantity })]
            if *quantity == Quantity::ANGLE && approx(value.get(), 15.0 * PI / 180.0, 1e-12)
    ));

    // Contributor dictionaries and keys are preserved (matching peer codecs).
    assert!(ir
        .model
        .attributes
        .iter()
        .any(|a| a.name == "ModelProperties.Contributors"));
    assert!(ir
        .model
        .attributes
        .iter()
        .any(|a| a.name == "GSU_ContributorsInfo.LastModifiedByKey"));

    // Classification emitted
    assert!(ir
        .model
        .attributes
        .iter()
        .any(|a| a.name == "skp.classification.type"
            && a.values == vec![Some(AttributeValue::String("IfcWall".to_owned()))]));

    // Nested array serialized and charged
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::AttributeNestedArray.matches(l)));

    // North angle computed clockwise from +Y: atan2(0.5, sqrt(3)/2) = 30 deg
    let north = ir
        .model
        .attributes
        .iter()
        .find(|a| a.name == "skp.location.north_angle_deg")
        .unwrap();
    assert!(matches!(
        north.values.as_slice(),
        [Some(AttributeValue::Float(v))] if approx(v.get(), 30.0, 1e-6)
    ));

    // Tag color binding exists
    assert!(ir.model.appearance_bindings.iter().any(|ab| {
        matches!(
            &ab.target.entity,
            cadmpeg_ir::appearance::AppearanceTarget::Record { arena, id }
                if arena.as_str() == "presentation_layers" && id.as_str() == "skp:tag:layer#t20"
        )
    }));

    crate::decode::sort_ir_arenas(&mut ir);
    let report = validate_neutral(&ir).unwrap();
    assert!(
        report.findings.is_empty(),
        "validation findings: {:?}",
        report.findings
    );
}

#[test]
fn tags_faces_and_edges_and_breaks_folder_cycles() {
    let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.571");
    let untagged = b.add_layer(4, "Layer0", true, None);
    let roofs = b.add_layer(30, "Roofs", true, None);
    let v0 = b.add_vertex(DefIdx::ROOT, 1, [0.0, 0.0, 0.0]);
    let v1 = b.add_vertex(DefIdx::ROOT, 2, [1.0, 0.0, 0.0]);
    let v2 = b.add_vertex(DefIdx::ROOT, 3, [0.0, 1.0, 0.0]);
    let e0 = b.add_edge(DefIdx::ROOT, 10, v0, v1, DrawFlags::default(), Some(roofs));
    let e1 = b.add_edge(DefIdx::ROOT, 11, v1, v2, DrawFlags::default(), None);
    let e2 = b.add_edge(DefIdx::ROOT, 12, v2, v0, DrawFlags::default(), None);
    let f0 = b.add_face(
        DefIdx::ROOT,
        20,
        [0.0, 0.0, 1.0, 0.0],
        &[&[(e0, false), (e1, false), (e2, false)]],
        [None, None],
        Some(roofs),
    );
    let f1 = b.add_face(
        DefIdx::ROOT,
        21,
        [0.0, 0.0, 1.0, 1.0],
        &[&[(e0, false), (e1, false), (e2, false)]],
        [None, None],
        None,
    );
    let mut model = b.build();
    let f0_attrs = model.push_attr_dicts(vec![(
        "AppliedSchemaTypes".to_owned(),
        vec![
            (
                "IFC 2x3".to_owned(),
                AttrValue::String("IfcRoof".to_owned()),
            ),
            ("IFC4".to_owned(), AttrValue::String("IfcSlab".to_owned())),
        ],
    )]);
    model.definitions[0].faces[f0.index()].attr_dicts = f0_attrs;
    let e0_attrs = model.push_attr_dicts(vec![(
        "meta".to_owned(),
        vec![("role".to_owned(), AttrValue::String("ridge".to_owned()))],
    )]);
    model.definitions[0].edges[e0.index()].attr_dicts = e0_attrs;
    // Create a 2-node folder parent cycle: 0 -> 1 -> 0.
    model.layer_folders.push(LayerFolder {
        entity_id: 100,
        persistent_id: None,
        name: "A".to_owned(),
        visible: true,
        parent: Some(LayerFolderIdx(1)),
        layers: Vec::new(),
    });
    model.layer_folders.push(LayerFolder {
        entity_id: 101,
        persistent_id: None,
        name: "B".to_owned(),
        visible: false,
        parent: Some(LayerFolderIdx(0)),
        layers: vec![roofs],
    });
    model.layers[roofs.index()].folder = Some(LayerFolderIdx(1));
    // Duplicate folder entity id should be skipped with a loss.
    model.layer_folders.push(LayerFolder {
        entity_id: 100,
        persistent_id: None,
        name: "ADup".to_owned(),
        visible: true,
        parent: None,
        layers: Vec::new(),
    });
    // ModelProperties.Description fallback + classification_schemas
    model.model_attr_dicts = model.push_attr_dicts(vec![(
        "ModelProperties".to_owned(),
        vec![(
            "Description".to_owned(),
            AttrValue::String("Fallback desc".to_owned()),
        )],
    )]);
    model
        .classification_schemas
        .push(crate::model::ClassificationSchema {
            name: "IFC 2x3".to_owned(),
            dir_path: Some("classifications/IFC 2x3".to_owned()),
            member_path: Some("classifications/IFC 2x3.skc".to_owned()),
        });

    let _ = (untagged, f1, e1, e2);
    let mut ir = CadIr::empty();
    let unmatched = ids::body_id(999, 1);
    let region_id = ids::region_id(999, 1);
    let shell_id = ids::shell_id(999, 1);
    let plane = PlaneSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let s20 = ids::surface_id(0, 20);
    let s21 = ids::surface_id(0, 21);
    ir.geometry
        .bodies
        .push(Body::new(unmatched.clone(), BodyKind::Sheet));
    ir.geometry.regions.push(Region::new(
        region_id.clone(),
        unmatched.clone(),
        vec![shell_id.clone()],
    ));
    ir.geometry.shells.push(Shell::with_members(
        shell_id.clone(),
        region_id,
        vec![
            ids::edge_id(0, 10),
            ids::edge_id(0, 11),
            ids::edge_id(0, 12),
        ],
        Vec::new(),
    ));
    ir.geometry.surfaces.push(Surface::new(
        s20.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)),
    ));
    ir.geometry.surfaces.push(Surface::new(
        s21.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)),
    ));
    ir.geometry.faces.push(Face::new(
        ids::face_id(0, 20),
        shell_id.clone(),
        s20,
        Sense::Forward,
        FaceLoops::PartialUnspecified { loops: Vec::new() },
    ));
    ir.geometry.faces.push(Face::new(
        ids::face_id(0, 21),
        shell_id,
        s21,
        Sense::Forward,
        FaceLoops::PartialUnspecified { loops: Vec::new() },
    ));
    let p1 = ids::point_id(0, 1);
    let p2 = ids::point_id(0, 2);
    let p3 = ids::point_id(0, 3);
    let gv1 = ids::vertex_id(0, 1);
    let gv2 = ids::vertex_id(0, 2);
    let gv3 = ids::vertex_id(0, 3);
    ir.geometry
        .points
        .push(Point::new(p1.clone(), FinitePoint3::ZERO, None));
    ir.geometry.points.push(Point::new(
        p2.clone(),
        FinitePoint3::new(Point3::new(25.4, 0.0, 0.0)).unwrap(),
        None,
    ));
    ir.geometry.points.push(Point::new(
        p3.clone(),
        FinitePoint3::new(Point3::new(0.0, 25.4, 0.0)).unwrap(),
        None,
    ));
    ir.geometry.vertices.push(Vertex::new(gv1.clone(), p1));
    ir.geometry.vertices.push(Vertex::new(gv2.clone(), p2));
    ir.geometry.vertices.push(Vertex::new(gv3.clone(), p3));
    for (eid, start, end) in [
        (10, gv1.clone(), gv2.clone()),
        (11, gv2, gv3.clone()),
        (12, gv3, gv1),
    ] {
        let mut edge = Edge::new(ids::edge_id(0, eid), EdgeCarrier::Free);
        edge.ends = Some(EdgeEnds { start, end });
        ir.geometry.edges.push(edge);
    }

    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut losses = Vec::new();
    crate::model::normalise::normalise_entity_ids(&ctx, &mut model, &mut losses).unwrap();
    apply_structure(&ctx, &model, &mut ir, &mut losses).unwrap();

    assert!(losses
        .iter()
        .any(|l| SkpLossCode::LayerFolderCycle.matches(l)));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::EntityIdRenumbered.matches(l)));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::StructureRecordDamaged.matches(l)));
    // Duplicate folder ADup is preserved with a freshly assigned unique ID.
    assert!(ir
        .model
        .presentation_layers
        .iter()
        .any(|l| l.name == "ADup"));
    let root = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.is_root())
        .unwrap();
    assert_eq!(root.description.as_deref(), Some("Fallback desc"));
    assert_eq!(root.bodies, vec![unmatched]);
    assert!(ir.model.attributes.iter().any(|a| {
        a.name == "skp.classification_schemas"
            && a.values == vec![Some(AttributeValue::String("IFC 2x3".to_owned()))]
    }));
    // Multi-schema classification emitted as parallel array values.
    assert!(ir.model.attributes.iter().any(|a| {
        a.target.entity == AttributeTarget::Face(ids::face_id(0, 20))
            && a.name == "skp.classification.schema"
            && a.values
                == vec![
                    Some(AttributeValue::String("IFC 2x3".to_owned())),
                    Some(AttributeValue::String("IFC4".to_owned())),
                ]
    }));
    // Untagged face 21 and edge 11/12 sit on Layer0; face 20 and edge 10 sit on Roofs.
    let layer0 = ir
        .model
        .presentation_layers
        .iter()
        .find(|l| l.name == "Layer0")
        .unwrap();
    assert_eq!(layer0.items.len(), 3);
    let roofs_layer = ir
        .model
        .presentation_layers
        .iter()
        .find(|l| l.name == "Roofs")
        .unwrap();
    assert_eq!(roofs_layer.items.len(), 2);

    crate::decode::sort_ir_arenas(&mut ir);
    let report = validate_neutral(&ir).unwrap();
    let errors: Vec<_> = report
        .findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .collect();
    assert!(errors.is_empty(), "validation errors: {errors:?}");
}

#[test]
fn handles_deep_nesting_classic_attributes_and_nonfinite_values() {
    let mut b = ModelBuilder::new(SkpFamily::Classic, "17.0.18899");
    let def_a = b.add_definition(10, DefinitionKind::Component, "LevelA");
    let def_b = b.add_definition(20, DefinitionKind::Component, "LevelB");
    let def_c = b.add_definition(30, DefinitionKind::Group, "LevelC");
    let _occ_a = b.add_instance(
        DefIdx::ROOT,
        100,
        InstanceKind::Component,
        def_a,
        SkpTransform::identity(),
        (Some("A"), None, None),
    );
    let occ_b = b.add_instance(
        def_a,
        101,
        InstanceKind::Component,
        def_b,
        SkpTransform::identity(),
        (Some("B"), None, None),
    );
    let _occ_c = b.add_instance(
        def_b,
        102,
        InstanceKind::Group,
        def_c,
        SkpTransform::identity(),
        (Some("C"), None, None),
    );
    // Duplicate instance id in root should be skipped with a loss.
    let _dup = b.add_instance(
        DefIdx::ROOT,
        100,
        InstanceKind::Component,
        def_a,
        SkpTransform::identity(),
        (Some("ADup"), None, None),
    );
    let mut model = b.build();
    model.definitions[def_a.index()].instances[occ_b.index()].flags =
        DrawFlags::from_bits(DrawFlags::HIDDEN);
    model.model_attr_dicts = model.push_attr_dicts(vec![(
        "classic_dict".to_owned(),
        vec![
            ("ratio".to_owned(), AttrValue::Float64(0.625)),
            ("bad_num".to_owned(), AttrValue::Float64(f64::NAN)),
            ("empty".to_owned(), AttrValue::Nil),
        ],
    )]);
    model.options.push(OptionsProvider {
        name: "UnitsOptions".to_owned(),
        entries: [("LengthUnit".to_owned(), AttrValue::Int32(99))]
            .into_iter()
            .collect(),
    });

    let mut ir = CadIr::empty();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut losses = Vec::new();
    crate::model::normalise::normalise_entity_ids(&ctx, &mut model, &mut losses).unwrap();
    apply_structure(&ctx, &model, &mut ir, &mut losses).unwrap();

    // Hidden parent B stays hidden; child C keeps its own visibility because def_b can be reused.
    let b_occ = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.id == ids::occurrence_id(10, 101))
        .unwrap();
    let c_occ = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.id == ids::occurrence_id(20, 102))
        .unwrap();
    assert_eq!(b_occ.visible, Some(false));
    assert_eq!(c_occ.visible, Some(true));

    assert!(losses
        .iter()
        .any(|l| SkpLossCode::UnknownLengthUnit.matches(l)));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::EntityIdRenumbered.matches(l)));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::StructureRecordDamaged.matches(l)));
    assert!(ir
        .model
        .occurrences
        .iter()
        .any(|o| o.name.as_deref() == Some("ADup")));
    assert!(ir.model.attributes.iter().any(|a| {
        a.name == "classic_dict.ratio"
            && matches!(a.values.as_slice(), [Some(AttributeValue::Float(v))] if approx(v.get(), 0.625, 1e-12))
    }));
    assert!(ir
        .model
        .attributes
        .iter()
        .any(|a| a.name == "classic_dict.bad_num" && a.values == vec![None]));
    assert!(ir
        .model
        .attributes
        .iter()
        .any(|a| a.name == "classic_dict.empty" && a.values == vec![None]));

    crate::decode::sort_ir_arenas(&mut ir);
    let report = validate_neutral(&ir).unwrap();
    assert!(
        report.findings.is_empty(),
        "validation findings: {:?}",
        report.findings
    );
}

#[test]
fn public_decode_skips_unnamed_root_folder_and_caps_nested_attr_json() {
    use std::io::Cursor;

    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    use crate::test_support::{build_meta_dat, build_model_dat, build_vff_skp, push_tlv};
    use crate::SkpCodec;

    let tlv = |tag: u16, payload: &[u8]| {
        let mut out = Vec::with_capacity(6 + payload.len());
        push_tlv(&mut out, tag, payload);
        out
    };
    let tlv_many = |items: &[(u16, Vec<u8>)]| {
        let mut out = Vec::new();
        for (tag, payload) in items {
            push_tlv(&mut out, *tag, payload);
        }
        out
    };
    let var_id = |id: u64| {
        let raw = id.to_le_bytes();
        let end = raw.iter().rposition(|&b| b != 0).map_or(1, |i| i + 1);
        raw[..end].to_vec()
    };

    let meta = build_meta_dat("25.0.0", 25, 0, 1, 17, "Inches", None, None);

    // Unnamed root folder wrapping named "Folder A" and tag "InA".
    let tag_rec = tlv(
        0x3C8C,
        &tlv_many(&[
            (0x05DC, tlv(0x05DE, &var_id(10))),
            (0x3C8D, b"InA".to_vec()),
            (0x3C8E, vec![0]),
        ]),
    );
    let mut mem_tag = vec![1u8];
    mem_tag.push(10u8);
    let folder_a = tlv(
        0x3E80,
        &tlv_many(&[
            (0x05DC, tlv(0x05DE, &var_id(20))),
            (0x3E81, b"Folder A".to_vec()),
            (0x3E82, vec![0]),
            (0x3E84, mem_tag),
        ]),
    );
    let unnamed_root = tlv(
        0x3E80,
        &tlv_many(&[
            (0x05DC, tlv(0x05DE, &var_id(19))),
            (0x3E81, Vec::new()),
            (0x3E82, vec![0]),
            (0x3E83, folder_a),
        ]),
    );
    let layers_sec = tlv(
        0x3A98,
        &tlv_many(&[(0x3A99, tag_rec), (0x3A9B, unnamed_root)]),
    );

    // Model attribute with deeply nested array containing quotes and control chars.
    let big_str = format!("quote\"ctrl\n{}", "x".repeat(4000));
    let elem_str = tlv(0x38A4, &tlv(0x38AD, big_str.as_bytes()));
    let mut inner_arr = Vec::new();
    for _ in 0..20 {
        inner_arr.extend_from_slice(&elem_str);
    }
    let inner_val = tlv(0x38A4, &tlv(0x38AE, &inner_arr));
    let outer_val = tlv(0x38A4, &tlv(0x38AE, &inner_val));
    let dict_entry = tlv_many(&[
        (0x36B6, b"blob".to_vec()),
        (0x38A4, tlv(0x38AE, &outer_val)),
    ]);
    let dict_rec = tlv(
        0x36B3,
        &tlv_many(&[(0x36B4, b"TestDict".to_vec()), (0x36B5, dict_entry)]),
    );
    let attrs_sec = tlv(0x36B1, &tlv(0x36B2, &dict_rec));

    let model_dat = build_model_dat(&[(0x01F8, &layers_sec), (0x0209, &attrs_sec)]);
    let skp = build_vff_skp(
        "25.0.0",
        1,
        17,
        &[("meta/meta.dat", &meta), ("model.dat", &model_dat)],
    );
    let decoded = SkpCodec
        .decode(&mut Cursor::new(&skp), &DecodeOptions::default())
        .expect("public VFF decode succeeds");
    let ir = decoded.ir();

    assert!(
        ir.model
            .presentation_layers
            .iter()
            .all(|l| !l.name.trim().is_empty()),
        "unnamed root folder must not be emitted"
    );
    let folder_layer = ir
        .model
        .presentation_layers
        .iter()
        .find(|l| l.id == ids::folder_layer_id(20))
        .expect("Folder A present");
    assert!(folder_layer.parent.is_none());

    let blob = ir
        .model
        .attributes
        .iter()
        .find(|a| a.name == "TestDict.blob")
        .expect("nested array attr present");
    let Some(AttributeValue::String(json_text)) = blob.values.first().and_then(Option::as_ref)
    else {
        panic!("expected JSON string for nested array");
    };
    assert!(
        json_text.len() <= 64 * 1024,
        "nested JSON exceeded cap: {}",
        json_text.len()
    );
    assert!(json_text.contains(r#"quote\"ctrl\n"#));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| SkpLossCode::AttributeNestedArray.matches(l)));
}

#[test]
fn public_decode_emits_canonical_guid_and_units_for_both_families() {
    use std::io::Cursor;

    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    use crate::model::format_guid_uuid;
    use crate::test_support::{
        build_classic_skp, build_meta_dat, build_model_dat, build_vff_skp, ClassicFixture,
    };
    use crate::SkpCodec;

    let raw_guid: [u8; 16] = [
        0xAA, 0xBB, 0xCC, 0xDD, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0x00, 0xAB,
        0xCD,
    ];
    let expected_guid = format_guid_uuid(raw_guid);
    assert_eq!(expected_guid, "ddccbbaa-2211-4433-5566-77889900abcd");

    // VFF fixture from test_support embeds `raw_guid` in tag 0x0066 and declares Inches units.
    let meta = build_meta_dat("25.0.0", 25, 0, 1, 17, "Inches", None, None);
    let vff = build_vff_skp(
        "25.0.0",
        1,
        17,
        &[
            ("meta/meta.dat", &meta),
            ("model.dat", &build_model_dat(&[])),
        ],
    );
    let dec_vff = SkpCodec
        .decode(&mut Cursor::new(&vff), &DecodeOptions::default())
        .expect("VFF decodes");
    let vff_attrs = &dec_vff.ir().source.as_ref().expect("source").attributes;
    assert_eq!(
        vff_attrs
            .get(&cadmpeg_core::nonblank_const!("skp.guid"))
            .map(String::as_str),
        Some(expected_guid.as_str())
    );
    assert_eq!(
        vff_attrs
            .get(&cadmpeg_core::nonblank_const!("skp.units"))
            .map(String::as_str),
        Some("Inches")
    );

    // Classic fixture carries zero GUID in test_support; verify formatted UUID shape matches.
    let classic = build_classic_skp(&ClassicFixture {
        version: "17.0.0",
        saved_path: "",
        timestamp: 0,
        class_entries: &[("CArcCurve", 3)],
        include_terminator: true,
        include_v18_prefix: false,
        thumbnail_format: None,
        thumbnail_bytes: None,
        trailing_bytes: &[],
    });
    let dec_cls = SkpCodec
        .decode(&mut Cursor::new(&classic), &DecodeOptions::default())
        .expect("classic decodes");
    let cls_guid = dec_cls
        .ir()
        .source
        .as_ref()
        .expect("source")
        .attributes
        .get(&cadmpeg_core::nonblank_const!("skp.guid"))
        .expect("classic skp.guid present");
    assert_eq!(cls_guid.len(), 36);
    assert_eq!(cls_guid.chars().filter(|&c| c == '-').count(), 4);

    // Classic unit name resolves from UnitsOptions LengthUnit codes (including Yards = 5).
    let b = ModelBuilder::new(SkpFamily::Classic, "17.0.0");
    let mut model = b.build();
    model.options.push(OptionsProvider {
        name: "UnitsOptions".to_owned(),
        entries: [("LengthUnit".to_owned(), AttrValue::Int32(5))]
            .into_iter()
            .collect(),
    });
    assert_eq!(super::length_unit_name(&model), Some("Yards"));
}

#[test]
fn structure_charges_index_tables_against_retained_byte_budget() {
    let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.0");
    b.add_layer(10, "Walls", true, None);
    let model = b.build();
    let mut ir = CadIr::empty();
    ir.geometry
        .bodies
        .push(Body::new(ids::body_id(0, 1), BodyKind::Sheet));
    ir.geometry.faces.push(Face::new(
        ids::face_id(0, 2),
        ids::shell_id(0, 1),
        ids::surface_id(0, 2),
        Sense::Forward,
        FaceLoops::PartialUnspecified { loops: Vec::new() },
    ));
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_retained_bytes = 16;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut losses = Vec::new();
    let err = apply_structure(&ctx, &model, &mut ir, &mut losses)
        .expect_err("tight retained-byte limit refuses structure index allocation");
    assert!(matches!(
        err,
        cadmpeg_core::CodecError::ResourceLimit(limit)
            if limit.dimension == cadmpeg_core::decode::ResourceDimension::RetainedBytes
    ));
}

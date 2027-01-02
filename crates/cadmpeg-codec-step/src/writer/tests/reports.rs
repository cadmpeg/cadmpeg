// SPDX-License-Identifier: Apache-2.0
//! STEP writer loss, schema, and strict-mode tests.

#![allow(clippy::default_trait_access)]

use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{AppearanceId, CurveId, ProceduralCurveId, RegionId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::tessellation::Tessellation;
use cadmpeg_ir::topology::{Region, Sense};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use crate::loss::StepLossCode;
use crate::test_support::has_loss;
use crate::StepSchema;

use crate::test_support::exchange::{decode_source, written_step};
use cadmpeg_test_support::appearance::{bare_appearance, bare_binding, in_one_instance};

pub(super) fn edgeless_doc() -> CadIr {
    use cadmpeg_ir::ids::{
        BodyId, CoedgeId, EdgeId, FaceId, LoopId, PointId, RegionId, ShellId, SurfaceId, VertexId,
    };
    use cadmpeg_ir::topology::{
        Body, Coedge, Edge, Face, Loop, Point, Region, Sense, Shell, Vertex,
    };
    let mut ir = CadIr::empty();
    ir.geometry.points.push(Point::new(
        PointId::mint("test:model:point#p0").expect("identity grammar"),
        cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))
            .expect("a finite position is a point"),
        None,
    ));
    ir.geometry.points.push(Point::new(
        PointId::mint("test:model:point#p1").expect("identity grammar"),
        cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(1.0, 0.0, 0.0))
            .expect("a finite position is a point"),
        None,
    ));
    ir.geometry.vertices.push(Vertex::new(
        VertexId::mint("test:model:vertex#v0").expect("identity grammar"),
        PointId::mint("test:model:point#p0").expect("identity grammar"),
    ));
    ir.geometry.vertices.push(Vertex::new(
        VertexId::mint("test:model:vertex#v1").expect("identity grammar"),
        PointId::mint("test:model:point#p1").expect("identity grammar"),
    ));
    ir.geometry.edges.push(Edge {
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            VertexId::mint("test:model:vertex#v0").expect("identity grammar"),
            VertexId::mint("test:model:vertex#v1").expect("identity grammar"),
        )),
        ..Edge::new(
            EdgeId::mint("test:model:edge#e0").expect("identity grammar"),
            cadmpeg_ir::topology::EdgeCarrier::unbounded(None),
        )
    });
    ir.geometry.surfaces.push(Surface::new(
        SurfaceId::mint("test:model:surface#s0").expect("identity grammar"),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
    ));
    ir.geometry.coedges.push(Coedge::new(
        CoedgeId::mint("test:model:coedge#ce0").expect("identity grammar"),
        LoopId::mint("test:model:loop#lp0").expect("identity grammar"),
        EdgeId::mint("test:model:edge#e0").expect("identity grammar"),
        CoedgeId::mint("test:model:coedge#ce0").expect("identity grammar"),
        Sense::Forward,
    ));
    ir.geometry.loops.push(Loop {
        id: LoopId::mint("test:model:loop#lp0").expect("identity grammar"),
        face: FaceId::mint("test:model:face#f0").expect("identity grammar"),
        boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
            cadmpeg_ir::topology::LoopRing::new(
                vec![CoedgeId::mint("test:model:coedge#ce0").expect("identity grammar")],
                Vec::new(),
            )
            .expect("valid loop ring"),
        ),
    });
    ir.geometry.faces.push(Face::new(
        FaceId::mint("test:model:face#f0").expect("identity grammar"),
        ShellId::mint("test:model:shell#sh0").expect("identity grammar"),
        SurfaceId::mint("test:model:surface#s0").expect("identity grammar"),
        Sense::Forward,
        cadmpeg_ir::topology::FaceLoops::unspecified(vec![
            LoopId::mint("test:model:loop#lp0").expect("identity grammar")
        ]),
    ));
    ir.geometry.shells.push(Shell::new(
        ShellId::mint("test:model:shell#sh0").expect("identity grammar"),
        RegionId::mint("test:model:region#l0").expect("identity grammar"),
    ));
    ir.geometry.regions.push(Region::new(
        RegionId::mint("test:model:region#l0").expect("identity grammar"),
        BodyId::mint("test:model:body#b0").expect("identity grammar"),
        vec![ShellId::mint("test:model:shell#sh0").expect("identity grammar")],
    ));
    ir.geometry.bodies.push(Body::new(
        BodyId::mint("test:model:body#b0").expect("identity grammar"),
        cadmpeg_ir::topology::BodyKind::Solid,
    ));
    ir
}

#[track_caller]
fn assert_carrier_not_written(report: &cadmpeg_ir::report::export::ExportReport, id: &str) {
    assert!(
        report.losses.iter().any(|loss| {
            loss.code == StepLossCode::GeometryCarrierNotWritten.kind()
                && loss.severity == cadmpeg_ir::report::Severity::Warning
                && loss.message.contains(id)
        }),
        "{id}: {:#?}",
        report.losses
    );
}

#[test]
fn writer_reports_unhandled_neutral_arenas_and_product_metadata() {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    ir.model.assets.push(
        cadmpeg_ir::assets::Asset::try_new(
            cadmpeg_ir::assets::AssetId::mint("test:model:asset#texture")
                .expect("identity grammar"),
            Some("texture".into()),
            Some("image/png".into()),
            cadmpeg_ir::assets::AssetContent::External {
                uri: cadmpeg_core::text::NonBlankString::new("urn:test:texture")
                    .expect("nonempty uri"),
            },
            None,
        )
        .expect("valid asset"),
    );
    let mut bom_properties = std::collections::BTreeMap::new();
    bom_properties.insert(cadmpeg_core::nonblank_literal!("stock_code"), "A-1".into());
    ir.model
        .product_definitions
        .push(cadmpeg_ir::products::ProductDefinition {
            id: "test:model:product#group"
                .try_into()
                .expect("valid identity"),
            kind: Some(cadmpeg_ir::products::ProductDefinitionKind::Group),
            source_name: Some("Group".into()),
            label: Some("Group".into()),
            description: None,
            part_number: None,
            title: None,
            bom_properties,
            bodies: Vec::new(),
            native_ref: None,
            storage: cadmpeg_ir::products::Storage::Embedded,
            occurrences: Vec::new(),
            instance_bodies: Vec::new(),
            representations: None,
            default_representation: None,
            units: None,
            general_tolerance: None,
            unstated: None,
            active: None,
            generated_from: None,
        });

    let report = written_step(&ir, StepSchema::Ap214).1;
    assert!(has_loss(
        &report.losses,
        StepLossCode::DocumentAssetOmitted.kind(),
        &["1 document asset"]
    ));
    assert!(has_loss(
        &report.losses,
        StepLossCode::ProductNonPartKind.kind(),
        &["non-part kind"]
    ));
    assert!(!has_loss(
        &report.losses,
        StepLossCode::ProductBomPropertyOmitted.kind(),
        &[]
    ));
    let report = written_step(&ir, StepSchema::Ap203Edition1).1;
    assert!(has_loss(
        &report.losses,
        StepLossCode::ProductBomPropertyOmitted.kind(),
        &[]
    ));
}

#[test]
fn writer_reports_a_product_title() {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    ir.model.product_definitions[0].title = Some("Bearing block".into());
    let report = written_step(&ir, StepSchema::Ap242Edition3).1;
    assert_eq!(
        report
            .losses
            .iter()
            .filter(|loss| loss.code == StepLossCode::ProductTitleOmitted.kind())
            .count(),
        1
    );
}

#[test]
fn writer_reports_unrepresented_topology_metadata() {
    let mut ir = decode_source(include_bytes!("../../../tests/fixtures/ap214_sheet.p21"))
        .into_parts()
        .0;
    ir.geometry.faces[0].tolerance =
        Some(cadmpeg_ir::scalar::PositiveLength::new(0.01).expect("positive finite tolerance"));
    ir.geometry.edges[0].tolerance =
        Some(cadmpeg_ir::scalar::PositiveLength::new(0.02).expect("positive finite tolerance"));
    ir.geometry.vertices[0].tolerance =
        Some(cadmpeg_ir::scalar::PositiveLength::new(0.03).expect("positive finite tolerance"));
    let edge_curve = ir.geometry.edges[0].curve().cloned().expect("edge curve");
    let coedge = ir
        .geometry
        .coedges
        .iter_mut()
        .find(|coedge| !coedge.pcurves.is_empty())
        .expect("pcurve-backed coedge");
    coedge.pcurves[0].isoparametric = Some(true);
    coedge.pcurves[0].parameter_range =
        Some(cadmpeg_ir::scalar::DirectedParameterRange::new([0.0, 1.0]).unwrap());
    coedge.use_curve = Some(cadmpeg_ir::topology::CoedgeUseCurve {
        curve: edge_curve,
        parameter_range: cadmpeg_ir::scalar::ParameterInterval::new([0.0, 1.0]).unwrap(),
    });

    let report = written_step(&ir, StepSchema::Ap214).1;
    assert!(has_loss(
        &report.losses,
        StepLossCode::PcurveUseNativeMetadata.kind(),
        &["1 pcurve use"]
    ));
    assert!(has_loss(
        &report.losses,
        StepLossCode::CoedgeUseCurveNotRepresented.kind(),
        &["1 coedge-local 3D curve use"]
    ));
    assert!(has_loss(
        &report.losses,
        StepLossCode::TopologyMetadataNotRepresented.kind(),
        &[
            "topology metadata",
            "face tolerance=1 (largest 0.01 mm)",
            "edge tolerance=1 (largest 0.02 mm)",
            "vertex tolerance=1 (largest 0.03 mm)"
        ]
    ));
}

#[test]
fn writer_reports_edge_loop_without_a_continuous_ordering() {
    let mut source = unit_cube().expect("unit cube fixture is admitted");
    let edge_id = source
        .geometry
        .loops
        .iter()
        .find(|loop_| loop_.coedges().len() >= 3)
        .and_then(|loop_| loop_.coedges().first())
        .and_then(|coedge_id| {
            source
                .geometry
                .coedges
                .iter()
                .find(|coedge| coedge.id == *coedge_id)
        })
        .map(|coedge| coedge.edge.clone())
        .expect("unit cube has a loop edge");
    source
        .geometry
        .edges
        .iter_mut()
        .find(|edge| edge.id == edge_id)
        .expect("loop edge exists")
        .ends
        .as_mut()
        .unwrap()
        .start = cadmpeg_ir::ids::VertexId::mint("test:model:vertex#missing-loop-vertex")
        .expect("identity grammar");

    let report = written_step(&source, StepSchema::Ap214).1;
    assert!(report.losses.iter().any(|loss| {
        loss.code == StepLossCode::LoopNoContinuousOrdering.kind()
            && loss.severity == cadmpeg_ir::report::Severity::Error
            && loss.message.contains("continuous vertex-to-vertex")
    }));
}

#[test]
fn ap242_writer_reports_unrepresented_tessellation_triangle_metadata() {
    use cadmpeg_ir::assets::{Asset, AssetContent, AssetId};
    use cadmpeg_ir::tessellation::{
        ColorAddressing, MeshColors, TessellationTextureAssignment, TessellationTriangleGroup,
        TextureCoordinateAddressing, TextureCoordinates,
    };

    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let texture = AssetId::mint("synthetic:test:asset#0").expect("identity grammar");
    ir.model.assets.push(
        Asset::try_new(
            texture.clone(),
            None,
            Some("image/png".into()),
            AssetContent::Embedded {
                data: cadmpeg_ir::assets::AssetData::new(vec![0]).expect("nonempty asset data"),
            },
            None,
        )
        .expect("valid asset"),
    );
    ir.model.tessellations.push(
        cadmpeg_ir::tessellation::Tessellation::new(
            cadmpeg_ir::ids::TessellationId::mint("synthetic:test:tessellation#triangle-metadata")
                .expect("valid identity"),
            cadmpeg_ir::tessellation::TessellationMesh::List {
                vertices: vec![
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(1.0, 0.0, 0.0),
                    Point3::new(0.0, 1.0, 0.0),
                ],
                triangles: vec![[0, 1, 2]],
            },
            Vec::new(),
        )
        .expect("valid tessellation")
        .with_triangle_groups(vec![TessellationTriangleGroup::new(
            Some("synthetic:test:group#0".into()),
            vec![0],
        )])
        .expect("valid triangle group partition")
        .with_texture_assignments(vec![TessellationTextureAssignment {
            source_id: Some("synthetic:test:texture-resource#0".into()),
            triangles: vec![0],
            ..TessellationTextureAssignment::new(texture)
        }])
        .expect("valid texture assignments")
        .with_texture_coordinates(vec![TextureCoordinates {
            values: vec![
                cadmpeg_ir::scalar::FinitePoint2::new(cadmpeg_ir::math::Point2::new(
                    0.0, 0.5
                ))
                .expect("finite coordinates");
                3
            ],
            ..TextureCoordinates::new(
                cadmpeg_core::text::NonBlankString::new("st").expect("a name"),
                TextureCoordinateAddressing::Vertex,
            )
        }])
        .expect("one coordinate pair per vertex")
        .with_colors(Some(MeshColors {
            values: vec![cadmpeg_ir::topology::Color::new(1.0, 0.0, 0.0, 1.0).expect("a colour")],
            ..MeshColors::new(ColorAddressing::Triangle)
        }))
        .expect("one colour per triangle"),
    );

    let report = written_step(&ir, StepSchema::Ap242Edition3).1;
    assert_eq!(
        report
            .losses
            .iter()
            .filter(|loss| {
                (loss.code == StepLossCode::TessellationTriangleGroups.kind()
                    || loss.code == StepLossCode::TessellationTextureAssignments.kind())
                    && loss.severity == cadmpeg_ir::report::Severity::Warning
            })
            .count(),
        2
    );
    assert!(
        report.losses.iter().any(|loss| {
            loss.code == StepLossCode::TessellationMetadataReduced.kind()
                && loss.message.ends_with("texture coordinates, colors")
        }),
        "{:#?}",
        report.losses
    );
}

#[test]
fn writer_reports_occurrence_whose_owner_has_no_local_product() {
    use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
    use cadmpeg_ir::ExternalDocument;

    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let product =
        cadmpeg_ir::ids::ProductDefinitionId::mint("test:model:product-definition#product-child")
            .expect("identity grammar");
    let child = cadmpeg_ir::ids::OccurrenceId::mint("test:model:occurrence#local-child")
        .expect("identity grammar");
    let mut part = ProductDefinition::new(product.clone(), Storage::Embedded);
    part.kind = Some(cadmpeg_ir::products::ProductDefinitionKind::Part);
    part.source_name = Some("Child part".into());
    part.label = Some("Child part".into());
    part.bodies = vec![ir.geometry.bodies[0].id.clone()];
    // Validation refuses occurrences on an `External` definition (§8.1); the
    // writer still reports the occurrence it cannot place.
    let mut unresolved = ProductDefinition::new(
        cadmpeg_ir::ids::ProductDefinitionId::mint("test:model:product-definition#unresolved")
            .expect("identity grammar"),
        Storage::External(ExternalDocument::default()),
    );
    unresolved.occurrences.push(child.clone());
    ir.model.product_definitions.extend([part, unresolved]);
    ir.model
        .occurrences
        .push(Occurrence::new(child, product, Some(Transform::identity())));

    let report = written_step(&ir, StepSchema::Ap214).1;
    assert!(has_loss(
        &report.losses,
        StepLossCode::AssemblyOccurrenceOmittedNoParentProduct.kind(),
        &["local-child", "parent has no local product definition"]
    ));
}

#[test]
fn writer_names_only_the_region_without_shells_beside_a_bounded_region() {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let lost = RegionId::mint("test:brep:region#lost").expect("lost region id");
    let body = ir.geometry.bodies[0].id.clone();
    let shells = Vec::new();
    let bounded = ir.geometry.regions[0].id.clone();
    ir.geometry
        .regions
        .push(Region::new(lost.clone(), body, shells));

    let report = written_step(&ir, StepSchema::Ap214).1;

    let loss = report
        .losses
        .iter()
        .find(|loss| loss.code == StepLossCode::RegionNoShellList.kind())
        .expect("the lost region is reported");
    assert!(loss.message.contains(lost.as_str()));
    assert!(!loss.message.contains(bounded.as_str()));
}

#[test]
fn writer_reports_topology_without_an_emitted_region() {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    ir.geometry.regions.clear();

    let report = written_step(&ir, StepSchema::Ap214).1;
    assert!(has_loss(
        &report.losses,
        StepLossCode::TopologyUnreachableFromRegion.kind(),
        &[
            "topology not reachable from any emitted region shape item",
            "face(s)",
            "vertex(s)"
        ]
    ));
}

#[test]
fn an_edge_before_a_pole_is_reachable() {
    use cadmpeg_ir::topology::AnchoredVertexUse;

    let mut ir = decode_source(include_bytes!("../../../tests/fixtures/ap214_sheet.p21"))
        .into_parts()
        .0;
    let coedges = ir.geometry.loops[0].coedges().to_vec();
    let pole = AnchoredVertexUse::new(ir.geometry.vertices[0].id.clone(), coedges[0].clone());
    ir.geometry.loops[0]
        .replace_ring(coedges, vec![pole])
        .expect("ring with a pole");

    let report = written_step(&ir, StepSchema::Ap214).1;
    assert!(
        report
            .losses
            .iter()
            .all(|loss| loss.code != StepLossCode::TopologyUnreachableFromRegion.kind()),
        "{:?}",
        report.losses
    );
}

#[test]
fn writer_reports_wire_region_without_connected_edges() {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    ir.geometry.bodies[0].kind = cadmpeg_ir::topology::BodyKind::Wire;
    ir.geometry.faces.clear();
    ir.geometry.shells[0].members = vec![cadmpeg_ir::topology::ShellMember::WireEdge {
        id: cadmpeg_ir::ids::EdgeId::mint("test:model:edge#missing-edge")
            .expect("identity grammar"),
    }];

    let report = written_step(&ir, StepSchema::Ap214).1;
    assert!(has_loss(
        &report.losses,
        StepLossCode::WireRegionNoConnectedEdgeSet.kind(),
        &["wire region(s) had no writable connected edge set"]
    ));
}

#[test]
fn writer_reports_wire_region_with_missing_shell_record() {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    ir.geometry.bodies[0].kind = cadmpeg_ir::topology::BodyKind::Wire;
    ir.geometry.regions[0].set_shells(vec![cadmpeg_ir::ids::ShellId::mint(
        "test:model:shell#missing-shell",
    )
    .expect("identity grammar")]);

    let report = written_step(&ir, StepSchema::Ap214).1;
    assert!(has_loss(
        &report.losses,
        StepLossCode::WireRegionMissingShell.kind(),
        &["missing shell records", "missing-shell"]
    ));
}

#[test]
fn writer_reports_hidden_body_without_step_item() {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let body = ir.geometry.bodies[0].id.clone();
    ir.geometry.bodies[0].visible = Some(false);
    ir.geometry.regions.clear();

    let report = written_step(&ir, StepSchema::Ap214).1;
    assert!(has_loss(
        &report.losses,
        StepLossCode::HiddenBodyOmitted.kind(),
        &[body.as_str()]
    ));
}

#[test]
fn writer_reports_dangling_appearance_binding() {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let binding = "test:model:appearance-binding#dangling";
    let appearance = AppearanceId::mint("test:model:appearance#missing").expect("identity grammar");
    ir.model.appearance_bindings.push(bare_binding(
        binding,
        AppearanceTarget::Body(ir.geometry.bodies[0].id.clone()),
        appearance.clone(),
    ));

    let report = written_step(&ir, StepSchema::Ap214).1;
    assert!(has_loss(
        &report.losses,
        StepLossCode::AppearanceBindingMissingAsset.kind(),
        &[binding, appearance.as_str()]
    ));
}

#[test]
fn writer_reports_appearance_without_base_color() {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let appearance =
        AppearanceId::mint("test:model:appearance#colorless").expect("identity grammar");
    let binding = "test:model:appearance-binding#colorless";
    ir.model
        .appearances
        .push(bare_appearance(appearance.clone(), None, None));
    ir.model.appearance_bindings.push(bare_binding(
        binding,
        AppearanceTarget::Face(ir.geometry.faces[0].id.clone()),
        appearance.clone(),
    ));

    let report = written_step(&ir, StepSchema::Ap214).1;
    assert!(has_loss(
        &report.losses,
        StepLossCode::AppearanceBindingNoBaseColor.kind(),
        &[binding, appearance.as_str()]
    ));
}

fn duplicate_target_style_ir(target_kind: &str, reverse: bool, same_color: bool) -> CadIr {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let model = &ir.geometry;
    let target = match target_kind {
        "body" => AppearanceTarget::Body(model.bodies[0].id.clone()),
        "face" => AppearanceTarget::Face(model.faces[0].id.clone()),
        "surface" => AppearanceTarget::Surface(model.surfaces[0].id.clone()),
        "curve" => AppearanceTarget::Curve(model.curves[0].id.clone()),
        "edge" => AppearanceTarget::Edge(model.edges[0].id.clone()),
        "point" => AppearanceTarget::Point(model.points[0].id.clone()),
        "vertex" => AppearanceTarget::Vertex(model.vertices[0].id.clone()),
        other => panic!("no target {other}"),
    };
    let red = AppearanceId::mint("test:model:appearance#red").expect("identity grammar");
    let blue = AppearanceId::mint("test:model:appearance#blue").expect("identity grammar");
    for (id, color) in [
        (
            red.clone(),
            cadmpeg_ir::topology::Color::new(1.0, 0.0, 0.0, 1.0).expect("valid color"),
        ),
        (
            blue.clone(),
            cadmpeg_ir::topology::Color::new(
                if same_color { 1.0 } else { 0.0 },
                0.0,
                if same_color { 0.0 } else { 1.0 },
                1.0,
            )
            .expect("valid color"),
        ),
    ] {
        ir.model
            .appearances
            .push(bare_appearance(id, None, Some(color)));
    }
    let mut bindings = vec![
        bare_binding("test:model:binding#red", target.clone(), red),
        bare_binding("test:model:binding#blue", target, blue),
    ];
    if reverse {
        bindings.reverse();
    }
    ir.model.appearance_bindings = bindings;
    ir
}

#[test]
fn the_first_of_two_bindings_colours_its_target() {
    let targets = [
        "body", "face", "surface", "curve", "edge", "point", "vertex",
    ];
    for target_kind in targets {
        for reverse in [false, true] {
            let (output, report) = written_step(
                &duplicate_target_style_ir(target_kind, reverse, false),
                StepSchema::Ap214,
            );
            let (written, other, reported) = if reverse {
                ("('',0.,0.,1.)", "('',1.,0.,0.)", "test:model:binding#red")
            } else {
                ("('',1.,0.,0.)", "('',0.,0.,1.)", "test:model:binding#blue")
            };
            assert!(output.contains(&format!("COLOUR_RGB{written}")), "{output}");
            assert!(!output.contains(&format!("COLOUR_RGB{other}")));
            assert_eq!(report.losses.len(), 1, "unexpected losses: {report:?}");
            assert!(has_loss(
                &report.losses,
                StepLossCode::AppearanceBindingTargetConflict.kind(),
                &[target_kind, reported]
            ));
        }
    }

    for target_kind in &targets[1..] {
        let (equivalent_output, equivalent_report) = written_step(
            &duplicate_target_style_ir(target_kind, false, true),
            StepSchema::Ap214,
        );
        assert!(equivalent_report.losses.is_empty(), "{equivalent_report:?}");
        assert_eq!(equivalent_output.matches("= STYLED_ITEM(").count(), 1);
    }
}

#[test]
fn a_display_colour_stands_before_a_bound_appearance() {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let appearance = AppearanceId::mint("test:model:appearance#glass").expect("identity grammar");
    ir.model.appearances.push(bare_appearance(
        appearance.clone(),
        Some("glass"),
        cadmpeg_ir::topology::Color::new(0.2, 0.4, 0.6, 1.0),
    ));
    ir.model.appearance_bindings.push(bare_binding(
        "test:model:binding#glass",
        AppearanceTarget::Body(ir.geometry.bodies[0].id.clone()),
        appearance,
    ));
    ir.geometry.bodies[0].color = cadmpeg_ir::topology::Color::new(0.2, 0.4, 0.6, 0.5);

    let (output, report) = written_step(&ir, StepSchema::Ap214);
    assert!(report.losses.is_empty(), "{report:?}");
    assert!(output.contains("COLOUR_RGB('glass',0.2,0.4,0.6)"));
    assert!(output.contains("SURFACE_STYLE_TRANSPARENT(0.5)"));
}

#[test]
fn a_binding_on_one_instance_does_not_colour_the_body() {
    let mut ir = duplicate_target_style_ir("body", false, false);
    let body = ir.geometry.bodies[0].id.clone();
    ir.model.appearance_bindings[0].target = in_one_instance(AppearanceTarget::Body(body));

    let (output, report) = written_step(&ir, StepSchema::Ap214);
    assert!(output.contains("COLOUR_RGB('',0.,0.,1.)"));
    assert!(!output.contains("COLOUR_RGB('',1.,0.,0.)"));
    assert_eq!(report.losses.len(), 1, "unexpected losses: {report:?}");
    assert!(has_loss(
        &report.losses,
        StepLossCode::AppearanceBindingInstanceOmitted.kind(),
        &["test:model:binding#red"]
    ));
}

#[test]
fn an_appearance_of_a_definition_colours_its_bodies() {
    let mut ir = duplicate_target_style_ir("body", false, false);
    cadmpeg_ir::examples::add_document_root(&mut ir);
    ir.geometry.faces[0].color = cadmpeg_ir::topology::Color::new(0.0, 1.0, 0.0, 1.0);
    let definition = ir.model.product_definitions[0].id.clone();
    ir.model.appearance_bindings.truncate(1);
    ir.model.appearance_bindings[0].target = AppearanceTarget::Definition(definition).into();

    let (output, _) = written_step(&ir, StepSchema::Ap214);
    assert_eq!(
        output.matches("STYLED_ITEM").count(),
        ir.geometry.faces.len()
    );
    assert!(output.contains("COLOUR_RGB('',1.,0.,0.)"));
    assert!(output.contains("COLOUR_RGB('',0.,1.,0.)"));
}

#[test]
fn writer_reports_tessellations_without_body_links() {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    ir.model.tessellations.push(
        Tessellation::new(
            cadmpeg_ir::ids::TessellationId::mint("test:step:tessellation#metadata")
                .expect("valid identity"),
            cadmpeg_ir::tessellation::TessellationMesh::List {
                vertices: vec![
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(1.0, 0.0, 0.0),
                    Point3::new(0.0, 1.0, 0.0),
                ],
                triangles: vec![[0, 1, 2]],
            },
            vec![cadmpeg_ir::tessellation::TessellationChannel::new(
                cadmpeg_ir::tessellation::ChannelAddressing::Vertex {},
                2,
                cadmpeg_ir::codec_name!("test:channel"),
                None,
                vec![0; 6],
            )
            .expect("valid channel")],
        )
        .expect("valid tessellation")
        .with_of(cadmpeg_ir::tessellation::Meshed::Body {
            body: cadmpeg_ir::ids::BodyId::mint("test:model:body#test:missing-body")
                .expect("identity grammar"),
            faces: vec![ir.geometry.faces[0].id.clone()],
        })
        .with_chordal_deflection(Some(0.01))
        .unwrap(),
    );

    let report = written_step(&ir, StepSchema::Ap242Edition3).1;
    assert!(has_loss(
        &report.losses,
        StepLossCode::TessellationBodyLinkUnwritable.kind(),
        &["has no writable AP242 tessellation link"]
    ));
}

#[test]
fn writer_reports_each_enclosing_topology_reduction() {
    let mut outer_face = unit_cube().expect("unit cube fixture is admitted");
    outer_face.geometry.faces[0].loops = cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new());
    let report = written_step(&outer_face, StepSchema::Ap214).1;
    assert!(report.losses.iter().any(|loss| {
        loss.code == StepLossCode::FaceNoWritableBounds.kind()
            && loss.severity == cadmpeg_ir::report::Severity::Error
            && loss.message.contains("has no writable bounds")
    }));

    let mut inner_loop = unit_cube().expect("unit cube fixture is admitted");
    let outer = inner_loop.geometry.faces[0]
        .loops
        .stated()
        .next()
        .expect("cube face boundary")
        .clone();
    let missing =
        cadmpeg_ir::ids::LoopId::mint("step:data:loop#missing-inner").expect("identity grammar");
    inner_loop.geometry.faces[0].loops =
        cadmpeg_ir::topology::FaceLoops::unspecified(vec![outer.clone(), missing.clone()]);
    let report = written_step(&inner_loop, StepSchema::Ap214).1;
    assert!(report.losses.iter().any(|loss| {
        loss.code == StepLossCode::FaceOmittedUnclassifiedLoop.kind()
            && loss.severity == cadmpeg_ir::report::Severity::Error
            && loss.message.contains("has no writable topology")
    }));
    inner_loop.geometry.faces[0].loops =
        cadmpeg_ir::topology::FaceLoops::classified(outer, vec![missing]);
    let report = written_step(&inner_loop, StepSchema::Ap214).1;
    assert!(report.losses.iter().any(|loss| {
        loss.code == StepLossCode::FaceOmittedInnerLoop.kind()
            && loss.severity == cadmpeg_ir::report::Severity::Warning
            && loss.message.contains("has no writable topology")
    }));

    let mut missing_edge = unit_cube().expect("unit cube fixture is admitted");
    missing_edge.geometry.coedges[0].edge =
        cadmpeg_ir::ids::EdgeId::mint("step:data:edge#missing").expect("identity grammar");
    let report = written_step(&missing_edge, StepSchema::Ap214).1;
    assert!(has_loss(
        &report.losses,
        StepLossCode::LoopEdgeMissingForOrder.kind(),
        &["loop", "edge"]
    ));

    let mut missing_void = unit_cube().expect("unit cube fixture is admitted");
    missing_void.geometry.regions[0].push_shell(
        cadmpeg_ir::ids::ShellId::mint("step:data:shell#missing-void").expect("identity grammar"),
    );
    let report = written_step(&missing_void, StepSchema::Ap214).1;
    assert!(report.losses.iter().any(|loss| {
        loss.code == StepLossCode::RegionOmittedVoidShell.kind()
            && loss.severity == cadmpeg_ir::report::Severity::Error
            && loss.message.contains("omitted void shell")
    }));
}

#[test]
fn a_parabola_pcurve_under_an_unequal_scale_is_written_as_a_spline() {
    let mut ir = decode_source(include_bytes!("../../../tests/fixtures/ap214_sheet.p21"))
        .into_parts()
        .0;
    ir.geometry.pcurves[0].geometry = cadmpeg_ir::geometry::pcurve::PcurveGeometry::Transformed(
        cadmpeg_ir::geometry::pcurve::PlacedPcurve::try_new(
            Box::new(cadmpeg_ir::geometry::pcurve::PcurveGeometry::Parabola(
                cadmpeg_ir::geometry::pcurve::ParabolaPcurve::try_new(
                    cadmpeg_ir::math::Point2::new(0.0, 0.0),
                    cadmpeg_ir::math::Point2::new(1.0, 0.0),
                    cadmpeg_ir::math::Point2::new(0.0, 1.0),
                    1.0,
                )
                .unwrap(),
            )),
            cadmpeg_ir::transform::Transform2::affine([[2.0, 0.0, 0.0], [0.0, 3.0, 0.0]])
                .expect("affine transform"),
        )
        .expect("placed pcurve"),
    );

    let (output, report) = written_step(&ir, StepSchema::Ap214);
    assert!(output.contains("PCURVE") && output.contains("B_SPLINE_CURVE"));
    assert!(!report
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::PcurveCarrierUnwritable.kind()));
}

/// The unit cube with its z=0 face on a procedural sum surface, each side of
/// that face stating a straight parameter curve. `first_range` replaces the
/// interval of the first one. Returns the model and the index of that face.
fn cube_face_on_a_sum_surface(first_range: Option<[f64; 2]>) -> (CadIr, usize) {
    use cadmpeg_ir::geometry::analytic::LineCurve;
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::surface_payloads::SumSurfaceConstruction;
    use cadmpeg_ir::geometry::ProceduralSurface;
    use cadmpeg_ir::ids::{PcurveId, ProceduralSurfaceId};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::{DirectedParameterRange, IncreasingParameterInterval};
    use cadmpeg_ir::topology::PcurveUse;

    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let face_index = ir
        .geometry
        .faces
        .iter()
        .position(|face| {
            let Some(loop_id) = face.loops.stated().next() else {
                return false;
            };
            let Some(lp) = ir.geometry.loops.iter().find(|l| &l.id == loop_id) else {
                return false;
            };
            lp.coedges().iter().all(|cid| {
                let Some(c) = ir.geometry.coedges.iter().find(|c| &c.id == cid) else {
                    return false;
                };
                let Some(e) = ir.geometry.edges.iter().find(|e| e.id == c.edge) else {
                    return false;
                };
                e.vertices().all(|vid| {
                    let Some(v) = ir.geometry.vertices.iter().find(|v| &v.id == vid) else {
                        return false;
                    };
                    ir.geometry
                        .points
                        .iter()
                        .find(|p| p.id == v.point)
                        .is_some_and(|p| p.position().get().z == 0.0)
                })
            })
        })
        .expect("unit cube has a z=0 face");
    let shared_surface = ir.geometry.faces[face_index].surface.clone();
    let first_curve = CurveId::mint("test:model:curve#sum-u").unwrap();
    let mut curve_u = Curve::new(
        first_curve.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
        )),
    );
    curve_u.parameter_range = Some(IncreasingParameterInterval::new([0.0, 10.0]).unwrap());
    let second_curve = CurveId::mint("test:model:curve#sum-v").unwrap();
    let mut curve_v = Curve::new(
        second_curve.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0)).unwrap(),
        )),
    );
    curve_v.parameter_range = Some(IncreasingParameterInterval::new([0.0, 10.0]).unwrap());
    ir.geometry.curves.push(curve_u);
    ir.geometry.curves.push(curve_v);
    let construction = ProceduralSurfaceId::mint("test:model:construction#sum").unwrap();
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::Sum(
            SumSurfaceConstruction::try_new(
                first_curve,
                second_curve,
                Vector3::new(0.0, 0.0, 0.0),
                None,
            )
            .unwrap(),
        ),
        None,
    ));
    ir.geometry
        .surfaces
        .iter_mut()
        .find(|s| s.id == shared_surface)
        .unwrap()
        .geometry = SurfaceGeometry::Procedural {
        construction,
        cache: None,
    };
    let point_of_vertex = |vid: &cadmpeg_ir::ids::VertexId| {
        let v = ir.geometry.vertices.iter().find(|v| &v.id == vid).unwrap();
        ir.geometry
            .points
            .iter()
            .find(|p| p.id == v.point)
            .unwrap()
            .position()
            .get()
    };
    let face0_loop = ir.geometry.faces[face_index]
        .loops
        .stated()
        .next()
        .unwrap()
        .clone();
    let face0_coedges: Vec<_> = ir
        .geometry
        .loops
        .iter()
        .find(|l| l.id == face0_loop)
        .unwrap()
        .coedges()
        .to_vec();
    for (idx, cid) in face0_coedges.iter().enumerate() {
        let coedge = ir
            .geometry
            .coedges
            .iter()
            .find(|c| &c.id == cid)
            .unwrap()
            .clone();
        let edge = ir
            .geometry
            .edges
            .iter()
            .find(|e| e.id == coedge.edge)
            .unwrap();
        let ends = edge.ends.as_ref().unwrap();
        let p0 = point_of_vertex(&ends.start);
        let p1 = point_of_vertex(&ends.end);
        let dir = p1.vector_from(p0);
        let len = dir.norm();
        let pid = PcurveId::mint(format!("test:model:pcurve#side{idx}")).unwrap();
        ir.geometry.pcurves.push(Pcurve {
            id: pid.clone(),
            geometry: PcurveGeometry::Line(
                LinePcurve::try_new(
                    Point2::new(p0.x, p0.y),
                    Point2::new(dir.x / len, dir.y / len),
                )
                .unwrap(),
            ),
            metadata: PcurveMetadata::default(),
        });
        let range = if idx == 0 {
            first_range.unwrap_or([0.0, len])
        } else {
            [0.0, len]
        };
        ir.geometry
            .coedges
            .iter_mut()
            .find(|c| &c.id == cid)
            .unwrap()
            .pcurves = vec![PcurveUse {
            parameter_range: Some(DirectedParameterRange::new(range).unwrap()),
            ..PcurveUse::new(pid)
        }];
    }
    (ir, face_index)
}

#[test]
fn shared_procedural_surface_omits_only_the_failing_faces_pcurve_with_a_loss() {
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
    use cadmpeg_ir::ids::{CoedgeId, FaceId, LoopId, PcurveId};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::DirectedParameterRange;
    use cadmpeg_ir::topology::{FaceLoops, PcurveUse};

    let (mut ir, face_index) = cube_face_on_a_sum_surface(Some([0.0, 1.0e-9]));
    let bad_face_id = ir.geometry.faces[face_index].id.clone();
    let face0_loop = ir.geometry.faces[face_index]
        .loops
        .stated()
        .next()
        .unwrap()
        .clone();
    let face0_coedge = ir
        .geometry
        .coedges
        .iter()
        .find(|c| c.owner_loop == face0_loop)
        .unwrap()
        .clone();
    let bad_pcurve_id = face0_coedge.pcurves[0].pcurve.clone();
    let point_of_vertex = |vid: &cadmpeg_ir::ids::VertexId| {
        let v = ir.geometry.vertices.iter().find(|v| &v.id == vid).unwrap();
        ir.geometry
            .points
            .iter()
            .find(|p| p.id == v.point)
            .unwrap()
            .position()
            .get()
    };
    let edge0 = ir
        .geometry
        .edges
        .iter()
        .find(|e| e.id == face0_coedge.edge)
        .unwrap();
    let ends0 = edge0.ends.as_ref().unwrap();
    let len0 = point_of_vertex(&ends0.end).distance(point_of_vertex(&ends0.start));
    let mut face1 = ir.geometry.faces[face_index].clone();
    face1.id = FaceId::mint("test:model:face#good").unwrap();
    let loop1_id = LoopId::mint("test:model:loop#good").unwrap();
    let coedge1_id = CoedgeId::mint("test:model:coedge#good").unwrap();
    let mut loop1 = ir
        .geometry
        .loops
        .iter()
        .find(|l| l.id == face0_loop)
        .unwrap()
        .clone();
    loop1.id = loop1_id.clone();
    loop1.face = face1.id.clone();
    loop1
        .replace_ring(vec![coedge1_id.clone()], Vec::new())
        .unwrap();
    let good_pcurve_id = PcurveId::mint("test:model:pcurve#good").unwrap();
    let p0 = point_of_vertex(&ends0.start);
    let p1 = point_of_vertex(&ends0.end);
    let dir = p1.vector_from(p0);
    ir.geometry.pcurves.push(Pcurve {
        id: good_pcurve_id.clone(),
        geometry: PcurveGeometry::Line(
            LinePcurve::try_new(
                Point2::new(p0.x, p0.y),
                Point2::new(dir.x / len0, dir.y / len0),
            )
            .unwrap(),
        ),
        metadata: PcurveMetadata::default(),
    });
    let mut coedge1 = face0_coedge;
    coedge1.id = coedge1_id;
    coedge1.owner_loop = loop1_id.clone();
    coedge1.pcurves = vec![PcurveUse {
        parameter_range: Some(DirectedParameterRange::new([0.0, len0]).unwrap()),
        ..PcurveUse::new(good_pcurve_id)
    }];
    face1.loops = FaceLoops::unspecified(vec![loop1_id]);
    ir.geometry.faces.push(face1);
    ir.geometry.loops.push(loop1);
    ir.geometry.coedges.push(coedge1);

    let (output, report) = written_step(&ir, StepSchema::Ap214);
    assert!(
        output.contains("B_SPLINE_SURFACE"),
        "shared procedural surface must remain fitted when one face passes"
    );
    assert!(
        report.losses.iter().any(|loss| {
            loss.code == StepLossCode::PcurveCarrierUnwritable.kind()
                && loss.message.contains(bad_face_id.as_str())
                && loss.message.contains(bad_pcurve_id.as_str())
        }),
        "bad face's pcurve omission must be reported naming face {} and pcurve {}: {:?}",
        bad_face_id.as_str(),
        bad_pcurve_id.as_str(),
        report.losses
    );
    assert!(
        !output.contains(bad_pcurve_id.as_str()),
        "omitted pcurve id must not appear in STEP output"
    );
}

#[test]
fn a_trim_that_leaves_its_edge_between_its_ends_is_written_with_a_loss() {
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs, PcurveNurbsPoles};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::FinitePoint2;

    let (mut ir, face_index) = cube_face_on_a_sum_surface(None);
    let face_id = ir.geometry.faces[face_index].id.clone();
    let id = "test:model:pcurve#side1";
    let coedge = ir
        .geometry
        .coedges
        .iter()
        .find(|c| c.pcurves.iter().any(|u| u.pcurve.as_str() == id))
        .unwrap();
    let length = coedge.pcurves[0].parameter_range.unwrap().endpoints()[1];
    let pcurve = ir
        .geometry
        .pcurves
        .iter_mut()
        .find(|p| p.id.as_str() == id)
        .unwrap();
    let PcurveGeometry::Line(line) = &pcurve.geometry else {
        panic!("the fixture states lines");
    };
    let origin = line.origin().get();
    let direction = *line.direction().as_raw();
    // The middle pole stands 2 mm towards the middle of the face.
    let middle = Point2::new(
        origin.u + direction.u * length * 0.5,
        origin.v + direction.v * length * 0.5,
    );
    let inward = |at: f64| {
        if at == 5.0 {
            0.0
        } else {
            (5.0 - at).signum() * 2.0
        }
    };
    let poles = [
        origin,
        Point2::new(middle.u + inward(middle.u), middle.v + inward(middle.v)),
        Point2::new(
            origin.u + direction.u * length,
            origin.v + direction.v * length,
        ),
    ];
    pcurve.geometry = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::new(
            2,
            vec![0.0, 0.0, 0.0, length, length, length],
            PcurveNurbsPoles::Polynomial {
                points: poles
                    .into_iter()
                    .map(|p| FinitePoint2::new(p).unwrap())
                    .collect(),
            },
            false,
        )
        .unwrap(),
    };

    let (output, report) = written_step(&ir, StepSchema::Ap214);
    assert!(output.contains("B_SPLINE_SURFACE"));
    assert_eq!(output.matches("PCURVE(").count(), 4, "{:?}", report.losses);
    assert!(
        report.losses.iter().any(|loss| {
            loss.code == StepLossCode::PcurveGlobalFidelityUnproved.kind()
                && loss.message.contains(face_id.as_str())
                && loss.message.contains(id)
                && loss.message.contains("1.0000 mm")
        }),
        "{:?}",
        report.losses
    );
}

#[test]
fn ap203e1_does_not_emit_invisibility_entities() {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    ir.geometry.bodies[0].visible = Some(false);
    let (output, report) = written_step(&ir, StepSchema::Ap203Edition1);
    assert!(!output.contains("INVISIBILITY"));
    assert!(report
        .losses
        .iter()
        .any(|loss| loss.message.contains("hidden body visibility")));
}

#[test]
fn ap203e1_reports_hidden_appearance_visibility_loss() {
    use cadmpeg_ir::appearance::{AppearanceBinding, AppearanceTarget};

    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let appearance = AppearanceId::mint("test:model:appearance#hidden").expect("identity grammar");
    ir.model.appearances.push(bare_appearance(
        appearance.clone(),
        None,
        Some(cadmpeg_ir::topology::Color::new(0.4, 0.5, 0.6, 1.0).expect("valid color")),
    ));
    ir.model.appearance_bindings.push(AppearanceBinding {
        visible: Some(false),
        ..bare_binding(
            "test:model:appearance-binding#hidden-face",
            AppearanceTarget::Face(ir.geometry.faces[0].id.clone()),
            appearance,
        )
    });

    let (output, report) = written_step(&ir, StepSchema::Ap203Edition1);
    assert!(!output.contains("INVISIBILITY"));
    assert!(report
        .losses
        .iter()
        .any(|loss| { loss.code == StepLossCode::HiddenAppearanceVisibilityUnsupported.kind() }));
}

#[test]
fn ap203e1_reports_hidden_presentation_layer_visibility_loss() {
    use cadmpeg_ir::ids::LayerId;
    use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};

    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let body = ir.geometry.bodies[0].id.clone();
    ir.model.presentation_layers.push(PresentationLayer {
        visible: Some(false),
        items: std::collections::BTreeSet::from([PresentationItem::Body { body }.into()]),
        ..PresentationLayer::new(
            LayerId::mint("test:model:layer#hidden").expect("identity grammar"),
            "hidden layer".into(),
        )
    });
    let (output, report) = written_step(&ir, StepSchema::Ap203Edition1);
    assert!(!output.contains("INVISIBILITY"));
    assert!(report.losses.iter().any(|loss| {
        loss.code == StepLossCode::HiddenPresentationLayerVisibilityUnsupported.kind()
    }));
}

#[test]
fn step_writer_rejects_unknown_datum_reference_modifiers() {
    use cadmpeg_ir::pmi::modifiers::DatumModifier;
    use cadmpeg_ir::pmi::PmiDefinition;

    let mut ir = decode_source(include_bytes!(
        "../../../tests/fixtures/ap242_semantic_pmi.p21"
    ))
    .into_parts()
    .0;
    let system = ir
        .model
        .pmi
        .iter_mut()
        .find(|annotation| matches!(annotation.definition, PmiDefinition::DatumSystem { .. }))
        .expect("datum system");
    let PmiDefinition::DatumSystem { references } = &mut system.definition else {
        panic!("unexpected branch")
    };
    references[0].modifiers.push(DatumModifier::Native(
        crate::pmi_words::native("unknown_modifier").expect("a name"),
    ));

    let (output, report) = written_step(&ir, StepSchema::Ap242Edition3);
    assert!(report
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::PmiAnnotationNotWritten.kind()));
    assert!(!output.contains(".UNKNOWN_MODIFIER."));
    assert!(!output.contains("DATUM_REFERENCE_MODIFIER_WITH_VALUE"));
}

/// PMI is dropped whole when the target schema has no semantic PMI. The drop is
/// charged as `pmi.annotation-not-written` for every annotation, and strict mode
/// refuses the write. The schemas are driven by `supports_semantic_pmi`, so this
/// covers every non-AP242 target rather than one sampled schema.
#[test]
fn pmi_dropped_by_schema_without_semantic_pmi_is_charged() {
    let ir = decode_source(include_bytes!(
        "../../../tests/fixtures/ap242_semantic_pmi.p21"
    ))
    .into_parts()
    .0;
    let annotations = ir.model.pmi.len();
    assert!(annotations > 0);

    for schema in [
        StepSchema::Ap203Edition1,
        StepSchema::Ap203Edition2,
        StepSchema::Ap214,
        StepSchema::Ap242Edition1,
        StepSchema::Ap242Edition2,
        StepSchema::Ap242Edition3,
    ] {
        if schema.supports_semantic_pmi() {
            continue;
        }
        let (_, report) = written_step(&ir, schema);
        let charged = report
            .losses
            .iter()
            .filter(|loss| loss.code == StepLossCode::PmiAnnotationNotWritten.kind())
            .count();
        assert_eq!(charged, 1, "{}", schema.file_schema());
        assert!(report.losses.iter().any(|loss| {
            loss.code == StepLossCode::PmiAnnotationNotWritten.kind()
                && ir
                    .model
                    .pmi
                    .iter()
                    .all(|annotation| loss.message.contains(annotation.id.as_str()))
        }));
    }
}

#[test]
fn edge_without_curve_is_reported_and_omitted() {
    let ir = edgeless_doc();
    let (_, report) = written_step(&ir, StepSchema::Ap214);
    assert!(report
        .losses
        .iter()
        .any(|l| l.message.contains("edge(s) have no typed 3D curve")));
    assert!(has_loss(
        &report.losses,
        StepLossCode::EdgeNo3dCurve.kind(),
        &["was omitted because it has no 3D curve"]
    ));
}

#[test]
fn edge_without_vertices_is_reported_and_omitted() {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let edge = ir.geometry.edges[0].id.clone();
    ir.geometry.edges[0].ends = None;
    let (_, report) = written_step(&ir, StepSchema::Ap214);
    assert!(report.losses.iter().any(|loss| {
        loss.code == StepLossCode::EdgeNoVertex.kind()
            && loss.message == format!("edge {edge} was omitted because it has no vertex")
    }));
}

#[test]
fn subds_tessellations_and_source_associations_are_reported_as_losses() {
    let source_object = cadmpeg_ir::SourceObjectAssociation::new(
        cadmpeg_ir::codec_id!("rhino"),
        cadmpeg_core::text::NonBlankString::new("object-0").expect("nonempty source identity"),
    );
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    ir.geometry.push_cage_object(
        cadmpeg_ir::SubdSurface {
            source_object: Some(source_object.clone()),
            ..cadmpeg_ir::SubdSurface::new(
                cadmpeg_ir::ids::SubdId::mint("test:step:subd#0").expect("identity grammar"),
                cadmpeg_ir::SubdScheme::CatmullClark,
                cadmpeg_ir::subd::SubdCage::default(),
            )
        },
        cadmpeg_ir::ids::BodyId::mint("test:step:body#cage").expect("identity grammar"),
        cadmpeg_ir::ids::RegionId::mint("test:step:region#cage").expect("identity grammar"),
        cadmpeg_ir::ids::ShellId::mint("test:step:shell#cage").expect("identity grammar"),
    );
    ir.model.tessellations.push(
        Tessellation::new(
            cadmpeg_ir::ids::TessellationId::mint("test:step:tessellation#0")
                .expect("valid identity"),
            cadmpeg_ir::tessellation::TessellationMesh::List {
                vertices: Vec::new(),
                triangles: Vec::new(),
            },
            Vec::new(),
        )
        .expect("valid tessellation")
        .with_source_object(Some(source_object)),
    );

    let (bytes, report) = written_step(&ir, StepSchema::Ap214);
    let text = &bytes;
    assert!(!text.contains("OPEN_SHELL") && !text.contains("SHELL_BASED_SURFACE_MODEL"));
    assert!(report.losses.iter().any(|loss| {
        loss.code.category() == cadmpeg_ir::report::loss::LossCategory::Geometry
            && loss.severity == cadmpeg_ir::report::Severity::Warning
            && loss
                .message
                .contains("1 subdivision surface(s) were omitted")
    }));
    assert!(report.losses.iter().any(|loss| {
        loss.code.category() == cadmpeg_ir::report::loss::LossCategory::Geometry
            && loss.severity == cadmpeg_ir::report::Severity::Warning
            && loss
                .message
                .contains("tessellation 'test:step:tessellation#0' requires an AP242 target")
    }));
    assert!(report.losses.iter().any(|loss| {
        loss.code.category() == cadmpeg_ir::report::loss::LossCategory::Metadata
            && loss
                .message
                .contains("2 source-object association(s) were not represented")
    }));
}

#[test]
fn face_on_unknown_surface_is_skipped_and_reported() {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let target = ir.geometry.faces[0].surface.as_str().to_owned();
    for s in &mut ir.geometry.surfaces {
        if s.id.as_str() == target {
            s.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
        }
    }
    let (s, report) = written_step(&ir, StepSchema::Ap214);

    assert_eq!(
        s.matches("ADVANCED_FACE").count(),
        5,
        "the unknown-surface face should be omitted"
    );
    let unknown_notes: Vec<_> = report
        .losses
        .iter()
        .filter(|l| l.message.contains("rest on an unknown"))
        .collect();
    assert_eq!(
        unknown_notes.len(),
        1,
        "loss must be aggregated into a single counted note, got: {:?}",
        report.losses
    );
    assert!(unknown_notes[0].message.contains("1 face(s)"));
    assert!(report.losses.iter().any(|loss| {
        loss.code == StepLossCode::ShellOmittedUnclassifiedFace.kind()
            && loss.severity == cadmpeg_ir::report::Severity::Error
            && loss.message.contains("omitted face")
    }));
}

#[test]
fn unsupported_nested_and_polygonal_carriers_are_skipped_without_panicking() {
    let mut polygonal = unit_cube().expect("unit cube fixture is admitted");
    let surface_id = polygonal.geometry.faces[0].surface.clone();
    polygonal
        .geometry
        .surfaces
        .iter_mut()
        .find(|surface| surface.id == surface_id)
        .unwrap()
        .geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Polygonal(
        cadmpeg_ir::geometry::sampled::PolygonalSurface::new(
            vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
            ],
            vec![[0, 1, 2]],
            0.1,
        )
        .expect("valid polygonal surface"),
    ));
    let report = written_step(&polygonal, StepSchema::Ap214).1;
    assert!(report.losses.iter().any(|loss| {
        loss.code.category() == cadmpeg_ir::report::loss::LossCategory::Geometry
            && loss.message.contains("unknown or STEP-unsupported surface")
    }));

    let mut nested_unknown = unit_cube().expect("unit cube fixture is admitted");
    let curve_id = nested_unknown.geometry.edges[0].curve().cloned().unwrap();
    nested_unknown
        .geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == curve_id)
        .unwrap()
        .geometry = CurveGeometry::Solved(SolvedCurveGeometry::Transformed(
        cadmpeg_ir::geometry::PlacedCurve::try_new(
            Box::new(SolvedCurveGeometry::Unknown { record: None }),
            cadmpeg_ir::transform::Transform::identity(),
        )
        .expect("placed curve"),
    ));
    let report = written_step(&nested_unknown, StepSchema::Ap214).1;
    assert!(report.losses.iter().any(|loss| {
        loss.code.category() == cadmpeg_ir::report::loss::LossCategory::Geometry
            && loss.message.contains("STEP-unsupported transform")
    }));
}

#[test]
fn procedural_surface_outside_the_writable_set_is_reported_not_panicked() {
    let mut ir = CadIr::empty();
    let surface_id = SurfaceId::mint("step:test:surface#unsupported").expect("identity grammar");
    let component_id = SurfaceId::mint("step:test:surface#component").expect("identity grammar");
    ir.geometry.surfaces.push(Surface::new(
        component_id.clone(),
        SurfaceGeometry::Solved(cadmpeg_test_support::model::xy_plane()),
    ));
    let construction_id =
        cadmpeg_ir::ids::ProceduralSurfaceId::mint("step:test:construction-surface#unsupported")
            .expect("identity grammar");
    ir.geometry.surfaces.push(Surface::new(
        surface_id.clone(),
        SurfaceGeometry::Procedural {
            construction: construction_id.clone(),
            cache: None,
        },
    ));
    ir.geometry
        .procedural_surfaces
        .push(cadmpeg_ir::geometry::ProceduralSurface::new(
            construction_id,
            cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Compound(
                cadmpeg_ir::geometry::surface_payloads::CompoundSurfacePayload::try_new(
                    vec![cadmpeg_ir::geometry::procedural_curves::CompoundComponent {
                        parameter: 0.0,
                        component: component_id,
                    }],
                    None,
                )
                .unwrap(),
            ),
            None,
        ));

    let report = written_step(&ir, StepSchema::Ap214).1;
    assert_carrier_not_written(&report, surface_id.as_str());
}

#[test]
fn procedural_curve_outside_the_writable_set_is_reported_not_panicked() {
    let mut ir = CadIr::empty();
    let curve_id = CurveId::mint("step:test:curve#unsupported").expect("identity grammar");
    let construction_id = ProceduralCurveId::mint("step:test:construction-curve#unsupported")
        .expect("identity grammar");
    ir.geometry.curves.push(Curve::new(
        curve_id.clone(),
        CurveGeometry::Procedural {
            construction: construction_id.clone(),
            cache: None,
        },
    ));
    ir.geometry
        .procedural_curves
        .push(cadmpeg_ir::geometry::ProceduralCurve::new(
            construction_id,
            cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Exact {
                cache: None,
            },
        ));

    let report = written_step(&ir, StepSchema::Ap214).1;
    assert_carrier_not_written(&report, curve_id.as_str());
}

#[test]
fn a_reversed_torus_parameter_frame_is_reported_as_normalized() {
    use cadmpeg_ir::geometry::analytic::TorusSurface;
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let torus = TorusSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        6.0,
        2.0,
    )
    .unwrap();
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
        TorusSurface::with_parameter_frame_reversed(
            torus.center(),
            *torus.frame(),
            torus.major_radius(),
            torus.minor_radius(),
            true,
        ),
    ));

    let (_, report) = written_step(&ir, StepSchema::Ap214);

    assert!(report.losses.iter().any(|loss| {
        loss.code.category() == cadmpeg_ir::report::loss::LossCategory::Geometry
            && loss.message.contains("normalized to positive STEP radii")
    }));
}

fn replica_transform() -> Transform {
    Transform::affine([
        [0.0, -2.0, 0.0, 10.0],
        [2.0, 0.0, 0.0, 20.0],
        [0.0, 0.0, 2.0, 30.0],
    ])
    .expect("a scaled rotation is a similarity transform")
}

fn transformed_surface_ir(basis: SolvedSurfaceGeometry) -> CadIr {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(
        cadmpeg_ir::geometry::PlacedSurface::try_new(Box::new(basis), replica_transform())
            .expect("placed surface"),
    ));
    ir
}

fn transformed_surface_report(
    basis: SolvedSurfaceGeometry,
) -> (cadmpeg_ir::report::export::ExportReport, String) {
    let ir = transformed_surface_ir(basis);
    let (text, report) = written_step(&ir, StepSchema::Ap214);
    (report, text)
}

fn transformed_cone_basis(ratio: f64, half_angle: f64) -> SolvedSurfaceGeometry {
    cadmpeg_test_support::model::z_cone(2.0, ratio, half_angle)
}

#[test]
fn a_face_on_a_transformed_cone_outside_wr2_is_left_out() {
    let ir = transformed_surface_ir(transformed_cone_basis(1.0, std::f64::consts::FRAC_PI_2));
    super::cones::assert_first_surface_faces_omitted(&ir);
}

#[test]
fn transformed_elliptical_cone_basis_is_reported() {
    let (report, text) = transformed_surface_report(transformed_cone_basis(0.4, 0.5));

    assert!(text.contains("SURFACE_REPLICA"));
    assert!(text.contains("CONICAL_SURFACE"));
    assert!(report
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::EllipticalConeReduced.kind()));
}

#[test]
fn transformed_signed_sphere_basis_is_reported() {
    let (report, text) = transformed_surface_report(SolvedSurfaceGeometry::Sphere(
        cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            -2.0,
        )
        .unwrap(),
    ));

    assert!(text.contains("SURFACE_REPLICA"));
    assert!(text.contains("SPHERICAL_SURFACE"));
    assert!(report
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::AnalyticSurfaceNormalized.kind()));
}

fn degenerate_torus_report(
    minor_radius: f64,
) -> (cadmpeg_ir::report::export::ExportReport, String) {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
        cadmpeg_ir::geometry::analytic::TorusSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
            minor_radius,
        )
        .unwrap(),
    ));
    let owner = ir.geometry.surfaces[0].id.clone();
    ir.geometry
        .add_procedural_surface(
            &owner,
            cadmpeg_ir::geometry::ProceduralSurface::new(
                cadmpeg_ir::ids::ProceduralSurfaceId::mint(
                    "test:model:procedural-surface#degenerate_torus",
                )
                .expect("identity grammar"),
                cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::DegenerateTorus {
                    select_outer: true,
                },
                None,
            ),
        )
        .expect("a torus carrier admits a degenerate torus construction");

    let (text, report) = written_step(&ir, StepSchema::Ap214);
    (report, text)
}

#[test]
fn degenerate_torus_wider_than_its_major_radius_is_not_reported() {
    let (report, text) = degenerate_torus_report(2.0);

    assert!(text.contains("DEGENERATE_TOROIDAL_SURFACE"));
    assert!(!report
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::AnalyticSurfaceNormalized.kind()));
}

#[test]
fn degenerate_torus_with_a_negative_tube_radius_is_reported() {
    let (report, text) = degenerate_torus_report(-2.0);

    assert!(text.contains("DEGENERATE_TOROIDAL_SURFACE"));
    assert!(report
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::AnalyticSurfaceNormalized.kind()));
}

#[test]
fn a_face_on_a_cone_cache_outside_wr2_of_an_unwritable_construction_is_left_out() {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
        cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
            1.0,
            std::f64::consts::FRAC_PI_2,
        )
        .unwrap(),
    ));
    let owner = ir.geometry.surfaces[0].id.clone();
    ir.geometry
        .add_procedural_surface(
            &owner,
            cadmpeg_ir::geometry::ProceduralSurface::new(
                cadmpeg_ir::ids::ProceduralSurfaceId::mint(
                    "test:model:procedural-surface#compound",
                )
                .expect("identity grammar"),
                cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Compound(
                    cadmpeg_ir::geometry::surface_payloads::CompoundSurfacePayload::try_new(
                        vec![cadmpeg_ir::geometry::procedural_curves::CompoundComponent {
                            parameter: 0.0,
                            component: ir.geometry.surfaces[1].id.clone(),
                        }],
                        None,
                    )
                    .unwrap(),
                ),
                None,
            ),
        )
        .expect("a cone carrier admits a compound construction");

    super::cones::assert_first_surface_faces_omitted(&ir);
}

#[test]
fn procedural_construction_reduction_is_reported() {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let owner = ir.geometry.curves[0].id.clone();
    let procedural = cadmpeg_ir::geometry::ProceduralCurve::new(
        ProceduralCurveId::mint("test:model:procedural-curve#generated_int_cur")
            .expect("identity grammar"),
        cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Intersection {
            context: cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext::try_new(
                std::array::from_fn(|_| {
                    cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide::new()
                }),
                [0.0, 1.0],
                std::array::from_fn(|_| Vec::new()),
            )
            .unwrap(),
            asm: None,
            cache: Some(
                cadmpeg_ir::geometry::legacy_cache::LegacyCache::try_new(0.01)
                    .expect("fit tolerance"),
            ),
        },
    );
    ir.geometry
        .add_procedural_curve(&owner, procedural)
        .unwrap();

    let (_, report) = written_step(&ir, StepSchema::Ap214);
    assert!(report.losses.iter().any(|loss| {
        loss.message
            .contains("reduced to their solved STEP carriers")
    }));
}

#[test]
fn source_native_record_reduction_is_reported() {
    use cadmpeg_core::nonblank_literal;
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let arenas = ir
        .native
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
        .arenas_mut();
    for (arena, id) in [
        (nonblank_literal!("asm_histories"), "f3d:test:asm-history#0"),
        (nonblank_literal!("unknowns"), "f3d:test:unknown#0"),
    ] {
        let id = cadmpeg_ir::ids::Identity::new(id).expect("valid identity");
        let record = cadmpeg_ir::NativeRecord::new(id, Default::default());
        arenas.insert(arena, vec![record.expect("valid native identity")]);
    }
    ir.finalize();

    let (_, report) = written_step(&ir, StepSchema::Ap214);
    let omitted = report
        .losses
        .iter()
        .filter(|loss| loss.code.to_string() == "export/native.records-omitted")
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        omitted,
        ["the STEP write omits 1 native record(s) of `f3d` arena `asm_histories` which the STEP writer does not write"]
    );
}

/// Two vertices that four edges join, two each way, with the uses of the two
/// ways apart in the list: more than one closed walk uses each edge once.
#[test]
fn a_loop_out_of_order_with_more_than_one_walk_is_reported() {
    use cadmpeg_ir::topology::{LoopBoundary, LoopRing};

    let mut ir = unit_cube().expect("the cube");
    let mut uses = ir.geometry.loops[0].coedges().to_vec();
    let ends = |ir: &CadIr, id: &cadmpeg_ir::ids::CoedgeId| {
        let coedge = (ir.geometry.coedges.iter())
            .find(|coedge| &coedge.id == id)
            .unwrap();
        let mut edges = ir.geometry.edges.iter();
        let edge = edges.find(|edge| edge.id == coedge.edge).unwrap();
        let ends = edge.ends.as_ref().unwrap();
        match coedge.sense {
            Sense::Forward => (ends.start.clone(), ends.end.clone()),
            Sense::Reversed => (ends.end.clone(), ends.start.clone()),
        }
    };
    let (first, second) = ends(&ir, &uses[0]);
    let (third, fourth) = ends(&ir, &uses[2]);
    for edge in &mut ir.geometry.edges {
        let ends = edge.ends.as_mut().unwrap();
        for vertex in [&mut ends.start, &mut ends.end] {
            if *vertex == third {
                *vertex = first.clone();
            } else if *vertex == fourth {
                *vertex = second.clone();
            }
        }
    }
    let reported = |ir: &CadIr| {
        let (_, report) = written_step(ir, StepSchema::Ap214);
        has_loss(
            &report.losses,
            StepLossCode::LoopNoContinuousOrdering.kind(),
            &[ir.geometry.loops[0].id.as_str()],
        )
    };
    assert!(!reported(&ir));
    uses.swap(1, 2);
    ir.geometry.loops[0].boundary =
        LoopBoundary::Ring(LoopRing::new(uses, Vec::new()).expect("a ring"));
    assert!(reported(&ir));
}

#[test]
fn local_spline_tolerance_does_not_transfer_to_step_edge_vertices() {
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::PositiveLength;
    use cadmpeg_ir::topology::EdgeCarrier;

    // A collinear overhang still contains the vertex. A lateral gap does not.
    for (space_gap, image_gap, overhang, keep) in [
        (0., 0., 0., true),
        (0., 0.03, 0., false),
        (0.03, 0., 0., false),
        (0., 0., 0.03, true),
    ] {
        let (mut ir, index) = cube_face_on_a_sum_surface(None);
        let surface = &ir.geometry.faces[index].surface;
        ir.geometry
            .surfaces
            .iter_mut()
            .find(|s| s.id == *surface)
            .unwrap()
            .geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0., 0., 0.),
                Vector3::new(0., 0., 1.),
                Vector3::new(1., 0., 0.),
            )
            .unwrap(),
        ));
        let pc = ir
            .geometry
            .pcurves
            .iter_mut()
            .find(|p| p.id.as_str() == "test:model:pcurve#side1")
            .unwrap();
        let coedge = ir
            .geometry
            .coedges
            .iter()
            .find(|c| c.pcurves.iter().any(|p| p.pcurve == pc.id))
            .unwrap();
        let range = coedge.pcurves[0].parameter_range.unwrap().endpoints();
        let PcurveGeometry::Line(line) = &pc.geometry else {
            panic!("expected a straight trim")
        };
        let a = line.origin().get();
        let dir = line.direction();
        let b = Point2::new(
            a.u + dir.as_raw().u * range[1],
            a.v + dir.as_raw().v * range[1],
        );
        let first = Point2::new(
            a.u - overhang * dir.as_raw().u,
            a.v - overhang * dir.as_raw().v,
        );
        let image = Point2::new(
            first.u - image_gap * dir.as_raw().v,
            first.v + image_gap * dir.as_raw().u,
        );
        let knots = vec![0., 0., range[1], range[1]];
        pc.geometry = PcurveGeometry::Nurbs {
            nurbs: PcurveNurbs::from_lanes(1, knots.clone(), vec![image, b], None, false).unwrap(),
        };
        let edge = ir
            .geometry
            .edges
            .iter_mut()
            .find(|e| e.id == coedge.edge)
            .unwrap();
        let curve = edge.curve().unwrap().clone();
        edge.carrier = EdgeCarrier::new(Some(curve.clone()), Some(range)).unwrap();
        edge.tolerance = PositiveLength::new(0.05);
        ir.geometry
            .curves
            .iter_mut()
            .find(|c| c.id == curve)
            .unwrap()
            .geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(
                1,
                knots,
                vec![
                    Point3::new(first.u, first.v, space_gap),
                    Point3::new(b.u, b.v, 0.),
                ],
                None,
                false,
            )
            .unwrap(),
        ));
        let (step, report) = written_step(&ir, StepSchema::Ap214);
        assert_eq!(step.matches("EDGE_CURVE(").count(), 12);
        assert_eq!(step.matches("PCURVE(").count(), if keep { 4 } else { 3 });
        let decoded = decode_source(&step);
        assert_eq!(decoded.ir().geometry.faces.len(), 6);
        assert!(!decoded.report().losses.iter().any(|note| note.code
            == StepLossCode::PcurveEndpointsDiscontinuous.kind()
            || note.code == StepLossCode::PcurveLocusDiscontinuous.kind()));
        assert_eq!(
            report
                .losses
                .iter()
                .filter(|l| l.code == StepLossCode::PcurveCarrierUnwritable.kind())
                .count(),
            usize::from(!keep)
        );
    }
}

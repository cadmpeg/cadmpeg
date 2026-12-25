// SPDX-License-Identifier: Apache-2.0
//! Transmit files the writer states, read back through the codec.

use std::io::Cursor;

use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeError, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{
    ExternalDocument, Occurrence, ProductDefinition, ProductDefinitionKind, Storage,
};
use cadmpeg_ir::report::export::ExportReport;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::transform::Transform;
use cadmpeg_parasolid::test_support::transmit::WireCircle;
use cadmpeg_parasolid::xt::file::{self, TransmitFileForm};
use cadmpeg_test_support::assembly::part_definition;

use super::{assert_one_polyline, circle_wire, wire_ends, POSITION_TOLERANCE};
use crate::dialect::registry_ids::XT_TRANSMIT_BINARY;
use crate::loss::XtLossCode;
use crate::test_support::{assembly_file, depth, owner, place};
use crate::XtCodec;

/// Writes `ir` to `xt:transmit-binary`.
fn write(ir: &CadIr) -> Result<(Vec<u8>, ExportReport), EncodeError> {
    let plan = XtCodec.plan(
        EncodeInput::new(ir, None)
            .with_target(TargetRequest::Explicit(XT_TRANSMIT_BINARY.as_str())),
    )?;
    let mut bytes = Vec::new();
    let report = plan.write_to(&mut bytes).expect("the transmit file writes");
    Ok((bytes, report))
}

fn read(bytes: &[u8]) -> DecodeResult {
    XtCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("the written transmit file decodes")
}

/// The sorted vertex positions of one model.
fn vertex_positions(ir: &CadIr) -> Vec<[f64; 3]> {
    let mut positions: Vec<[f64; 3]> = ir
        .geometry
        .vertices
        .iter()
        .map(|vertex| {
            let point = ir
                .geometry
                .points
                .iter()
                .find(|point| point.id == vertex.point)
                .unwrap()
                .position()
                .get();
            [point.x, point.y, point.z]
        })
        .collect();
    positions.sort_by(|left, right| left.partial_cmp(right).unwrap());
    positions
}

/// The vertex is at the start of the circle (`parasolid.md` §5.3), here at its
/// reference direction.
#[test]
fn a_whole_circle_in_a_wire_body_keeps_its_one_vertex_when_written() {
    let decoded = circle_wire(WireCircle {
        curve: b'+',
        fin: b'+',
        ring: true,
    });
    let (bytes, _) = write(decoded.ir()).expect("the wire body has a transmit form");
    for ir in [decoded.ir(), read(&bytes).ir()] {
        assert_eq!(ir.geometry.vertices.len(), 1);
        assert_eq!(ir.geometry.curves.len(), 1);
        assert_eq!(wire_ends(&ir.geometry), [[10.0, 0.0, 0.0]; 2]);
    }
}

/// The placement rows of every occurrence, by depth and position among the
/// occurrences of the definition that owns it.
fn placements(ir: &CadIr) -> Vec<(usize, usize, [[f64; 4]; 3])> {
    occurrence_tree(ir)
        .into_iter()
        .map(|(depth, position, rows, _)| (depth, position, rows))
        .collect()
}

/// The placement rows of one occurrence; the identity where it states none.
fn rows_of(occurrence: &Occurrence) -> [[f64; 4]; 3] {
    occurrence
        .transform
        .unwrap_or_else(Transform::identity)
        .affine_rows()
}

fn rows_close(left: &[[f64; 4]; 3], right: &[[f64; 4]; 3]) -> bool {
    left.iter()
        .flatten()
        .zip(right.iter().flatten())
        .all(|(left, right)| (left - right).abs() <= POSITION_TOLERANCE)
}

#[test]
fn a_written_cube_reads_back_with_its_topology_and_preamble() {
    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let (bytes, report) = write(&ir).unwrap();
    let preamble = file::read(&bytes).unwrap();
    assert_eq!(preamble.form, TransmitFileForm::Binary);
    assert!(preamble.noncanonical_lines.is_empty());
    assert_eq!(
        &bytes[preamble.stream_start..preamble.stream_start + 2],
        b"PS"
    );
    let decoded = read(&bytes);
    let schema = decoded
        .ir()
        .source
        .as_ref()
        .unwrap()
        .attributes
        .iter()
        .find(|(key, _)| key.as_str() == "parasolid_schema")
        .map(|(_, value)| value.to_owned());
    assert_eq!(
        preamble
            .entries
            .iter()
            .find(|entry| entry.key == b"SCH")
            .map(|entry| String::from_utf8_lossy(entry.value).into_owned()),
        schema
    );
    let model = &decoded.ir().geometry;
    assert_eq!(model.bodies.len(), 1);
    assert_eq!(model.faces.len(), 6);
    assert_eq!(model.edges.len(), 12);
    let written = vertex_positions(&ir);
    let read = vertex_positions(decoded.ir());
    assert_eq!(read.len(), written.len());
    assert!(read.iter().zip(&written).all(|(read, written)| read
        .iter()
        .zip(written)
        .all(|(read, written)| (read - written).abs() <= POSITION_TOLERANCE)));
    assert!(report
        .losses
        .iter()
        .all(|loss| loss.code != XtLossCode::WriterOccurrenceOmitted.kind()));
}

#[test]
fn a_decoded_assembly_writes_back_with_the_same_placements() {
    let source = read(&assembly_file());
    let (bytes, _) = write(source.ir()).unwrap();
    let decoded = read(&bytes);
    let written = placements(source.ir());
    let read = placements(decoded.ir());
    assert_eq!(read.len(), 3);
    assert_eq!(read.len(), written.len());
    for (read, written) in read.iter().zip(&written) {
        assert_eq!((read.0, read.1), (written.0, written.1));
        assert!(rows_close(&read.2, &written.2), "{read:?} != {written:?}");
    }
    let bodies = |ir: &CadIr| {
        let mut counts: Vec<usize> = ir
            .model
            .product_definitions
            .iter()
            .map(|definition| definition.bodies.len())
            .collect();
        counts.sort_unstable();
        counts
    };
    assert_eq!(bodies(decoded.ir()), bodies(source.ir()));
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| loss.code != XtLossCode::AssemblyInstanceUnplaced.kind()));
}

/// The unit cube with one root occurrence of its part at `transform`.
fn cube_root(transform: Transform) -> CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let definition = part_definition(
        "test:model:product#cube",
        vec![ir.geometry.bodies[0].id.clone()],
    );
    let occurrence = Occurrence::new(
        OccurrenceId::mint("test:model:occurrence#root").unwrap(),
        definition.id.clone(),
        Some(transform),
    );
    ir.model.product_definitions.push(definition);
    place(&mut ir, None, occurrence);
    ir
}

/// The one root occurrence of `ir` and the body count of its definition.
fn root_part(ir: &CadIr) -> (&Occurrence, usize) {
    let [root] = ir.model.occurrences.as_slice() else {
        panic!("one root occurrence: {:?}", ir.model.occurrences);
    };
    let bodies = ir
        .model
        .product_definitions
        .iter()
        .find(|row| row.id == root.prototype)
        .unwrap()
        .bodies
        .len();
    (root, bodies)
}

#[test]
fn a_root_part_occurrence_reads_back_as_the_root_part() {
    let ir = cube_root(Transform::identity());
    let (bytes, report) = write(&ir).unwrap();
    assert!(report.losses.iter().all(|loss| {
        loss.code != XtLossCode::WriterOccurrenceOmitted.kind()
            && loss.code != XtLossCode::WriterOccurrenceAssumed.kind()
    }));
    let decoded = read(&bytes);
    let (root, bodies) = root_part(decoded.ir());
    assert!(owner(decoded.ir(), &root.id).0.is_root());
    assert_eq!(bodies, 1);
    assert!(rows_close(
        &rows_of(root),
        &Transform::identity().affine_rows()
    ));
    assert_eq!(decoded.ir().geometry.faces.len(), 6);
    let roots: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == XtLossCode::AssemblyRootPartAssumed.kind())
        .collect();
    assert_eq!(roots.len(), 1);
}

/// A component that is out of the product states no INSTANCE, and its body
/// reads back nowhere: a BODY that no INSTANCE places is a part of the root.
#[test]
fn a_suppressed_component_is_omitted_and_charged() {
    let mut ir = cadmpeg_test_support::assembly::two_cubes();
    // The root that `place` states owns neither cube.
    ir.model.product_definitions.clear();
    let bodies: Vec<_> = ir.geometry.bodies.iter().map(|body| &body.id).collect();
    let [shown, spare] = [bodies[0].clone(), bodies[1].clone()];
    for (name, body, x) in [("shown", &shown, 0.0), ("spare", &spare, 40.0)] {
        let part = part_definition(&format!("test:model:product#{name}"), vec![body.clone()]);
        let occurrence = placed(name, &part.id, x);
        ir.model.product_definitions.push(part);
        place(&mut ir, None, occurrence);
    }
    let bodies = |ir: &CadIr| {
        let owned = ir.model.product_definitions.iter();
        let owned = owned
            .map(|definition| definition.bodies.len())
            .sum::<usize>();
        (ir.geometry.bodies.len(), owned, ir.model.occurrences.len())
    };
    let written = |ir: &CadIr, omitted: Option<&BodyId>| {
        let (bytes, report) = write(ir).unwrap();
        let states = |code: XtLossCode, text: &str| {
            let mut losses = report.losses.iter();
            losses.any(|loss| loss.code == code.kind() && loss.message.contains(text))
        };
        let occurrence = states(XtLossCode::WriterOccurrenceOmitted, "it is suppressed");
        let body = omitted.map_or("", |body| body.as_str());
        let body = states(XtLossCode::WriterBodyOmitted, body);
        assert_eq!([occurrence, body], [omitted.is_some(); 2]);
        bodies(read(&bytes).ir())
    };
    assert_eq!(written(&ir, None), (2, 2, 2));
    ir.model.occurrences[1].suppressed = Some(true);
    assert_eq!(written(&ir, Some(&spare)), (1, 1, 1));
    ir.model.occurrences[0].suppressed = Some(true);
    assert_eq!(written(&ir, Some(&shown)), (0, 0, 0));
}

/// The override that one placement of an assembly states for a component
/// below it changes that placement alone.
#[test]
fn a_nested_override_changes_one_placement() {
    let source = read(&assembly_file());
    let mut ir = source.ir().clone();
    let depths = |ir: &CadIr| {
        let tree = placements(ir);
        tree.iter().map(|(depth, _, _)| *depth).collect::<Vec<_>>()
    };
    let before = depths(&ir);
    let (root, child) = ir
        .model
        .occurrences
        .iter()
        .find_map(|root| {
            let mut definitions = ir.model.product_definitions.iter();
            let placed = definitions.find(|definition| definition.id == root.prototype)?;
            Some((root.id.clone(), placed.occurrences.first()?.clone()))
        })
        .unwrap();
    let holder = ir.model.occurrences.iter_mut().find(|row| row.id == root);
    holder.unwrap().overrides = vec![cadmpeg_ir::products::NestedOverride {
        path: [child].into_iter().collect(),
        transform: None,
        suppressed: Some(true),
        visible: None,
        representation: None,
    }];
    let decoded = read(&write(&ir).unwrap().0);
    assert_eq!(depths(decoded.ir()).len(), before.len() - 1);
}

#[test]
fn a_placed_root_part_occurrence_reads_back_at_its_placement() {
    let placement = Transform::affine([
        [0.0, -1.0, 0.0, 4.0],
        [1.0, 0.0, 0.0, -2.0],
        [0.0, 0.0, 1.0, 0.5],
    ])
    .unwrap();
    let ir = cube_root(placement);
    let (bytes, report) = write(&ir).unwrap();
    assert!(report
        .losses
        .iter()
        .all(|loss| loss.code != XtLossCode::WriterOccurrenceAssumed.kind()));
    let decoded = read(&bytes);
    let (root, bodies) = root_part(decoded.ir());
    assert_eq!(bodies, 1);
    assert!(
        rows_close(&rows_of(root), &placement.affine_rows()),
        "{:?}",
        root.transform
    );
    let roots: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == XtLossCode::AssemblyRootPlacementAssumed.kind())
        .collect();
    assert_eq!(roots.len(), 1);
}

#[test]
fn an_unranged_line_pcurve_reads_back_on_its_coedge() {
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
    use cadmpeg_ir::topology::PcurveUse;

    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let model = &ir.geometry;
    let coedge = &model.coedges[0];
    let edge = model
        .edges
        .iter()
        .find(|edge| edge.id == coedge.edge)
        .unwrap();
    let surface = model
        .faces
        .iter()
        .find(|face| face.loops.contains(&coedge.owner_loop))
        .and_then(|face| {
            model
                .surfaces
                .iter()
                .find(|surface| surface.id == face.surface)
        })
        .unwrap();
    let ends = edge.ends.as_ref().unwrap();
    let [start, end] = [&ends.start, &ends.end].map(|vertex| {
        let vertex = model.vertices.iter().find(|row| row.id == *vertex).unwrap();
        let point = model
            .points
            .iter()
            .find(|point| point.id == vertex.point)
            .unwrap()
            .position()
            .get();
        cadmpeg_ir::eval::analytic_surface_parameters(&surface.geometry, point)
            .unwrap()
            .get()
    });
    let direction = cadmpeg_ir::math::Point2::new(end.u - start.u, end.v - start.v);
    let origin =
        cadmpeg_ir::math::Point2::new(start.u - 3.0 * direction.u, start.v - 3.0 * direction.v);
    let pcurve = cadmpeg_ir::ids::PcurveId::mint("test:model:pcurve#unranged").unwrap();
    ir.geometry.pcurves.push(Pcurve {
        id: pcurve.clone(),
        geometry: PcurveGeometry::Line(LinePcurve::try_new(origin, direction).unwrap()),
        metadata: PcurveMetadata::default(),
    });
    ir.geometry.coedges[0].pcurves.push(PcurveUse {
        pcurve,
        isoparametric: None,
        parameter_range: None,
    });
    let (bytes, _) = write(&ir).unwrap();
    let decoded = read(&bytes);
    let uses: usize = decoded
        .ir()
        .geometry
        .coedges
        .iter()
        .map(|coedge| coedge.pcurves.len())
        .sum();
    assert_eq!(uses, 1);
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| loss.code != XtLossCode::TopologyFinPcurveRejected.kind()));
}

/// A face attribute states the colour that a binding alone states of the face.
#[test]
fn a_face_binding_colours_the_written_face() {
    use cadmpeg_ir::appearance::AppearanceTarget;

    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let face = AppearanceTarget::Face(ir.geometry.faces[0].id.clone());
    let color = cadmpeg_ir::topology::Color::new(0.25, 0.5, 0.75, 1.0);
    cadmpeg_test_support::appearance::bind_color(&mut ir, face, "blue", color);
    let decoded = read(&write(&ir).unwrap().0);
    let colors = decoded.ir().geometry.faces.iter().map(|face| face.color);
    assert_eq!(colors.flatten().collect::<Vec<_>>(), [color.unwrap()]);
}

/// A FACE states the colour that it shows from its body, without the opacity.
#[test]
fn a_body_colour_colours_the_written_faces() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let red = |alpha| cadmpeg_ir::topology::Color::new(1.0, 0.0, 0.0, alpha);
    ir.geometry.bodies[0].color = red(0.5);
    let (bytes, report) = write(&ir).unwrap();
    let decoded = read(&bytes);
    assert!(decoded
        .ir()
        .geometry
        .faces
        .iter()
        .all(|face| face.color == red(1.0)));
    let face = ir.geometry.faces[0].id.as_str();
    assert!(report
        .losses
        .iter()
        .any(|loss| loss.code.to_string() == "export/value.unwritable"
            && loss.message.contains(face)));
}

#[test]
fn a_region_free_body_is_omitted_and_charged() {
    use cadmpeg_ir::topology::{Body, BodyKind};

    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    ir.geometry.bodies.push(Body {
        id: cadmpeg_ir::ids::BodyId::mint("test:model:body#mesh-only").unwrap(),
        kind: BodyKind::General,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    let (bytes, report) = write(&ir).unwrap();
    assert!(report
        .losses
        .iter()
        .any(|loss| loss.code == XtLossCode::WriterBodyOmitted.kind()));
    let decoded = read(&bytes);
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.faces.len(), 6);
}

#[test]
fn a_coedge_with_two_pcurve_uses_keeps_the_first_and_charges_the_other() {
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
    use cadmpeg_ir::topology::PcurveUse;

    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    for ordinal in 0..2 {
        let id = cadmpeg_ir::ids::PcurveId::mint(format!("test:model:pcurve#{ordinal}")).unwrap();
        ir.geometry.pcurves.push(Pcurve {
            id: id.clone(),
            geometry: PcurveGeometry::Line(
                LinePcurve::try_new(
                    cadmpeg_ir::math::Point2::new(0.0, 0.0),
                    cadmpeg_ir::math::Point2::new(1.0, 0.0),
                )
                .unwrap(),
            ),
            metadata: PcurveMetadata::default(),
        });
        ir.geometry.coedges[0].pcurves.push(PcurveUse {
            pcurve: id,
            isoparametric: None,
            parameter_range: None,
        });
    }
    let (_, report) = write(&ir).unwrap();
    assert!(report
        .losses
        .iter()
        .any(|loss| loss.code == XtLossCode::WriterPcurveOmitted.kind()));
}

#[test]
fn an_empty_model_reads_back_empty() {
    let ir = CadIr::empty();
    let (bytes, report) = write(&ir).unwrap();
    assert!(report.losses.is_empty(), "{:?}", report.losses);
    let back = read(&bytes);
    let model = &back.ir().geometry;
    assert!(model.bodies.is_empty());
    assert!(model.faces.is_empty());
    assert!(back
        .ir()
        .model
        .product_definitions
        .iter()
        .all(ProductDefinition::is_document_root));
    assert!(back.ir().model.occurrences.is_empty());
    assert!(
        back.report()
            .losses
            .iter()
            .all(|loss| loss.code != XtLossCode::GeometryFramedWithoutCarriers.kind()),
        "{:?}",
        back.report().losses
    );
}

#[test]
fn a_model_with_only_an_unplaced_definition_charges_the_definition() {
    let mut ir = CadIr::empty();
    ir.model.product_definitions.push(empty_part("lone"));
    let (bytes, report) = write(&ir).unwrap();
    assert_eq!(
        report
            .losses
            .iter()
            .filter(|loss| loss.code == XtLossCode::WriterProductDefinitionOmitted.kind())
            .count(),
        1,
        "{:?}",
        report.losses
    );
    let back = read(&bytes);
    assert!(back
        .ir()
        .model
        .product_definitions
        .iter()
        .all(ProductDefinition::is_document_root));
    assert!(back.ir().model.occurrences.is_empty());
}

/// An empty group definition with this name.
fn empty_part(name: &str) -> ProductDefinition {
    let mut definition = ProductDefinition::new(
        ProductDefinitionId::mint(format!("test:model:product#{name}")).unwrap(),
        Storage::Embedded,
    );
    definition.kind = Some(ProductDefinitionKind::Group);
    definition
}

/// An occurrence of `prototype`, turned a quarter turn about z and translated
/// along x.
fn placed(name: &str, prototype: &ProductDefinitionId, x: f64) -> Occurrence {
    Occurrence::new(
        OccurrenceId::mint(format!("test:model:occurrence#{name}")).unwrap(),
        prototype.clone(),
        Some(
            Transform::affine([
                [0.0, -1.0, 0.0, x],
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ])
            .unwrap(),
        ),
    )
}

#[test]
fn a_bodiless_assembly_of_external_components_reads_back_with_the_same_tree() {
    let root = empty_part("root");
    let sub = empty_part("sub");
    let external = |name: &str, document: ExternalDocument| {
        let mut definition = empty_part(name);
        definition.storage = Storage::External(document);
        definition
    };
    let component = external("component", ExternalDocument::path("component.prt"));
    let loose = external("loose", ExternalDocument::default());
    let mut ir = CadIr::empty();
    let (root_id, sub_id) = (root.id.clone(), sub.id.clone());
    let (component_id, loose_id) = (component.id.clone(), loose.id.clone());
    ir.model
        .product_definitions
        .extend([root, sub, component, loose]);
    let mut root_occurrence = placed("root", &root_id, 0.0);
    root_occurrence.transform = Some(Transform::identity());
    place(&mut ir, None, root_occurrence);
    place(&mut ir, Some(&root_id), placed("sub", &sub_id, 1.0));
    place(&mut ir, Some(&sub_id), placed("nested", &component_id, 2.0));
    place(&mut ir, Some(&root_id), placed("first", &component_id, 3.0));
    let mut second = placed("second", &component_id, 0.0);
    second.transform = Some(Transform::identity());
    place(&mut ir, Some(&root_id), second);
    place(&mut ir, Some(&root_id), placed("loose", &loose_id, 5.0));
    let (bytes, report) = write(&ir).unwrap();
    let references: Vec<_> = report
        .losses
        .iter()
        .filter(|loss| loss.code == XtLossCode::WriterPrototypeReferenceOmitted.kind())
        .collect();
    assert_eq!(references.len(), 1);
    assert!(references[0].message.starts_with("4 occurrence(s)"));
    assert!(report
        .losses
        .iter()
        .all(|loss| loss.code != XtLossCode::WriterOccurrenceOmitted.kind()));
    let decoded = read(&bytes);
    let written = occurrence_tree(&ir);
    let read = occurrence_tree(decoded.ir());
    assert_eq!(read.len(), written.len(), "{read:?}");
    for (read, written) in read.iter().zip(&written) {
        assert_eq!((read.0, read.1, read.3), (written.0, written.1, written.3));
        assert!(rows_close(&read.2, &written.2), "{read:?} != {written:?}");
    }
    assert!(decoded.ir().geometry.bodies.is_empty());
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| loss.code != XtLossCode::AssemblyInstanceUnplaced.kind()));
}

#[test]
fn an_edge_interval_a_reduced_cache_drops_is_charged() {
    let mut ir = cadmpeg_parasolid::test_support::intersection::intersection_on_blend(
        0.25,
        Some(1),
        cadmpeg_ir::geometry::blends::BlendCrossSection::Conic,
    )
    .expect("the blend fixture");
    ir.geometry.edges[0].set_param_range(Some(
        cadmpeg_ir::topology::ParameterInterval::new([0.0, 0.0101]).unwrap(),
    ));
    let (_, report) = write(&ir).unwrap();
    assert!(report
        .losses
        .iter()
        .any(|loss| loss.code == XtLossCode::WriterEdgeIntervalDropped.kind()));
}

/// The cube with its first face on an offset, by `distance`, of a bilinear
/// NURBS plane whose normal is reversed.
fn offset_of_reversed_nurbs(distance: f64, face_sense: cadmpeg_ir::topology::Sense) -> CadIr {
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
    use cadmpeg_ir::geometry::{
        procedural_surfaces::ProceduralSurfaceDefinition, ProceduralSurface, SolvedSurfaceGeometry,
        Surface, SurfaceGeometry,
    };
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let rows = (0..2)
        .map(|u| {
            (0..2)
                .map(|v| {
                    cadmpeg_ir::math::Point3::new(f64::from(u) * 10.0, f64::from(v) * 10.0, 10.0)
                })
                .collect()
        })
        .collect();
    let plane = NurbsSurface::new(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsPoleGrid::Polynomial { rows },
        true,
    )
    .unwrap();
    let support = cadmpeg_ir::ids::SurfaceId::mint("test:model:surf#nurbs-support").unwrap();
    ir.geometry.surfaces.push(Surface {
        id: support.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(plane)),
        source_object: None,
    });
    let construction = cadmpeg_ir::ids::ProceduralSurfaceId::mint("test:model:offset#0").unwrap();
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::Offset(
            cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::neutral(
                support,
                FiniteReal::new(distance).unwrap(),
            )
            .with_linear_support_extension(true),
        ),
        None,
    ));
    let surface = cadmpeg_ir::ids::SurfaceId::mint("test:model:surf#offset").unwrap();
    ir.geometry.surfaces.push(Surface {
        id: surface.clone(),
        geometry: SurfaceGeometry::Procedural {
            construction,
            cache: None,
        },
        source_object: None,
    });
    ir.geometry.faces[0].surface = surface;
    ir.geometry.faces[0].sense = face_sense;
    ir
}

#[test]
fn an_offset_of_a_reversed_nurbs_reads_back_with_its_distance_and_face_sense() {
    use cadmpeg_ir::geometry::{
        procedural_surfaces::ProceduralSurfaceDefinition, SolvedSurfaceGeometry, SurfaceGeometry,
    };
    use cadmpeg_ir::topology::Sense;
    for face_sense in [Sense::Forward, Sense::Reversed] {
        let (bytes, _) = write(&offset_of_reversed_nurbs(2.0, face_sense)).unwrap();
        let decoded = read(&bytes);
        let model = &decoded.ir().geometry;
        let [procedural] = model
            .procedural_surfaces
            .iter()
            .filter(|procedural| {
                matches!(
                    procedural.definition(),
                    ProceduralSurfaceDefinition::Offset(_)
                )
            })
            .collect::<Vec<_>>()[..]
        else {
            panic!("one offset construction reads back");
        };
        let ProceduralSurfaceDefinition::Offset(offset) = procedural.definition() else {
            panic!("the filter keeps offsets");
        };
        assert!(
            (offset.distance().get() - 2.0).abs() <= POSITION_TOLERANCE,
            "{}",
            offset.distance().get()
        );
        let support = model
            .surfaces
            .iter()
            .find(|surface| &surface.id == offset.support())
            .unwrap();
        assert!(matches!(
            &support.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) if nurbs.normal_reversed()
        ));
        let surface = model
            .surfaces
            .iter()
            .find(|surface| {
                matches!(
                    &surface.geometry,
                    SurfaceGeometry::Procedural { construction, .. }
                        if construction == &procedural.id
                )
            })
            .unwrap();
        let [face] = model
            .faces
            .iter()
            .filter(|face| face.surface == surface.id)
            .collect::<Vec<_>>()[..]
        else {
            panic!("one face lies on the offset");
        };
        assert_eq!(face.sense, face_sense);
    }
}

#[test]
fn a_placed_part_with_a_body_and_a_child_reads_back_with_the_same_tree() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let cube = part_definition(
        "test:model:product#cube",
        vec![ir.geometry.bodies[0].id.clone()],
    );
    let top = part_definition("test:model:product#top", Vec::new());
    let slot = part_definition("test:model:product#slot", Vec::new());
    let (cube_id, top_id, slot_id) = (cube.id.clone(), top.id.clone(), slot.id.clone());
    ir.model.product_definitions.extend([cube, top, slot]);
    let occurrence = |name: &str, definition: &ProductDefinitionId, x: f64| {
        Occurrence::new(
            OccurrenceId::mint(format!("test:model:occurrence#{name}")).unwrap(),
            definition.clone(),
            Some(
                Transform::affine([
                    [1.0, 0.0, 0.0, x],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                ])
                .unwrap(),
            ),
        )
    };
    place(&mut ir, None, occurrence("top", &top_id, 0.0));
    place(&mut ir, Some(&top_id), occurrence("cube-a", &cube_id, 4.0));
    place(&mut ir, Some(&top_id), occurrence("cube-b", &cube_id, 8.0));
    place(&mut ir, Some(&cube_id), occurrence("slot", &slot_id, 1.0));
    let (bytes, report) = write(&ir).unwrap();
    assert!(report
        .losses
        .iter()
        .all(|loss| loss.code != XtLossCode::WriterOccurrenceAssumed.kind()));
    let decoded = read(&bytes);
    let written = placements(&ir);
    let read = placements(decoded.ir());
    assert_eq!(read.len(), written.len(), "{read:?}");
    for (read, written) in read.iter().zip(&written) {
        assert_eq!((read.0, read.1), (written.0, written.1));
        assert!(rows_close(&read.2, &written.2), "{read:?} != {written:?}");
    }
    let model = &decoded.ir().model;
    let mut held: Vec<(usize, usize, usize)> = model
        .occurrences
        .iter()
        .map(|row| {
            let bodies = model
                .product_definitions
                .iter()
                .find(|candidate| candidate.id == row.prototype)
                .map_or(0, |candidate| candidate.bodies.len());
            (
                depth(decoded.ir(), &row.id),
                owner(decoded.ir(), &row.id).1,
                bodies,
            )
        })
        .collect();
    held.sort_unstable();
    assert_eq!(held, [(0, 0, 0), (1, 0, 1), (1, 1, 1), (2, 0, 0)]);
    let assumed = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == XtLossCode::AssemblyPartBodiesAssumed.kind())
        .count();
    assert_eq!(assumed, 1);
}

/// The depth, position, placement, and definition body count of every
/// occurrence, sorted.
fn occurrence_tree(ir: &CadIr) -> Vec<(usize, usize, [[f64; 4]; 3], usize)> {
    let mut rows: Vec<_> = ir
        .model
        .occurrences
        .iter()
        .map(|row| {
            let bodies = ir
                .model
                .product_definitions
                .iter()
                .find(|candidate| candidate.id == row.prototype)
                .map_or(0, |candidate| candidate.bodies.len());
            (
                depth(ir, &row.id),
                owner(ir, &row.id).1,
                rows_of(row),
                bodies,
            )
        })
        .collect();
    rows.sort_by(|left, right| left.partial_cmp(right).unwrap());
    rows
}

#[test]
fn an_identity_root_with_one_child_reads_back_with_the_same_tree() {
    for child in [
        Transform::affine([
            [0.0, -1.0, 0.0, 4.0],
            [1.0, 0.0, 0.0, -2.0],
            [0.0, 0.0, 1.0, 0.5],
        ])
        .unwrap(),
        Transform::identity(),
    ] {
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let cube = part_definition(
            "test:model:product#cube",
            vec![ir.geometry.bodies[0].id.clone()],
        );
        let top = part_definition("test:model:product#top", Vec::new());
        let (cube_id, top_id) = (cube.id.clone(), top.id.clone());
        ir.model.product_definitions.extend([cube, top]);
        place(
            &mut ir,
            None,
            Occurrence::new(
                OccurrenceId::mint("test:model:occurrence#top").unwrap(),
                top_id.clone(),
                Some(Transform::identity()),
            ),
        );
        place(
            &mut ir,
            Some(&top_id),
            Occurrence::new(
                OccurrenceId::mint("test:model:occurrence#root").unwrap(),
                cube_id,
                Some(child),
            ),
        );
        let (bytes, report) = write(&ir).unwrap();
        assert!(report
            .losses
            .iter()
            .all(|loss| loss.code != XtLossCode::WriterOccurrenceAssumed.kind()));
        let decoded = read(&bytes);
        let written = occurrence_tree(&ir);
        let read = occurrence_tree(decoded.ir());
        assert_eq!(read.len(), 2, "{read:?}");
        for (read, written) in read.iter().zip(&written) {
            assert_eq!((read.0, read.1, read.3), (written.0, written.1, written.3));
            assert!(rows_close(&read.2, &written.2), "{read:?} != {written:?}");
        }
    }
}

#[test]
fn an_unparameterized_polyline_is_charged_and_reads_back_with_index_parameters() {
    let (ir, written) = cadmpeg_parasolid::test_support::polyline::unparameterized_polyline_cube()
        .expect("the polyline fixture");
    let (bytes, report) = write(&ir).unwrap();
    assert_eq!(
        report
            .losses
            .iter()
            .filter(|loss| loss.code == XtLossCode::WriterPolylineParameterAssumed.kind())
            .count(),
        1
    );
    let decoded = read(&bytes);
    let samples: Vec<_> = written
        .iter()
        .enumerate()
        .map(|(index, point)| {
            let parameter = cadmpeg_core::convert::f64_from_index(index).unwrap();
            (parameter, *point)
        })
        .collect();
    assert_one_polyline(decoded.ir().geometry.curves.iter(), &samples);
}

#[test]
fn a_parameterized_polyline_charges_no_parameter_assumption() {
    let (ir, _) = cadmpeg_parasolid::test_support::polyline::polyline_cube(0.0)
        .expect("the polyline fixture");
    let (_, report) = write(&ir).unwrap();
    assert!(report
        .losses
        .iter()
        .all(|loss| loss.code != XtLossCode::WriterPolylineParameterAssumed.kind()));
}

/// The pcurve uses of `decoded` and its FIN pcurve rejection notes.
fn pcurve_uses_and_rejections(decoded: &DecodeResult) -> (usize, usize) {
    let uses = decoded
        .ir()
        .geometry
        .coedges
        .iter()
        .map(|coedge| coedge.pcurves.len())
        .sum();
    let rejections = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == XtLossCode::TopologyFinPcurveRejected.kind())
        .count();
    (uses, rejections)
}

#[test]
fn a_pcurve_within_the_reader_resolution_of_its_vertices_reads_back() {
    use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;

    let ir = cadmpeg_parasolid::test_support::pcurve::offset_line_pcurve_cube(
        0.5 * LINEAR_RESOLUTION_MM,
    )
    .expect("the pcurve fixture");
    let (bytes, report) = write(&ir).unwrap();
    assert!(report
        .losses
        .iter()
        .all(|loss| loss.code != XtLossCode::WriterPcurveEndsUnreached.kind()));
    assert_eq!(pcurve_uses_and_rejections(&read(&bytes)), (1, 0));
}

#[test]
fn a_pcurve_beyond_the_reader_resolution_of_its_vertices_is_omitted_and_charged() {
    use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;

    let ir = cadmpeg_parasolid::test_support::pcurve::offset_line_pcurve_cube(
        2.0 * LINEAR_RESOLUTION_MM,
    )
    .expect("the pcurve fixture");
    let (bytes, report) = write(&ir).unwrap();
    assert_eq!(
        report
            .losses
            .iter()
            .filter(|loss| loss.code == XtLossCode::WriterPcurveEndsUnreached.kind())
            .count(),
        1
    );
    assert_eq!(pcurve_uses_and_rejections(&read(&bytes)), (0, 0));
}

/// A FIN runs along its pcurve from the start of the FIN to its end, whether or
/// not the use states its interval.
#[test]
fn a_pcurve_use_reads_back_in_the_direction_of_its_coedge() {
    use cadmpeg_ir::eval::admission::EvaluationAdmission;
    use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
    use cadmpeg_ir::topology::Sense;
    use cadmpeg_parasolid::test_support::pcurve::{coedge_ends, edge_line_pcurves_cube};

    for stated in [false, true] {
        let ir = edge_line_pcurves_cube(stated).expect("the pcurve fixture");
        let (bytes, _) = write(&ir).unwrap();
        let decoded = read(&bytes);
        let model = &decoded.ir().geometry;
        assert_eq!(
            pcurve_uses_and_rejections(&decoded),
            (ir.geometry.coedges.len(), 0)
        );
        for (index, coedge) in model.coedges.iter().enumerate() {
            let use_ = &coedge.pcurves[0];
            let pcurve = model
                .pcurves
                .iter()
                .find(|pcurve| pcurve.id == use_.pcurve)
                .expect("the read-back pcurve");
            let [first, last] = use_
                .parameter_range
                .map_or([0.0, 1.0], DirectedParameterRange::endpoints);
            let [start, end] = coedge_ends(decoded.ir(), index).expect("the coedge ends");
            let expected = match coedge.sense {
                Sense::Forward => [start, end],
                Sense::Reversed => [end, start],
            };
            for (parameter, expected) in [first, last].into_iter().zip(expected) {
                let actual = cadmpeg_ir::eval::decode::pcurve_uv(
                    EvaluationAdmission::Standard,
                    &pcurve.geometry,
                    parameter,
                )
                .expect("the pcurve has a value")
                .get();
                assert!(
                    (expected.u - actual.u).hypot(expected.v - actual.v) <= POSITION_TOLERANCE,
                    "stated {stated}, {:?}: {expected:?} {actual:?}",
                    coedge.id
                );
            }
        }
    }
}

/// Whether `report` holds a loss with `code`.
fn charged(report: &ExportReport, code: XtLossCode) -> bool {
    report.losses.iter().any(|loss| loss.code == code.kind())
}

#[test]
fn a_face_on_an_opaque_surface_is_omitted_and_the_rest_reads_back_as_a_sheet() {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let surface = ir.geometry.faces[0].surface.clone();
    for carrier in &mut ir.geometry.surfaces {
        if carrier.id == surface {
            carrier.geometry =
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
        }
    }
    let (bytes, report) = write(&ir).unwrap();
    assert!(charged(&report, XtLossCode::WriterFaceOmitted));
    assert!(charged(&report, XtLossCode::WriterBodyKindRestated));
    let decoded = read(&bytes);
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| loss.severity != cadmpeg_ir::report::Severity::Blocking));
    let model = &decoded.ir().geometry;
    assert_eq!(model.faces.len(), ir.geometry.faces.len() - 1);
    assert_eq!(model.edges.len(), ir.geometry.edges.len());
    assert_eq!(vertex_positions(decoded.ir()), vertex_positions(&ir));
    assert_eq!(
        model.bodies.first().map(|body| body.kind),
        Some(cadmpeg_ir::topology::BodyKind::Sheet)
    );
}

#[test]
fn an_edge_on_an_opaque_curve_states_no_curve_and_reads_back() {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let curve = ir.geometry.edges[0].curve().cloned().unwrap();
    for carrier in &mut ir.geometry.curves {
        if carrier.id == curve {
            carrier.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None });
        }
    }
    let (bytes, report) = write(&ir).unwrap();
    assert!(charged(&report, XtLossCode::WriterEdgeCurveOmitted));
    let decoded = read(&bytes);
    let model = &decoded.ir().geometry;
    assert_eq!(model.faces.len(), ir.geometry.faces.len());
    assert_eq!(model.edges.len(), ir.geometry.edges.len());
    assert_eq!(
        model
            .edges
            .iter()
            .filter(|edge| edge.curve().is_none())
            .count(),
        1
    );
}

#[test]
fn a_face_on_a_cacheless_extrusion_is_omitted_and_the_rest_reads_back() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    cadmpeg_test_support::cacheless::extrude_first_face(&mut ir);
    let omitted = charged_messages(&ir, XtLossCode::WriterFaceOmitted);
    assert_eq!(omitted.len(), 1);
    assert!(omitted[0].contains("Extrusion"), "{omitted:?}");
    let (bytes, _) = write(&ir).unwrap();
    let decoded = read(&bytes);
    let model = &decoded.ir().geometry;
    assert_eq!(model.faces.len(), ir.geometry.faces.len() - 1);
    assert_eq!(model.edges.len(), ir.geometry.edges.len());
}

#[test]
fn an_edge_on_a_cacheless_intersection_states_no_curve() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let edge = cadmpeg_test_support::cacheless::intersect_first_edge(&mut ir);
    let omitted = charged_messages(&ir, XtLossCode::WriterEdgeCurveOmitted);
    assert_eq!(omitted.len(), 1);
    assert!(omitted[0].contains(edge.as_str()), "{omitted:?}");
    let (bytes, _) = write(&ir).unwrap();
    let decoded = read(&bytes);
    let model = &decoded.ir().geometry;
    assert_eq!(model.faces.len(), ir.geometry.faces.len());
    let curveless = model.edges.iter().filter(|edge| edge.curve().is_none());
    assert_eq!(curveless.count(), 1);
}

#[test]
fn a_fitted_polar_pcurve_reads_back_on_its_parameter() {
    use cadmpeg_ir::eval::admission::EvaluationAdmission;
    use cadmpeg_ir::geometry::pcurve::PcurveGeometry;

    let (ir, index) = cadmpeg_parasolid::test_support::pcurve::polar_ray_pcurve_cube()
        .expect("the pcurve fixture");
    let source = ir
        .geometry
        .pcurves
        .iter()
        .find(|pcurve| pcurve.id == ir.geometry.coedges[index].pcurves[0].pcurve)
        .expect("the polar pcurve")
        .geometry
        .clone();
    let (bytes, report) = write(&ir).unwrap();
    assert_eq!(
        report
            .losses
            .iter()
            .filter(|loss| loss.code == XtLossCode::WriterPcurveFitted.kind())
            .count(),
        1
    );
    assert!(report
        .losses
        .iter()
        .all(|loss| loss.code != XtLossCode::WriterPcurveOmitted.kind()));
    let decoded = read(&bytes);
    assert_eq!(pcurve_uses_and_rejections(&decoded), (1, 0));
    let model = &decoded.ir().geometry;
    let use_ = model
        .coedges
        .iter()
        .flat_map(|coedge| &coedge.pcurves)
        .next()
        .expect("the read-back use");
    assert!(use_.parameter_range.is_none());
    let read_back = &model
        .pcurves
        .iter()
        .find(|pcurve| pcurve.id == use_.pcurve)
        .expect("the read-back pcurve")
        .geometry;
    let PcurveGeometry::Nurbs { nurbs } = read_back else {
        panic!("the read-back pcurve is a B-curve");
    };
    let knots = nurbs.knots().as_slice();
    let [first, last] = [knots[0], knots[knots.len() - 1]];
    for step in 0..=8 {
        let parameter = first + (last - first) * f64::from(step) / 8.0;
        let [expected, actual] = [&source, read_back].map(|geometry| {
            cadmpeg_ir::eval::decode::pcurve_uv(EvaluationAdmission::Standard, geometry, parameter)
                .expect("the pcurve has a value")
                .get()
        });
        assert!((expected.u - actual.u).abs() <= POSITION_TOLERANCE);
        assert!((expected.v - actual.v).abs() <= POSITION_TOLERANCE);
    }
}

/// The losses of `ir` written to `xt:transmit-binary` that carry `code`.
fn charged_messages(ir: &CadIr, code: XtLossCode) -> Vec<String> {
    let (_, report) = write(ir).expect("the model writes");
    report
        .losses
        .iter()
        .filter(|loss| loss.code == code.kind())
        .map(|loss| loss.message.clone())
        .collect()
}

#[test]
fn a_named_face_charges_the_omitted_names() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    for face in &mut ir.geometry.faces {
        face.name = None;
    }
    let unnamed = charged_messages(&ir, XtLossCode::WriterNamesOmitted);
    assert!(unnamed
        .iter()
        .all(|message| message.ends_with(" and 0 face(s)")));
    ir.geometry.faces[0].name = Some("top".to_owned());
    let named = charged_messages(&ir, XtLossCode::WriterNamesOmitted);
    assert_eq!(named.len(), 1);
    assert!(named[0].ends_with(" and 1 face(s)"));
}

#[test]
fn a_cached_procedural_curve_is_charged_as_reduced_to_its_cache() {
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::{CurveGeometry, ProceduralCurve};
    use cadmpeg_ir::ids::ProceduralCurveId;

    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let CurveGeometry::Solved(cache) = ir.geometry.curves[0].geometry.clone() else {
        panic!("the cube states solved curves");
    };
    let construction = ProceduralCurveId::mint("test:model:exact#0").expect("identity grammar");
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        construction.clone(),
        ProceduralCurveDefinition::Exact { cache: None },
    ));
    ir.geometry.curves[0].geometry = CurveGeometry::Procedural {
        construction,
        cache: Some(cache),
    };
    let charged = charged_messages(&ir, XtLossCode::WriterProceduralReducedToCarrier);
    assert_eq!(charged.len(), 1);
    assert!(charged[0].contains("Exact"));
}

#[test]
fn an_unreferenced_opaque_surface_is_charged_as_omitted() {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use cadmpeg_ir::ids::SurfaceId;

    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    ir.geometry.surfaces.push(Surface {
        id: SurfaceId::mint("test:model:surface#opaque").expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
        source_object: None,
    });
    let charged = charged_messages(&ir, XtLossCode::WriterUnreferencedCarrierOmitted);
    assert_eq!(charged.len(), 1);
    assert!(charged[0].contains("opaque surface"));
}

#[test]
fn an_edge_on_a_degenerate_curve_is_charged_as_stated_without_a_curve() {
    use cadmpeg_ir::geometry::analytic::DegenerateCurve;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let curve = ir.geometry.edges[0]
        .curve()
        .cloned()
        .expect("a curved edge");
    let point = ir.geometry.points[0].position();
    let row = ir
        .geometry
        .curves
        .iter_mut()
        .find(|row| row.id == curve)
        .expect("the edge curve");
    row.geometry =
        CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(DegenerateCurve::new(point)));
    row.parameter_range = None;
    let charged = charged_messages(&ir, XtLossCode::WriterDegenerateCurveOmitted);
    assert_eq!(charged.len(), 1);
    assert!(charged[0].contains(ir.geometry.edges[0].id.as_str()));
}

#[test]
fn an_unbounded_edge_inside_its_polyline_domain_is_charged() {
    // The B-curve runs one edge length past each edge vertex, so its domain
    // ends are not the edge vertices.
    let ir = cadmpeg_parasolid::test_support::polyline::cube_with_unbounded_polyline_edge(1.0);
    let charged = charged_messages(&ir, XtLossCode::WriterEdgeIntervalFromVertices);
    assert_eq!(charged.len(), 1);
    assert!(charged[0].contains(ir.geometry.edges[0].id.as_str()));
}

// SPDX-License-Identifier: Apache-2.0
//! Partition/deltas merge, override, and topology-recovery decode tests.

use cadmpeg_test_support::EditableDecodeResult;

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::container::make_block;
use crate::test_support::container::outer_header;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::container::sldprt_with_partition_and_deltas;
use crate::test_support::parasolid::bridge;
use crate::test_support::parasolid::entity51;
use crate::test_support::parasolid::entity53_color;
use crate::test_support::parasolid::face_color_definition;
use crate::test_support::parasolid::framed_topology_fin;
use crate::test_support::parasolid::framed_topology_loop;
use crate::test_support::parasolid::framed_topology_vertex;
use crate::test_support::parasolid::owned_triangle;
use crate::test_support::parasolid::parasolid_with_body;
use crate::test_support::parasolid::triangle_body;
use crate::test_support::parasolid::triangle_sheet;
use crate::test_support::parasolid::tripled_coedge;
use crate::test_support::parasolid::tripled_world_point;
use crate::test_support::parasolid::untyped_triangle;
use crate::test_support::parasolid::FACE_COLOR_DEFINITION_ID;
use crate::SldprtCodec;

#[test]
fn unused_history_point_conflict_has_no_geometry_loss() {
    let deltas = [
        tripled_world_point(211, [2.0, 0.0, 0.0]),
        tripled_world_point(211, [3.0, 0.0, 0.0]),
    ]
    .concat();
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_partition_and_deltas(&triangle_body(), &deltas)),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_eq!(result.ir().geometry.points.len(), 3);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "geometry.point-record-ambiguous"));
}

#[test]
fn unused_history_fin_conflict_has_no_topology_loss() {
    let refs = [0, 21, 0, 33, 50, 0, 43, 0, 0];
    let deltas = [
        framed_topology_fin(33, refs, true, false, false),
        framed_topology_fin(33, refs, true, true, false),
    ]
    .concat();
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_partition_and_deltas(&triangle_body(), &deltas)),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(result.ir().geometry.loops.len(), 1);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "topology.fin-record-ambiguous"));
}

#[test]
fn unused_history_loop_conflict_has_no_topology_loss() {
    let mut deltas = [
        framed_topology_loop(21, 811, [0, 33, 10, 0], true, false),
        framed_topology_loop(21, 812, [0, 33, 10, 0], true, false),
    ]
    .concat();
    deltas.extend(tripled_coedge(33, 21, 33, 50, 43));
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_partition_and_deltas(&triangle_body(), &deltas)),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(result.ir().geometry.loops.len(), 1);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "topology.loop-record-ambiguous"));
}

#[test]
fn merged_face_color_annotations_retain_site_owners() {
    let mut first_nodes = triangle_sheet(&[owned_triangle(0, 700, 0.0)]);
    face_color_definition(&mut first_nodes);
    first_nodes.record(&entity51(
        1,
        700,
        FACE_COLOR_DEFINITION_ID,
        &[0, 0, 0, 0, 0, 900],
    ));
    first_nodes.record(&entity53_color(900, [0.25, 0.5, 0.75]));
    let first = first_nodes.stream_body();
    let mut second_nodes = triangle_sheet(&[owned_triangle(0, 701, 10.0)]);
    face_color_definition(&mut second_nodes);
    second_nodes.record(&entity51(
        1,
        701,
        FACE_COLOR_DEFINITION_ID,
        &[0, 0, 0, 0, 0, 901],
    ));
    second_nodes.record(&entity53_color(901, [0.75, 0.5, 0.25]));
    let second = second_nodes.stream_body();

    let mut source = outer_header();
    source.extend(make_block(
        0x20,
        "Contents/Config-0-Partition",
        &parasolid_with_body("first partition", "SCH_SW_33103_11000", &first),
    ));
    source.extend(make_block(
        0x21,
        "Contents/Config-1-Partition",
        &parasolid_with_body("second partition", "SCH_SW_33103_11000", &second),
    ));

    let result = EditableDecodeResult::from(
        SldprtCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap(),
    );
    let provenance = &result.source_fidelity().annotations.provenance;
    let first = provenance
        .iter()
        .find(|(id, _)| id.as_str().starts_with("sldprt:appearance:entity53#900@"))
        .expect("first merged face color provenance");
    assert_eq!(first.1.stream(), "Contents/Config-0-Partition");
    let second = provenance
        .iter()
        .find(|(id, _)| id.as_str().starts_with("sldprt:appearance:entity53#901@"))
        .expect("second merged face color provenance");
    assert_eq!(second.1.stream(), "Contents/Config-1-Partition");
}

#[test]
fn merged_face_colors_keep_same_site_local_attributes_distinct() {
    let mut first_nodes = triangle_sheet(&[owned_triangle(0, 700, 0.0)]);
    face_color_definition(&mut first_nodes);
    first_nodes.record(&entity51(
        1,
        700,
        FACE_COLOR_DEFINITION_ID,
        &[0, 0, 0, 0, 0, 900],
    ));
    first_nodes.record(&entity53_color(900, [0.25, 0.5, 0.75]));
    let first = first_nodes.stream_body();
    let mut second_nodes = triangle_sheet(&[owned_triangle(0, 701, 10.0)]);
    face_color_definition(&mut second_nodes);
    second_nodes.record(&entity51(
        1,
        701,
        FACE_COLOR_DEFINITION_ID,
        &[0, 0, 0, 0, 0, 900],
    ));
    second_nodes.record(&entity53_color(900, [0.75, 0.5, 0.25]));
    let second = second_nodes.stream_body();

    let mut source = outer_header();
    source.extend(make_block(
        0x20,
        "Contents/Config-0-Partition",
        &parasolid_with_body("first partition", "SCH_SW_33103_11000", &first),
    ));
    source.extend(make_block(
        0x21,
        "Contents/Config-1-Partition",
        &parasolid_with_body("second partition", "SCH_SW_33103_11000", &second),
    ));

    let result = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let colors = result
        .ir()
        .model
        .appearances
        .iter()
        .filter(|appearance| appearance.schema.as_deref() == Some("entity-53"))
        .map(|appearance| appearance.base_color.expect("entity-53 color"))
        .collect::<Vec<_>>();
    assert_eq!(colors.len(), 2);
    assert!(colors.contains(&cadmpeg_ir::topology::Color::new(0.25, 0.5, 0.75, 1.0).unwrap()));
    assert!(colors.contains(&cadmpeg_ir::topology::Color::new(0.75, 0.5, 0.25, 1.0).unwrap()));
}

#[test]
fn merged_unbound_face_colors_keep_site_local_attributes_distinct() {
    let mut first_nodes = triangle_sheet(&[owned_triangle(0, 700, 0.0)]);
    face_color_definition(&mut first_nodes);
    first_nodes.record(&entity51(
        1,
        700,
        FACE_COLOR_DEFINITION_ID,
        &[0, 0, 0, 0, 0, 900],
    ));
    first_nodes.record(&entity53_color(900, [0.25, 0.5, 0.75]));
    first_nodes.record(&entity51(
        1,
        701,
        FACE_COLOR_DEFINITION_ID,
        &[0, 0, 0, 0, 0, 901],
    ));
    first_nodes.record(&entity53_color(901, [0.1, 0.2, 0.3]));
    let first = first_nodes.stream_body();
    let mut second_nodes = triangle_sheet(&[owned_triangle(0, 700, 10.0)]);
    face_color_definition(&mut second_nodes);
    second_nodes.record(&entity51(
        1,
        700,
        FACE_COLOR_DEFINITION_ID,
        &[0, 0, 0, 0, 0, 900],
    ));
    second_nodes.record(&entity53_color(900, [0.75, 0.5, 0.25]));
    second_nodes.record(&entity51(
        1,
        701,
        FACE_COLOR_DEFINITION_ID,
        &[0, 0, 0, 0, 0, 901],
    ));
    second_nodes.record(&entity53_color(901, [0.9, 0.8, 0.7]));
    let second = second_nodes.stream_body();

    let mut source = outer_header();
    source.extend(make_block(
        0x20,
        "Contents/Config-0-Partition",
        &parasolid_with_body("first partition", "SCH_SW_33103_11000", &first),
    ));
    source.extend(make_block(
        0x21,
        "Contents/Config-1-Partition",
        &parasolid_with_body("second partition", "SCH_SW_33103_11000", &second),
    ));

    let result = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let unbound = result
        .ir()
        .model
        .appearances
        .iter()
        .filter(|appearance| {
            appearance.schema.as_deref() == Some("entity-53")
                && appearance.id.as_str().contains("#901@")
        })
        .map(|appearance| appearance.base_color.expect("entity-53 color"))
        .collect::<Vec<_>>();
    assert_eq!(unbound.len(), 2);
    assert!(unbound.contains(&cadmpeg_ir::topology::Color::new(0.1, 0.2, 0.3, 1.0).unwrap()));
    assert!(unbound.contains(&cadmpeg_ir::topology::Color::new(0.9, 0.8, 0.7, 1.0).unwrap()));
}

#[test]
fn merged_opaque_geometry_retains_its_owning_site() {
    use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};

    let mut source = outer_header();
    source.extend(make_block(
        0x20,
        "Contents/Config-0-Partition",
        &parasolid_with_body(
            "partition body",
            "SCH_SW_33103_11000",
            &untyped_triangle(0.0),
        ),
    ));
    source.extend(make_block(
        0x21,
        "Contents/Config-1-Partition",
        &parasolid_with_body(
            "partition body",
            "SCH_SW_33103_11000",
            &untyped_triangle(10.0),
        ),
    ));
    let expected_records = crate::test_support::container::scan(&source)
        .blocks
        .iter()
        .map(|block| {
            cadmpeg_ir::ids::UnknownId::mint(format!("sldprt:file:block#{}", block.offset))
                .expect("identity grammar")
        })
        .collect::<std::collections::BTreeSet<_>>();

    let result = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();

    let surface_bindings = result
        .ir()
        .geometry
        .surfaces
        .iter()
        .map(|surface| {
            let Some(SolvedSurfaceGeometry::Unknown {
                record: Some(record),
            }) = surface.geometry.solved()
            else {
                panic!("site surface is not bound to opaque source bytes");
            };
            (surface.id.as_str().to_owned(), record.clone())
        })
        .collect::<Vec<_>>();
    let curve_bindings = result
        .ir()
        .geometry
        .curves
        .iter()
        .filter_map(|curve| match curve.geometry.solved() {
            Some(SolvedCurveGeometry::Unknown { record }) => {
                let record = record
                    .as_ref()
                    .expect("site curve is bound to opaque source bytes");
                Some((curve.id.as_str().to_owned(), record.clone()))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(surface_bindings.len(), 2);
    assert_eq!(curve_bindings.len(), 2);
    assert_eq!(
        surface_bindings
            .iter()
            .map(|(_, record)| record.clone())
            .collect::<std::collections::BTreeSet<_>>(),
        expected_records
    );
    assert_eq!(
        curve_bindings
            .iter()
            .map(|(_, record)| record.clone())
            .collect::<std::collections::BTreeSet<_>>(),
        expected_records
    );
    let unknowns = result.ir().native_unknowns("sldprt").unwrap();
    for (geometry, record) in surface_bindings.into_iter().chain(curve_bindings) {
        assert!(unknowns
            .iter()
            .find(|unknown| unknown.id == record)
            .is_some_and(|unknown| { unknown.links.iter().any(|link| link.as_str() == geometry) }));
    }
    assert!(cadmpeg_ir::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn unselected_deltas_bridges_do_not_enter_partition_membership() {
    let partition = triangle_body();
    let deltas = bridge(210, 220, 300);
    let mut cur = Cursor::new(sldprt_with_partition_and_deltas(&partition, &deltas));

    let result = SldprtCodec
        .decode(&mut cur, &DecodeOptions::default())
        .unwrap();

    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert!(result
        .ir()
        .geometry
        .points
        .iter()
        .all(|point| point.position().get().x != 10_000.0));
    let report =
        cadmpeg_ir::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(report.is_ok(), "validation findings: {:?}", report.findings);
}

#[test]
fn partition_vertex_precedence_ignores_ff_only_history_conflict() {
    let history = [false, true, false]
        .into_iter()
        .flat_map(|ff| framed_topology_vertex(51, 149, [0, 0, 0, 0, 61], None, 900, true, ff))
        .collect::<Vec<_>>();
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_partition_and_deltas(&triangle_body(), &history)),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(result.ir().geometry.vertices.len(), 3);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "topology.vertex-record-unresolved"));
}

#[test]
fn a_finite_vertex_tolerance_transfers_in_millimetres() {
    let mut body = triangle_body();
    let vertex = body
        .windows(3)
        .position(|head| head == [0x00, 0x12, 0xff])
        .unwrap();
    let at = vertex + 19;
    assert_eq!(
        body[at..at + 8],
        cadmpeg_parasolid::xt::driver::MISSING_TOLERANCE.to_be_bytes()
    );
    body[at..at + 8].copy_from_slice(&0.0001_f64.to_be_bytes());
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let values: Vec<_> = result
        .ir()
        .geometry
        .vertices
        .iter()
        .filter_map(|vertex| {
            vertex
                .tolerance
                .map(cadmpeg_ir::scalar::PositiveLength::get)
        })
        .collect();
    assert_eq!(values.len(), 1);
    assert!((values[0] - 0.1).abs() < f64::EPSILON);
}

#[test]
fn unused_history_vertex_conflict_has_no_topology_loss() {
    let history = [false, true]
        .into_iter()
        .flat_map(|ff| framed_topology_vertex(211, 149, [0, 0, 0, 0, 61], None, 900, true, ff))
        .collect::<Vec<_>>();
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_partition_and_deltas(&triangle_body(), &history)),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "topology.vertex-record-unresolved"));
}

#[test]
fn decode_deduplicates_partition_and_deltas_face_bindings() {
    use cadmpeg_ir::appearance::AppearanceTarget;

    let mut partition = triangle_sheet(&[owned_triangle(0, 700, 0.0)]);
    face_color_definition(&mut partition);
    partition.record(&entity51(
        1,
        700,
        FACE_COLOR_DEFINITION_ID,
        &[0, 0, 0, 0, 0, 900],
    ));
    partition.record(&entity53_color(900, [0.25, 0.5, 0.75]));
    let mut deltas = cadmpeg_parasolid::test_support::xt_nodes::XtNodes::new();
    face_color_definition(&mut deltas);
    deltas.record(&entity51(
        1,
        700,
        FACE_COLOR_DEFINITION_ID,
        &[0, 0, 0, 0, 0, 900],
    ));
    deltas.record(&entity53_color(900, [0.25, 0.5, 0.75]));

    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_partition_and_deltas(
                &partition.stream_body(),
                &deltas.stream_body(),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(result.ir().model.appearances.len(), 1);
    assert_eq!(
        result
            .ir()
            .model
            .appearance_bindings
            .iter()
            .filter(|binding| matches!(&binding.target.entity, AppearanceTarget::Face(_)))
            .count(),
        1
    );
    assert!(cadmpeg_ir::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

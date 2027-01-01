// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts};

use super::super::tests::CONE_WITH_POINT_APEX_SAT;
use super::super::{decode_with_header, AsmBrep, DecodeOptions, DecodePurpose, SubtypeSource};
use crate::ids::IdFormat;

const FORMAT: IdFormat = crate::asm_format!("f3d");

fn cone() -> &'static str {
    std::str::from_utf8(CONE_WITH_POINT_APEX_SAT).expect("ASCII fixture")
}

struct Expected {
    kind: &'static str,
    line: &'static str,
    given_up: Cause,
    cause: &'static str,
    dropped: &'static [&'static str],
    marked: &'static [&'static str],
}

fn decode(source: &str, purpose: DecodePurpose) -> AsmBrep {
    decode_and_give_up(source, purpose).0
}

fn decode_and_give_up(source: &str, purpose: DecodePurpose) -> (AsmBrep, Vec<LossNote>) {
    let bytes = source.as_bytes();
    crate::test_support::with_service_context(bytes, |ctx| {
        let parsed = crate::sat::parse(ctx, bytes).expect("synthetic SAT stream");
        let header = parsed.header.as_kernel_header();
        let brep = decode_with_header(
            ctx,
            &parsed.records,
            bytes,
            Some(&header),
            "stream",
            FORMAT,
            purpose,
        )
        .expect("synthetic cone decodes");
        let losses = brep
            .withheld
            .iter()
            .map(|record| {
                ctx.give_up_part(record.part("f3d"), record.cause, record.error())
                    .expect("part given up")
                    .loss()
            })
            .collect();
        (brep, losses)
    })
    .expect("service decode context")
}

fn inspect(source: &str) -> AsmBrep {
    let bytes = source.as_bytes();
    crate::test_support::with_service_context(bytes, |ctx| {
        let parsed = crate::sat::parse(ctx, bytes).expect("synthetic SAT stream");
        let header = parsed.header.as_kernel_header();
        ctx.scratch(bytes.len(), |scratch| {
            crate::brep::inspect(
                scratch,
                &parsed.records,
                DecodeOptions {
                    header: Some(&header),
                    source_bytes: None,
                    subtypes: SubtypeSource::Auto,
                    stream: "stream",
                    format: FORMAT,
                },
            )
        })
        .expect("synthetic cone decodes")
        .expect("the graph fits the retained allowance")
    })
    .expect("service decode context")
}

fn edited(from: &str, to: &str) -> String {
    assert_eq!(cone().matches(from).count(), 1, "edit target {from:?}");
    cone().replacen(from, to, 1)
}

fn assert_given_up(source: &str, expected: &[Expected]) {
    let (_, mut losses) = decode_and_give_up(source, DecodePurpose::Model);
    losses.sort_by_key(|loss| loss.message.clone());
    let mut expected = expected
        .iter()
        .map(|part| {
            let offset = source
                .find(&format!("{}\n", part.line))
                .unwrap_or_else(|| panic!("fixture holds {:?}", part.line));
            (
                format!("part {} stream=\"\" offset={offset} ", part.kind),
                part.given_up.kind(),
                part.given_up.severity(),
                part.cause,
                if part.marked.is_empty() {
                    format!("; dropped=[{}]", part.dropped.join(", "))
                } else {
                    format!(
                        "; dropped=[{}]; marked=[{}]",
                        part.dropped.join(", "),
                        part.marked.join(", ")
                    )
                },
            )
        })
        .collect::<Vec<_>>();
    expected.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(losses.len(), expected.len(), "{losses:#?}");
    for (loss, (head, code, severity, cause, tail)) in losses.iter().zip(&expected) {
        assert_eq!(&loss.code, code);
        assert_eq!(&loss.severity, severity);
        assert!(loss.message.starts_with(head.as_str()), "{}", loss.message);
        assert!(loss.message.contains(cause), "{}", loss.message);
        assert!(loss.message.ends_with(tail.as_str()), "{}", loss.message);
    }
}

#[test]
fn a_complete_solid_gives_up_no_record() {
    assert!(decode(cone(), DecodePurpose::Model).withheld.is_empty());
}

#[test]
fn a_withheld_record_keeps_the_bytes_of_its_record() {
    let face = "face $-1 -1 $-1 $-1 $6 $2 $-1 $99 forward single #";
    let source = edited("face $-1 -1 $-1 $-1 $6 $2 $-1 $8 forward single #", face);
    let brep = decode(&source, DecodePurpose::Model);
    assert_eq!(brep.withheld.len(), 1);
    let record = &brep.withheld[0];
    assert_eq!(record.kind, "face");
    let offset = source.find(&format!("{face}\n")).unwrap();
    assert_eq!(record.offset, offset);
    assert_eq!(record.bytes, face.as_bytes());
}

#[test]
fn a_withheld_record_whose_span_leaves_the_bytes_is_refused() {
    let face = "face $-1 -1 $-1 $-1 $6 $2 $-1 $99 forward single #";
    let source = edited("face $-1 -1 $-1 $-1 $6 $2 $-1 $8 forward single #", face);
    let offset = source.find(&format!("{face}\n")).unwrap();
    let framed = source.as_bytes();
    let read = &framed[..offset + face.len() - 1];
    let result = crate::test_support::with_service_context(framed, |ctx| {
        let parsed = crate::sat::parse(ctx, framed).expect("synthetic SAT stream");
        let header = parsed.header.as_kernel_header();
        decode_with_header(
            ctx,
            &parsed.records,
            read,
            Some(&header),
            "stream",
            FORMAT,
            DecodePurpose::Model,
        )
    })
    .expect("service decode context");
    let Err(error) = result else {
        panic!("the face record leaves the bytes the decode reads");
    };
    assert_eq!(
        error.to_string(),
        cadmpeg_core::CodecError::malformed(format_args!(
            "record 4 at byte {offset} declares {} bytes, beyond the {} the stream holds",
            face.len(),
            read.len()
        ))
        .to_string()
    );
}

#[test]
fn an_inspecting_decode_marks_the_shell_and_lists_no_record() {
    let source = edited(
        "face $-1 -1 $-1 $-1 $6 $2 $-1 $8 forward single #",
        "face $-1 -1 $-1 $-1 $6 $2 $-1 $99 forward single #",
    );
    let brep = inspect(&source);
    assert!(brep.withheld.is_empty());
    assert_eq!(brep.shells.len(), 1);
    assert_eq!(brep.shells[0].id.as_str(), "f3d:brep:entity#2");
    assert_eq!(brep.shells[0].unstated, Some(Unstated::Members));
    assert_eq!(
        brep.faces.len(),
        decode(&source, DecodePurpose::Model).faces.len()
    );
    assert!(brep.annotation_records.is_empty());
    assert!(brep.unknowns.is_empty());
}

#[test]
fn a_state_inspection_keeps_undecoded_bytes_and_their_carrier_location() {
    let vertex = "tvertex $-1 -1 $-1 $14 0 $19 $-1 0 -0.5 #";
    let source = edited("vertex $-1 -1 $-1 $14 0 $19 #", vertex);
    let bytes = source.as_bytes();
    let brep = crate::test_support::with_service_context(bytes, |ctx| {
        let parsed = crate::sat::parse(ctx, bytes).expect("cone with an undecoded vertex");
        let header = parsed.header.as_kernel_header();
        ctx.scratch(bytes.len(), |scratch| {
            crate::brep::inspect(
                scratch,
                &parsed.records,
                DecodeOptions {
                    header: Some(&header),
                    source_bytes: Some(bytes),
                    subtypes: SubtypeSource::Auto,
                    stream: "carrier",
                    format: FORMAT,
                },
            )
        })
        .expect("state decodes")
        .expect("state fits the scratch allowance")
    })
    .expect("service decode context");
    let [record] = brep.unknowns.as_slice() else {
        panic!("one undecoded source record");
    };
    assert_eq!(record.data(), Some(vertex.as_bytes()));
    let source = brep
        .annotation_records
        .iter()
        .find(|annotation| annotation.id.as_str() == record.id().as_str())
        .and_then(|annotation| annotation.source.as_ref())
        .expect("source location");
    assert_eq!(source.stream, "carrier");
    assert_eq!(source.offset, record.offset());
    assert!(brep.withheld.is_empty());
}

#[test]
fn a_face_whose_surface_names_no_record_drops_what_only_it_reaches_and_marks_its_shell() {
    let face = "face $-1 -1 $-1 $4 $5 $2 $-1 $99 forward single #";
    let source = edited("face $-1 -1 $-1 $4 $5 $2 $-1 $7 forward single #", face);
    assert_given_up(
        &source,
        &[Expected {
            kind: "face",
            line: face,
            given_up: Cause::Unreadable,
            cause: "the face record's surface reference names no record",
            dropped: &[
                "f3d:brep:entity#10",
                "f3d:brep:entity#12",
                "f3d:brep:entity#14",
                "f3d:brep:entity#16",
                "f3d:brep:entity#19",
                "f3d:brep:entity#3",
                "f3d:brep:entity#5",
                "f3d:brep:entity#9",
            ],
            marked: &["f3d:brep:entity#2"],
        }],
    );
    let brep = decode(&source, DecodePurpose::Model);
    assert!(!brep.withheld[0].is_face_on_no_shell());
    assert_eq!(brep.shells.len(), 1);
    assert_eq!(brep.shells[0].id.as_str(), "f3d:brep:entity#2");
    assert_eq!(brep.shells[0].unstated, Some(Unstated::Members));
}

const SHEET_FACE: &str = "face $-1 -1 $-1 $-1 $4 $2 $-1 $99 forward single #";

fn sheet(vertex: &str) -> String {
    format!(
        "23200 0 1 0 \n\
14 cadmpeg-tests 4 ACIS 0 \n\
1 1e-06 1e-10 \n\
body $-1 -1 $-1 $1 $-1 $-1 #\n\
lump $-1 -1 $-1 $-1 $2 $0 #\n\
shell $-1 -1 $-1 $-1 $-1 $3 $-1 $1 #\n\
{SHEET_FACE}\n\
loop $-1 -1 $-1 $-1 $5 $3 #\n\
coedge $-1 -1 $-1 $5 $5 $-1 $6 forward $4 0 $-1 #\n\
edge $-1 -1 $-1 $7 0 $7 6.283185307179586 $5 $8 forward @7 unknown #\n\
{vertex}\n\
ellipse-curve $-1 -1 $-1 0 0 0 0 0 1 5 0 0 1 I I #\n\
point $-1 -1 $-1 5 0 0 #\n\
End-of-ASM-data \n"
    )
}

fn assert_sheet_face_given_up(source: &str, dropped: &'static [&'static str]) {
    assert_given_up(
        source,
        &[Expected {
            kind: "face",
            line: SHEET_FACE,
            given_up: Cause::Unreadable,
            cause: "the face record's surface reference names no record",
            dropped,
            marked: &[],
        }],
    );
}

#[test]
fn a_sheet_face_on_a_dangling_surface_drops_its_edges_vertices_and_points() {
    let source = sheet("vertex $-1 -1 $-1 $6 0 $9 #");
    assert_sheet_face_given_up(
        &source,
        &[
            "f3d:brep:entity#3",
            "f3d:brep:entity#4",
            "f3d:brep:entity#5",
            "f3d:brep:entity#6",
            "f3d:brep:entity#7",
            "f3d:brep:entity#8",
            "f3d:brep:entity#9",
        ],
    );
    let brep = decode(&source, DecodePurpose::Model);
    assert!(brep.shells.is_empty());
    assert!(brep.edges.is_empty() && brep.vertices.is_empty() && brep.points.is_empty());
}

#[test]
fn a_sheet_face_on_a_dangling_surface_names_no_retained_record() {
    let source = sheet("tvertex $-1 -1 $-1 $6 0 $9 $-1 0 -0.5 #");
    let brep = decode(&source, DecodePurpose::Model);
    assert!(
        brep.unknowns
            .iter()
            .any(|record| record.id().as_str().ends_with("tvertex#7")),
        "{:?}",
        brep.unknowns
            .iter()
            .map(cadmpeg_ir::UnknownRecord::id)
            .collect::<Vec<_>>()
    );
    assert_sheet_face_given_up(
        &source,
        &[
            "f3d:brep:entity#3",
            "f3d:brep:entity#4",
            "f3d:brep:entity#5",
            "f3d:brep:entity#6",
            "f3d:brep:entity#8",
            "f3d:brep:entity#9",
        ],
    );
}

#[test]
fn an_edge_whose_vertex_reference_names_a_point_is_given_up() {
    let edge = "edge $-1 -1 $-1 $18 1 $18 0 $12 $-1 forward @7 unknown #";
    assert_given_up(
        &edited(
            "edge $-1 -1 $-1 $16 1 $16 0 $12 $-1 forward @7 unknown #",
            edge,
        ),
        &[Expected {
            kind: "edge",
            line: edge,
            given_up: Cause::Unreadable,
            cause: "the edge record's vertex reference names no vertex record",
            dropped: &["f3d:brep:entity#14"],
            marked: &[],
        }],
    );
}

#[test]
fn a_coedge_on_no_kept_loop_gives_up_it_and_its_emptied_loop() {
    let coedge = "coedge $-1 -1 $-1 $12 $12 $-1 $14 forward $99 0 $-1 #";
    assert_given_up(
        &edited(
            "coedge $-1 -1 $-1 $12 $12 $-1 $14 forward $9 0 $-1 #",
            coedge,
        ),
        &[
            Expected {
                kind: "coedge",
                line: coedge,
                given_up: Cause::Unreadable,
                cause: "the coedge record's loop is no loop of a kept face",
                dropped: &["f3d:brep:entity#12"],
                marked: &[],
            },
            Expected {
                kind: "loop",
                line: "loop $-1 -1 $-1 $-1 $12 $3 #",
                given_up: Cause::Undecoded,
                cause: "the loop record's coedge ring holds no coedge the loop owns",
                dropped: &["f3d:brep:entity#9"],
                marked: &[],
            },
        ],
    );
}

#[test]
fn a_face_on_no_shell_drops_its_surface_and_what_only_its_loops_reach() {
    let face = "face $-1 -1 $-1 $-1 $6 $-1 $-1 $8 forward single #";
    let source = edited("face $-1 -1 $-1 $-1 $6 $2 $-1 $8 forward single #", face);
    assert_given_up(
        &source,
        &[Expected {
            kind: "face",
            line: face,
            given_up: Cause::Undecoded,
            cause: "standalone source face has no shell owner",
            dropped: &[
                "f3d:brep:entity#11",
                "f3d:brep:entity#4",
                "f3d:brep:entity#6",
                "f3d:brep:entity#8",
            ],
            marked: &[],
        }],
    );
    let brep = decode(&source, DecodePurpose::Model);
    assert!(brep.withheld[0].is_face_on_no_shell());
    assert_eq!(
        brep.unknowns.len(),
        decode(cone(), DecodePurpose::Model).unknowns.len()
    );
}

#[test]
fn a_history_decode_gives_up_no_record() {
    let source = edited(
        "face $-1 -1 $-1 $-1 $6 $2 $-1 $8 forward single #",
        "face $-1 -1 $-1 $-1 $6 $2 $-1 $99 forward single #",
    );
    assert!(decode(&source, DecodePurpose::History).withheld.is_empty());
}

fn child_indices_of_face(source: &str, face_index: i64) -> Vec<i64> {
    let bytes = source.as_bytes();
    crate::test_support::with_service_context(bytes, |ctx| {
        let parsed = crate::sat::parse(ctx, bytes).expect("synthetic SAT stream");
        let view = super::super::dense::RecordTableView::new(None, &parsed.records)
            .expect("record table view");
        let reach = super::super::dense::ReachableBits::new(&view, false);
        let graph = super::super::entity::TableGraph {
            records: &parsed.records,
            view: &view,
            reach: &reach,
        };
        let face_pos = view.pos_of(face_index).expect("face record");
        super::face_children(&graph, face_index, &parsed.records[face_pos])
            .into_iter()
            .map(|(index, _)| index)
            .collect()
    })
    .expect("service decode context")
}

#[test]
fn walk_single_face_agrees_with_face_children_on_mismatched_loop_owner() {
    // Point loop 9's owner face (slot 5) to face 4 instead of face 3.
    let source = edited(
        "loop $-1 -1 $-1 $-1 $12 $3 #",
        "loop $-1 -1 $-1 $-1 $12 $4 #",
    );
    let brep = decode(&source, DecodePurpose::Model);
    assert!(
        !brep
            .loops
            .iter()
            .any(|lp| lp.id.as_str() == "f3d:brep:entity#9"),
        "loop 9 claims owner face 4 (not face 3) and must not be walked from face 3: {:?}",
        brep.loops
    );
    let children = child_indices_of_face(&source, 3);
    assert!(
        !children.contains(&9),
        "face_children must also exclude mismatched loop 9: {children:?}"
    );
    assert!(
        brep.withheld.iter().all(|record| !record
            .dropped
            .iter()
            .any(|id| id.as_str() == "f3d:brep:entity#9")),
        "mismatched loop 9 must not be dropped by face 3: {:?}",
        brep.withheld
    );
}

#[test]
fn mismatched_coedge_owner_is_withheld_and_excluded_from_face_children() {
    let coedge = "coedge $-1 -1 $-1 $12 $12 $-1 $14 forward $99 0 $-1 #";
    let source = edited(
        "coedge $-1 -1 $-1 $12 $12 $-1 $14 forward $9 0 $-1 #",
        coedge,
    );
    let children = child_indices_of_face(&source, 3);
    assert!(
        children.contains(&9) && !children.contains(&12),
        "face_children must include loop 9 and stop before mismatched coedge 12: {children:?}"
    );
    let brep = decode(&source, DecodePurpose::Model);
    assert!(
        !brep
            .coedges
            .iter()
            .any(|ce| ce.id.as_str() == "f3d:brep:entity#12"),
        "mismatched coedge 12 must not be emitted: {:?}",
        brep.coedges
    );
    assert!(
        brep.withheld.iter().any(|r| r.kind == "coedge"
            && r.dropped
                .iter()
                .any(|id| id.as_str() == "f3d:brep:entity#12")),
        "mismatched coedge 12 must be withheld: {:?}",
        brep.withheld
    );
    assert!(
        brep.withheld.iter().any(|r| r.kind == "loop"
            && r.dropped
                .iter()
                .any(|id| id.as_str() == "f3d:brep:entity#9")),
        "emptied loop 9 must be withheld: {:?}",
        brep.withheld
    );
    assert!(
        !brep.stats.unread_record_kinds.contains_key("coedge"),
        "withheld mismatched coedge must not be double-counted as unread: {:?}",
        brep.stats.unread_record_kinds
    );
}

// SPDX-License-Identifier: Apache-2.0
use crate::loss::SatLossCode;
use crate::SatCodec;
use cadmpeg_ir::codec::{Codec, DecodeResult};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;

const EPS_UNIT_CONVERSION: f64 = 1e-12;
fn decode_bytes(bytes: &[u8]) -> DecodeResult {
    SatCodec
        .decode(
            &mut std::io::Cursor::new(bytes),
            &cadmpeg_ir::codec::DecodeOptions::default(),
        )
        .unwrap()
}

fn unread_part(offset: usize) -> String {
    cadmpeg_ir::unknown::part::Part::at(
        crate::registry_ids::FORMAT,
        crate::decode::UNREAD_PART,
        cadmpeg_core::decode::u64_from_index(offset),
        &[],
        [cadmpeg_core::decode::ArenaClass::Model],
    )
    .id()
    .unwrap()
    .as_str()
    .to_owned()
}

fn assert_unread_given_up(
    losses: &[cadmpeg_ir::report::loss::LossNote],
    offset: usize,
    cause: cadmpeg_ir::unknown::part::Cause,
    code: SatLossCode,
) {
    let record = format!("record={}: ", unread_part(offset));
    let named = losses
        .iter()
        .filter(|loss| loss.message.contains(&record))
        .collect::<Vec<_>>();
    let [loss] = named.as_slice() else {
        panic!("one loss names the unread part: {losses:?}");
    };
    assert_eq!(loss.code, cause.kind());
    assert!(
        loss.message.contains(&code.kind().to_string()),
        "{}",
        loss.message
    );
    assert!(
        losses.iter().all(|loss| loss.code != code.kind()),
        "{losses:?}"
    );
}

#[track_caller]
fn assert_tail_is_unread(
    first: &[u8],
    tail: &[u8],
    cause: cadmpeg_ir::unknown::part::Cause,
    code: SatLossCode,
) -> Vec<u8> {
    let mut source = first.to_vec();
    source.extend(tail);
    let result = cadmpeg_test_support::EditableDecodeResult::from(decode_bytes(&source));
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_unread_given_up(&result.report().losses, first.len(), cause, code);
    assert_eq!(
        result
            .source_fidelity()
            .retained_record(&unread_part(first.len()))
            .unwrap()
            .data(),
        Some(tail)
    );
    source
}

#[test]
fn concatenated_sat_tables_preserve_each_independent_sphere() {
    let sphere = |x, radius, terminator: &str| {
        format!(
        "104 5 0 0\nbody $-1 $1 $-1 $-1 #\nlump $-1 $-1 $2 $0 #\nshell $-1 $-1 $-1 $3 $1 #\nface $-1 $-1 $-1 $2 $-1 $4 0 #\nsphere-surface $-1 {x} 0 0 {radius} 1 0 0 0 0 1 0 #\n{terminator}"
    )
    };
    for terminator in ["", "End-of-ACIS-data\n"] {
        let source = format!(
            "{}result\n{}",
            sphere(0, 2, terminator),
            sphere(10, 3, "End-of-ACIS-data\n")
        );
        let decoded = decode_bytes(source.as_bytes());
        assert_eq!(decoded.ir().geometry.bodies.len(), 2);
        assert_eq!(decoded.ir().geometry.faces.len(), 2);
        let surfaces = &decoded.ir().geometry.surfaces;
        assert_eq!(surfaces.len(), 2);
        let radii: Vec<_> = surfaces
            .iter()
            .map(|surface| match surface.geometry.solved().unwrap() {
                SolvedSurfaceGeometry::Sphere(sphere) => sphere.radius().get(),
                _ => panic!("sphere carrier"),
            })
            .collect();
        assert_eq!(radii.len(), 2);
        for (actual, expected) in radii.iter().zip([2.0, 3.0]) {
            assert!((actual - expected).abs() < EPS_UNIT_CONVERSION);
        }
        assert!(decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == SatLossCode::SourceConcatenatedStreamsRecovered.kind()));
        let editable = cadmpeg_test_support::EditableDecodeResult::from(decoded);
        assert_eq!(
            editable
                .source_fidelity()
                .retained_record("sat:source:concatenated-streams#0")
                .unwrap()
                .data(),
            Some(source.as_bytes())
        );
        let report = cadmpeg_check::validate::validate_neutral(editable.ir()).unwrap();
        assert!(report.is_ok(), "{report:?}");
    }
}

#[test]
fn concatenated_sat_streams_use_their_own_length_unit() {
    let sphere = |scale, radius| {
        format!("600 5 0 0\n1 T 4 ACIS 1 D\n{scale} 0.01 0.001\nbody $-1 $1 $-1 $-1 #\nlump $-1 $-1 $2 $0 #\nshell $-1 $-1 $-1 $3 $-1 $1 #\nface $-1 $-1 $-1 $2 $-1 $4 forward single #\nsphere-surface $-1 0 0 0 {radius} 1 0 0 0 0 1 forward_v I I I I #\nEnd-of-ACIS-data\n")
    };
    let decoded = decode_bytes(format!("{}{}", sphere(1, 2), sphere(10, 3)).as_bytes());
    assert_eq!(decoded.ir().geometry.bodies.len(), 2);
    let radii: Vec<_> = decoded
        .ir()
        .geometry
        .surfaces
        .iter()
        .map(|surface| match surface.geometry.solved().unwrap() {
            SolvedSurfaceGeometry::Sphere(sphere) => sphere.radius().get(),
            _ => panic!("sphere carrier"),
        })
        .collect();
    assert_eq!(radii, [2.0, 30.0]);
    assert!(cadmpeg_check::validate::validate_neutral(decoded.ir())
        .unwrap()
        .is_ok());
}

#[test]
fn concatenated_sat_different_save_format_retains_the_later_stream_unread() {
    let first = crate::test_support::test_streams::text_sphere_stream(1.0);
    let second = crate::test_support::test_streams::acis_text_sphere_stream(21_800);
    for terminator in [true, false] {
        let first = if terminator {
            first.clone()
        } else {
            String::from_utf8(first.clone())
                .unwrap()
                .replace("End-of-ASM-data\n", "")
                .into_bytes()
        };
        assert_tail_is_unread(
            &first,
            &second,
            cadmpeg_ir::unknown::part::Cause::Undecoded,
            SatLossCode::SourceStreamLayoutUnprojected,
        );
    }
}

#[test]
fn rejected_later_stream_retains_intervening_descriptive_lines() {
    for terminator in ["", "End-of-ACIS-data\n"] {
        let first = format!("104 5 0 0\nbody $-1 $1 $-1 $-1 #\nlump $-1 $-1 $2 $0 #\nshell $-1 $-1 $-1 $3 $1 #\nface $-1 $-1 $-1 $2 $-1 $4 0 #\nsphere-surface $-1 0 0 0 2 1 0 0 0 0 1 0 #\n{terminator}");
        for second in [
            crate::test_support::test_streams::acis_text_sphere_stream(21_800),
            b"9999999999 5 0 0\n".to_vec(),
        ] {
            let mut unread = b"result\nnext model\n".to_vec();
            unread.extend(second);
            assert_tail_is_unread(
                first.as_bytes(),
                &unread,
                cadmpeg_ir::unknown::part::Cause::Undecoded,
                SatLossCode::SourceStreamLayoutUnprojected,
            );
        }
    }
}

#[test]
fn a_pinned_decode_accepts_an_undecoded_later_stream() {
    let mut source = crate::test_support::test_streams::text_sphere_stream(1.0);
    let offset = source.len();
    let unread = b"9999999999 5 0 0\n";
    source.extend(unread);
    let admitted = decode_bytes(&source);
    assert_unread_given_up(
        &admitted.report().losses,
        offset,
        cadmpeg_ir::unknown::part::Cause::Undecoded,
        SatLossCode::SourceStreamLayoutUnprojected,
    );

    let mut options = cadmpeg_ir::codec::DecodeOptions::default();
    options.strictness.pinned = true;
    let pinned = SatCodec
        .decode(&mut std::io::Cursor::new(source), &options)
        .expect("a pinned decode accepts an undecoded stream");
    assert_eq!(pinned.ir().geometry.faces.len(), 1);
}

#[test]
fn a_pinned_decode_refuses_a_record_cut_by_the_end_of_input() {
    let mut source = String::from_utf8(crate::test_support::test_streams::text_sphere_stream(1.0))
        .unwrap()
        .replace("End-of-ASM-data\n", "")
        .into_bytes();
    let offset = source.len();
    source.extend(b"point $-1 -1 $-1 0 0 ");
    let admitted = decode_bytes(&source);
    assert_eq!(admitted.ir().geometry.faces.len(), 1);
    assert_unread_given_up(
        &admitted.report().losses,
        offset,
        cadmpeg_ir::unknown::part::Cause::Unreadable,
        SatLossCode::FramingRecordsUnread,
    );

    let mut options = cadmpeg_ir::codec::DecodeOptions::default();
    options.strictness.pinned = true;
    let failure = SatCodec
        .decode(&mut std::io::Cursor::new(source), &options)
        .expect_err("a pinned decode refuses an unreadable record");
    let cadmpeg_ir::codec::DecodeFailure::StrictRejected { rejection } = &failure else {
        panic!("expected a strict rejection, got {failure:?}");
    };
    assert_eq!(
        rejection.loss().code,
        cadmpeg_ir::unknown::part::record_unreadable_kind()
    );
    assert!(rejection
        .loss()
        .message
        .contains(&format!("record={}: ", unread_part(offset))));
}

#[test]
fn standalone_face_children_are_retained_without_entering_the_model() {
    let source = b"600 0 1 0\n1 T 4 ACIS 1 D\n1 0.01 0.001\n\
face $-1 $-1 $1 $-1 $-1 $2 forward single #\n\
loop $-1 $-1 $3 $0 #\n\
plane-surface $-1 0 0 0 0 0 1 1 0 0 forward_v I I I I #\n\
coedge $-1 $3 $3 $-1 $4 forward $1 $-1 #\n\
edge $-1 $5 0 $6 1 $3 $7 forward 0 #\n\
vertex $-1 $4 $8 #\nvertex $-1 $4 $9 #\n\
straight-curve $-1 0 0 0 1 0 0 I I #\n\
point $-1 0 0 0 #\npoint $-1 1 0 0 #\n\
body $-1 $11 $-1 $-1 #\n\
lump $-1 $-1 $12 $10 #\n\
shell $-1 $-1 $-1 $13 $-1 $11 #\n\
face $-1 $-1 $-1 $12 $-1 $14 forward single #\n\
sphere-surface $-1 0 0 0 2 1 0 0 0 0 1 forward_v I I I I #\n\
End-of-ACIS-data\n";
    let result = cadmpeg_test_support::EditableDecodeResult::from(decode_bytes(source));
    let geometry = &result.ir().geometry;
    assert_eq!(geometry.bodies.len(), 1);
    assert_eq!(geometry.faces.len(), 1);
    assert_eq!(geometry.surfaces.len(), 1);
    assert_eq!(geometry.faces[0].id.as_str(), "sat:brep:entity#13");
    assert!(geometry.loops.is_empty());
    assert!(geometry.coedges.is_empty());
    assert!(geometry.edges.is_empty());
    assert!(geometry.vertices.is_empty());
    assert!(geometry.points.is_empty());
    assert!(geometry.curves.is_empty());
    assert!(cadmpeg_check::validate::validate_neutral(result.ir())
        .unwrap()
        .is_ok());
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind()
            && loss.message.starts_with("part face ")
            && loss
                .message
                .contains("; dropped=[sat:brep:entity#0, sat:brep:entity#1, sat:brep:entity#2, sat:brep:entity#3, sat:brep:entity#4, sat:brep:entity#5, sat:brep:entity#6, sat:brep:entity#7, sat:brep:entity#8, sat:brep:entity#9]")
    }));
    assert_eq!(
        result
            .source_fidelity()
            .retained_record("sat:source:standalone-faces#0")
            .unwrap()
            .data(),
        Some(source.as_slice())
    );
}

const CONE_WITH_POINTLESS_APEX: &str = "23200 0 1 0 \n\
14 cadmpeg-tests 4 ACIS 0 \n\
1 1e-06 1e-10 \n\
body $-1 -1 $-1 $1 $-1 $-1 #\n\
lump $-1 -1 $-1 $-1 $2 $0 #\n\
shell $-1 -1 $-1 $-1 $-1 $3 $-1 $1 #\n\
face $-1 -1 $-1 $4 $5 $2 $-1 $7 forward single #\n\
face $-1 -1 $-1 $-1 $6 $2 $-1 $8 forward single #\n\
loop $-1 -1 $-1 $9 $10 $3 #\n\
loop $-1 -1 $-1 $-1 $11 $4 #\n\
cone-surface $-1 -1 $-1 0 0 0 0 0 1 5 0 0 1 I I -0.4472135954999579 0.8944271909999159 5 forward I I I I #\n\
plane-surface $-1 -1 $-1 0 0 0 0 0 -1 1 0 0 forward_v I I I I #\n\
loop $-1 -1 $-1 $-1 $12 $3 #\n\
coedge $-1 -1 $-1 $10 $10 $11 $13 forward $5 0 $-1 #\n\
coedge $-1 -1 $-1 $11 $11 $10 $13 reversed $6 0 $-1 #\n\
coedge $-1 -1 $-1 $12 $12 $-1 $14 forward $9 0 $-1 #\n\
edge $-1 -1 $-1 $15 0 $15 6.283185307179586 $10 $17 forward @7 unknown #\n\
edge $-1 -1 $-1 $16 1 $16 0 $12 $-1 forward @7 unknown #\n\
vertex $-1 -1 $-1 $13 0 $18 #\n\
vertex $-1 -1 $-1 $14 0 $-1 #\n\
ellipse-curve $-1 -1 $-1 0 0 0 0 0 1 5 0 0 1 I I #\n\
point $-1 -1 $-1 5 0 0 #\n\
point $-1 -1 $-1 0 0 10 #\n\
End-of-ACIS-data \n";

#[test]
fn a_vertex_the_shared_decode_leaves_out_is_given_up_and_refuses_a_pinned_decode() {
    let source = CONE_WITH_POINTLESS_APEX.as_bytes();
    let offset = CONE_WITH_POINTLESS_APEX
        .find("vertex $-1 -1 $-1 $14 0 $-1 #")
        .unwrap();
    let head = format!("part vertex stream=\"\" offset={offset} ");
    let admitted = decode_bytes(source);
    let charge = admitted
        .report()
        .losses
        .iter()
        .find(|loss| {
            loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind()
                && loss.message.starts_with(&head)
        })
        .unwrap_or_else(|| panic!("{:#?}", admitted.report().losses));
    assert!(charge.message.contains("the vertex record states no point"));
    assert!(
        charge.message.contains("sat:brep:entity#16"),
        "{}",
        charge.message
    );

    let mut options = cadmpeg_ir::codec::DecodeOptions::default();
    options.strictness.pinned = true;
    let failure = SatCodec
        .decode(&mut std::io::Cursor::new(source), &options)
        .expect_err("a pinned decode refuses a given-up vertex");
    let cadmpeg_ir::codec::DecodeFailure::StrictRejected { rejection } = &failure else {
        panic!("expected a strict rejection, got {failure:?}");
    };
    assert_eq!(
        rejection.loss().code,
        cadmpeg_ir::unknown::part::record_unreadable_kind()
    );
}

#[test]
fn stored_curve_reversed_copy_widens_vertex_tolerance_and_passes_consistency() {
    let source: &[u8] = b"23200 0 1 0 \n\
14 cadmpeg-tests 4 ACIS 0 \n\
1 1e-06 1e-10 \n\
body $-1 -1 $-1 $1 $-1 $-1 #\n\
lump $-1 -1 $-1 $-1 $2 $0 #\n\
shell $-1 -1 $-1 $-1 $-1 $3 $-1 $1 #\n\
face $-1 -1 $-1 $4 $5 $2 $-1 $7 forward single #\n\
face $-1 -1 $-1 $-1 $6 $2 $-1 $7 forward single #\n\
loop $-1 -1 $-1 $-1 $8 $3 #\n\
loop $-1 -1 $-1 $-1 $9 $4 #\n\
plane-surface $-1 -1 $-1 0 0 0 0 0 1 1 0 0 forward_v I I I I #\n\
coedge $-1 -1 $-1 $8 $8 $-1 $10 forward $5 0 $-1 #\n\
coedge $-1 -1 $-1 $9 $9 $-1 $11 forward $6 0 $-1 #\n\
edge $-1 -1 $-1 $12 0 $13 5 $8 $14 forward @7 unknown #\n\
edge $-1 -1 $-1 $17 -5 $12 0 $9 $14 reversed @7 unknown #\n\
vertex $-1 -1 $-1 $10 0 $15 #\n\
vertex $-1 -1 $-1 $10 0 $16 #\n\
straight-curve $-1 -1 $-1 0 0 0 1 0 0 I I #\n\
point $-1 -1 $-1 0 0 0 #\n\
point $-1 -1 $-1 5 0 0 #\n\
vertex $-1 -1 $-1 $11 0 $18 #\n\
point $-1 -1 $-1 5 0.05 0 #\n\
End-of-ASM-data \n";
    let decoded = decode_bytes(source);
    let annotations = &decoded.source_fidelity().annotations;
    let curve = "sat:brep:entity#14";
    let reversed = "sat:brep:entity#14:reversed";
    assert_eq!(
        annotations.provenance.get(reversed),
        annotations.provenance.get(curve)
    );
    assert!(annotations.provenance.contains_key(reversed));
    assert_eq!(
        annotations.exactness().get(reversed),
        annotations.exactness().get(curve)
    );
    let note = annotations
        .exactness()
        .get(reversed)
        .expect("straight curve direction is derived");
    assert_eq!(note.entity(), cadmpeg_ir::Exactness::ByteExact);
    assert!(note.fields().contains_key("geometry.value.direction"));

    let vertex = decoded
        .ir()
        .geometry
        .vertices
        .iter()
        .find(|vertex| vertex.id.as_str() == "sat:brep:entity#17")
        .expect("offset vertex on reversed edge");
    let tolerance = vertex
        .tolerance
        .expect("offset vertex tolerance is widened")
        .get();
    assert!((tolerance - 0.05).abs() < 1e-9, "tolerance={tolerance}");

    assert!(
        decoded.report().losses.iter().any(|loss| loss.code
            == cadmpeg_ir::report::loss::decode::DecodeLossCode::VertexToleranceWidened
                .note("")
                .code),
        "{:#?}",
        decoded.report().losses
    );

    let validation = cadmpeg_check::validate::validate_neutral(decoded.ir()).unwrap();
    assert!(
        !validation.findings.iter().any(|finding| {
            finding.rule.as_str() == "geometry_consistency.edge-curve-endpoints-miss-edge-vertex"
        }),
        "{:#?}",
        validation.findings
    );
}

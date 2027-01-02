// SPDX-License-Identifier: Apache-2.0
use cadmpeg_test_support::{wire, EditableDecodeResult};

use super::super::{
    TCODE_COMMENT, TCODE_LEGACY_BND, TCODE_LEGACY_BNDSTUFF, TCODE_LEGACY_FAC,
    TCODE_LEGACY_FACSTUFF, TCODE_LEGACY_SHL, TCODE_LEGACY_SHLSTUFF, TCODE_LEGACY_SRF,
    TCODE_LEGACY_SRFSTUFF,
};
use super::{
    chunk, legacy_boundary, legacy_chunk, legacy_face, legacy_face_archive, legacy_face_archive_in,
    legacy_face_archive_of, legacy_line, legacy_lines, legacy_square_trims, legacy_trim,
    legacy_trim_with, sealed_v1,
};
use crate::chunks::{chunk_at, ArchiveVersion};
use crate::loss::RhinoLossCode;

fn legacy_face_archive_with(corners: &[[f64; 3]], trim_flags: &[u8], glue: &[u16]) -> Vec<u8> {
    assert_eq!(corners.len(), trim_flags.len());
    let trims = (0..corners.len())
        .map(|index| {
            legacy_trim(
                corners[index],
                corners[(index + 1) % corners.len()],
                trim_flags[index],
            )
        })
        .collect::<Vec<_>>();
    legacy_face_archive_of(&trims, glue)
}

fn legacy_shell_archive(faces: &[Vec<u8>]) -> Vec<u8> {
    legacy_shell_archive_with(faces, &[])
}

fn legacy_shell_archive_with(faces: &[Vec<u8>], glue: &[u16]) -> Vec<u8> {
    let mut shell = 1_i32.to_le_bytes().to_vec();
    shell.extend(
        i32::try_from(faces.len())
            .expect("fixture value fits i32")
            .to_le_bytes(),
    );
    for value in [0.0_f64, 0.0, 0.0, 1.0, 1.0, 0.0] {
        shell.extend(value.to_le_bytes());
    }
    shell.extend(
        i32::try_from(glue.len())
            .expect("fixture value fits i32")
            .to_le_bytes(),
    );
    for mate in glue {
        shell.extend(mate.to_le_bytes());
    }
    shell.extend(faces.concat());
    let shell = legacy_chunk(
        TCODE_LEGACY_SHL,
        &legacy_chunk(TCODE_LEGACY_SHLSTUFF, &shell),
    );
    let mut archive = crate::chunks::MAGIC.to_vec();
    archive.extend(*b"       1");
    archive.extend(chunk(TCODE_COMMENT, b"legacy shell"));
    archive.extend(shell);
    archive
}

/// A square face whose trims have the flags `flags`. A face that states no
/// outer boundary does not read, but its trims do.
fn legacy_square(flags: [u8; 4], reads: bool) -> Vec<u8> {
    let corners = [
        [0.0_f64, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
    ];
    let trims = [0, 1, 2, 3]
        .map(|index| legacy_trim(corners[index], corners[(index + 1) % 4], flags[index]));
    legacy_face(Some((i32::from(!reads), &trims)), &[])
}

#[test]
fn v1_legacy_face_decodes_complete_brep_topology() {
    let result = sealed_v1(&legacy_face_archive(), "valid V1 face archive");
    let geometry = &result.ir().geometry;
    assert_eq!(geometry.bodies.len(), 1, "{:?}", result.report());
    assert_eq!(geometry.faces.len(), 1);
    assert_eq!(geometry.loops.len(), 1);
    assert_eq!(geometry.coedges.len(), 4);
    assert_eq!(geometry.edges.len(), 4);
    assert_eq!(geometry.pcurves.len(), 4);
    assert_eq!(geometry.surfaces.len(), 1);
    assert_eq!(wire::coverage(result.report())["legacy_v1_breps"], 1);
    let report =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(report.is_ok(), "{report:?}");
}

#[test]
fn v1_legacy_shell_decodes_nested_faces() {
    let result = sealed_v1(
        &legacy_shell_archive(&[legacy_face(Some((0, &legacy_square_trims(1))), &[])]),
        "valid V1 shell archive",
    );
    assert_eq!(
        result.ir().geometry.bodies.len(),
        1,
        "{:?}",
        result.report()
    );
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(wire::coverage(result.report())["legacy_v1_breps"], 1);
    let report =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(report.is_ok(), "{report:?}");
}

#[test]
fn v1_shell_gives_up_only_the_faces_that_do_not_read() {
    let whole = legacy_square_trims(1);
    let unedged = legacy_square_trims(0);
    let good = legacy_face(Some((0, &whole)), &[]);
    for (case, bad) in [
        ("no boundary", legacy_face(None, &[])),
        ("no edge", legacy_face(Some((0, &unedged)), &[])),
        ("no trim", legacy_face(Some((0, &[])), &[])),
        ("no outer boundary", legacy_face(Some((1, &whole)), &[])),
    ] {
        for faces in [[bad.clone(), good.clone()], [good.clone(), bad]] {
            let result = sealed_v1(&legacy_shell_archive(&faces), case);
            let geometry = &result.ir().geometry;
            assert_eq!(geometry.faces.len(), 1, "{case}: {:?}", result.report());
            assert_eq!(geometry.edges.len(), 4, "{case}");
            assert_eq!(geometry.surfaces.len(), 1, "{case}");
            let given_up = result
                .report()
                .losses
                .iter()
                .filter(|loss| loss.code.local_code() == RhinoLossCode::TopologyBrepFallback.code())
                .count();
            assert_eq!(given_up, 1, "{case}: {:?}", result.report());
            let report = cadmpeg_check::validate::validate_neutral(result.ir())
                .expect("validate the neutral model");
            assert!(report.is_ok(), "{case}: {report:?}");
        }
    }
}

#[test]
fn v1_neighbours_of_a_dropped_face_keep_their_shared_edges() {
    const OWN: u8 = 1;
    const GIVES: u8 = 5;
    const TAKES: u8 = 4;
    // The faces, the shell permutation, and the faces, edges, vertices and
    // losses that are left.
    type Case = (&'static str, Vec<Vec<u8>>, Vec<u16>, [usize; 4]);
    let unreadable = || {
        legacy_chunk(
            TCODE_LEGACY_FAC,
            &legacy_chunk(TCODE_LEGACY_FACSTUFF, &[0; 4]),
        )
    };
    let whole = [OWN; 4];
    let cases: [Case; 5] = [
        (
            "the dropped face stores the curve",
            vec![
                legacy_square([OWN, GIVES, OWN, OWN], false),
                legacy_square([OWN, TAKES, OWN, OWN], true),
            ],
            vec![1, 0],
            [1, 4, 4, 1],
        ),
        (
            "the good face stores the curve",
            vec![
                legacy_square([OWN, TAKES, OWN, OWN], false),
                legacy_square([OWN, GIVES, OWN, OWN], true),
            ],
            vec![1, 0],
            [1, 4, 4, 1],
        ),
        (
            "two faces are dropped",
            vec![
                legacy_square([GIVES, OWN, OWN, OWN], false),
                legacy_square([TAKES, GIVES, OWN, OWN], true),
                legacy_square([OWN, OWN, GIVES, OWN], false),
                legacy_square([OWN, TAKES, TAKES, OWN], true),
            ],
            vec![1, 0, 4, 5, 2, 3],
            [2, 7, 6, 2],
        ),
        (
            "the pairs beside two faces without a trim count",
            vec![
                legacy_square([OWN, GIVES, OWN, OWN], true),
                unreadable(),
                unreadable(),
                legacy_square([OWN, TAKES, OWN, OWN], true),
            ],
            vec![3, 2, 1, 0],
            [2, 7, 6, 2],
        ),
        (
            "the curve is lost with the dropped face",
            vec![
                unreadable(),
                legacy_square([OWN, TAKES, OWN, OWN], true),
                legacy_square(whole, true),
            ],
            vec![1, 0],
            [1, 4, 4, 2],
        ),
    ];
    for (case, faces, glue, [face_count, edges, vertices, losses]) in cases {
        let result = sealed_v1(&legacy_shell_archive_with(&faces, &glue), case);
        let geometry = &result.ir().geometry;
        assert_eq!(
            [
                geometry.faces.len(),
                geometry.edges.len(),
                geometry.vertices.len()
            ],
            [face_count, edges, vertices],
            "{case}: {:?}",
            result.report()
        );
        assert_eq!(geometry.coedges.len(), 4 * face_count, "{case}");
        for point in &geometry.points {
            let point = point.position().get();
            assert!(
                [point.x, point.y].iter().all(|at| [0.0, 1.0].contains(at)),
                "{case}: {point:?} is no corner"
            );
        }
        let given_up =
            result.report().losses.iter().filter(|loss| {
                loss.code.local_code() == RhinoLossCode::TopologyBrepFallback.code()
            });
        assert_eq!(given_up.count(), losses, "{case}: {:?}", result.report());
        let report = cadmpeg_check::validate::validate_neutral(result.ir())
            .expect("validate the neutral model");
        assert!(report.is_ok(), "{case}: {report:?}");
    }
}

#[test]
fn v1_rejected_brep_retains_its_source_without_partial_model_entities() {
    let mut source = legacy_face_archive();
    let baseline = sealed_v1(&source, "valid legacy face baseline");
    assert_eq!(baseline.ir().geometry.bodies.len(), 1);
    let offsets = source
        .windows(4)
        .enumerate()
        .filter_map(|(offset, bytes)| {
            (bytes == TCODE_LEGACY_BNDSTUFF.to_le_bytes()).then_some(offset)
        })
        .collect::<Vec<_>>();
    let [offset] = offsets.as_slice() else {
        panic!("fixture must contain exactly one boundary record");
    };
    let boundary = chunk_at(&source, *offset, source.len(), ArchiveVersion::V1, false)
        .expect("framed boundary");
    let role_offset = boundary.body().start + 4;
    source[role_offset..role_offset + 4].copy_from_slice(&1_i32.to_le_bytes());
    for typecode in [
        TCODE_LEGACY_BNDSTUFF,
        TCODE_LEGACY_BND,
        TCODE_LEGACY_FACSTUFF,
        TCODE_LEGACY_FAC,
    ] {
        let offsets = source
            .windows(4)
            .enumerate()
            .filter_map(|(offset, bytes)| (bytes == typecode.to_le_bytes()).then_some(offset))
            .collect::<Vec<_>>();
        let [offset] = offsets.as_slice() else {
            panic!("fixture must contain one ancestor of each type");
        };
        let chunk = chunk_at(&source, *offset, source.len(), ArchiveVersion::V1, false)
            .expect("framed ancestor");
        let body = chunk.body();
        let checksum = crate::chunks::crc16(0, &source[body.clone()]);
        source[body.end..chunk.next_offset()].copy_from_slice(&checksum.to_le_bytes());
    }
    let comment =
        chunk_at(&source, 32, source.len(), ArchiveVersion::V1, false).expect("framed comment");
    let face = chunk_at(
        &source,
        comment.next_offset(),
        source.len(),
        ArchiveVersion::V1,
        false,
    )
    .expect("framed face");
    let result =
        EditableDecodeResult::from(sealed_v1(&source, "invalid BREP remains source-retained"));
    let [root] = result.ir().model.product_definitions.as_slice() else {
        panic!("only the root definition is a model entity");
    };
    assert!(root.is_document_root() && root.bodies.is_empty());
    assert_eq!(result.ir().entity_count(), 1);
    assert!(result
        .source_fidelity()
        .retained_records()
        .values()
        .any(|record| {
            record.data() == Some(&source[comment.next_offset()..face.next_offset()])
        }));
    assert!(result
        .report()
        .notes
        .iter()
        .any(|note| { note.contains("states no outer boundary") }));
}

#[test]
fn v1_trim_curves_that_do_not_meet_report_the_moved_join() {
    let corners = [
        [0.0_f64, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
    ];
    let first = [
        [corners[0], [0.5, 0.0, 0.0]],
        [[0.5, 0.01, 0.0], corners[1]],
    ];
    let trims = [
        legacy_trim_with(
            1,
            false,
            &legacy_lines(&first, 2),
            Some(&legacy_lines(&first, 3)),
        ),
        legacy_trim(corners[1], corners[2], 1),
        legacy_trim(corners[2], corners[3], 1),
        legacy_trim(corners[3], corners[0], 1),
    ];
    let result = sealed_v1(&legacy_face_archive_of(&trims, &[]), "V1 face with a gap");
    let joins = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == RhinoLossCode::PolycurveJoinGap.kind())
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>();
    assert_eq!(joins.len(), 2, "{joins:?}");
    for carrier in ["trim 0", "C3 slot 0"] {
        assert!(
            joins
                .iter()
                .any(|message| message.contains(carrier) && message.contains("0.01")),
            "{carrier}: {joins:?}"
        );
    }
}

#[test]
fn v1_vertices_follow_trim_connectivity_not_nearby_coordinates() {
    let corners = [
        [0.0_f64, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0005, 0.0, 0.0],
        [0.0, 1.0, 0.0],
    ];
    let result = sealed_v1(
        &legacy_face_archive_with(&corners, &[1, 1, 1, 1], &[]),
        "nearby but topologically distinct V1 vertices are valid",
    );
    assert_eq!(result.ir().geometry.vertices.len(), 4);
    assert_eq!(result.ir().geometry.edges.len(), 4);
    let edge_endpoints = result
        .ir()
        .geometry
        .edges
        .iter()
        .map(|edge| {
            let ends = edge.ends.clone().unwrap();
            (ends.start, ends.end)
        })
        .collect::<Vec<_>>();
    assert_eq!(edge_endpoints[0].0, edge_endpoints[3].1);
    assert_ne!(edge_endpoints[0].0, edge_endpoints[2].0);
}

#[test]
fn v1_edge_against_its_trim_keeps_its_two_ends_apart() {
    let corners = [
        [0.0_f64, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
    ];
    let trims = [
        legacy_trim(corners[0], corners[1], 1),
        legacy_trim_with(
            1,
            true,
            &legacy_line(corners[1], corners[2], 2),
            Some(&legacy_line(corners[2], corners[1], 3)),
        ),
        legacy_trim(corners[2], corners[3], 1),
        legacy_trim(corners[3], corners[0], 1),
    ];
    let result = sealed_v1(
        &legacy_face_archive_of(&trims, &[]),
        "a V1 face with an edge that runs against its trim",
    );
    let geometry = &result.ir().geometry;
    assert_eq!(geometry.edges.len(), 4);
    let mut points = geometry
        .points
        .iter()
        .map(|point| {
            let point = point.position().get();
            [point.x, point.y, point.z]
        })
        .collect::<Vec<_>>();
    points.sort_by(|left, right| left.partial_cmp(right).expect("finite points"));
    assert_eq!(points, [corners[0], corners[3], corners[1], corners[2]]);
}

#[test]
fn v1_boundary_of_type_minus_one_bounds_its_face_without_a_role() {
    let corners = [
        [0.0_f64, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
    ];
    let trims = [0, 1, 2, 3].map(|at| legacy_trim(corners[at], corners[(at + 1) % 4], 1));
    for (boundary_type, classified) in [(0, true), (-1, false)] {
        let result = sealed_v1(
            &legacy_face_archive_in(boundary_type, &trims, &[]),
            "a V1 face with one boundary",
        );
        let geometry = &result.ir().geometry;
        let boundary = geometry.loops[0].id.clone();
        assert_eq!(
            geometry.faces[0].loops,
            if classified {
                cadmpeg_ir::topology::FaceLoops::classified(boundary, Vec::new())
            } else {
                cadmpeg_ir::topology::FaceLoops::unspecified(vec![boundary])
            }
        );
        assert_eq!(
            geometry.bodies[0].kind,
            cadmpeg_ir::topology::BodyKind::Sheet
        );
    }
}

#[test]
fn v1_seam_pairing_of_another_length_is_reported() {
    let corners = [
        [0.0_f64, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
    ];
    let result = sealed_v1(
        &legacy_face_archive_with(&corners, &[3, 3, 3, 3], &[1, 0]),
        "a V1 face that pairs two of its four seam trims",
    );
    assert_eq!(result.ir().geometry.edges.len(), 4);
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == RhinoLossCode::ObjectDecodeDiagnostic.kind()
            && loss.message.contains("pairs 2 Seam trims and stores 4")
    }));
}

#[test]
fn v1_seam_trims_without_a_pairing_are_reported() {
    let corners = [
        [0.0_f64, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
    ];
    let result = sealed_v1(
        &legacy_face_archive_with(&corners, &[3, 3, 3, 3], &[]),
        "a V1 face whose seam trims have no pairing",
    );
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == RhinoLossCode::ObjectDecodeDiagnostic.kind()
            && loss.message.contains("pairs 0 Seam trims and stores 4")
    }));
}

#[test]
fn v1_seam_glue_keeps_two_explicit_edge_curves_separate() {
    let corners = [
        [0.0_f64, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
    ];
    let result = sealed_v1(
        &legacy_face_archive_with(&corners, &[3, 3, 3, 3], &[1, 0, 3, 2]),
        "explicit seam edge curves are valid",
    );
    assert_eq!(result.ir().geometry.edges.len(), 4);
    assert_eq!(result.ir().geometry.curves.len(), 4);
    assert!(result
        .ir()
        .geometry
        .edges
        .iter()
        .all(|edge| edge.curve().is_some()));
}

#[test]
fn v1_seam_glue_attaches_curve_less_trim_to_explicit_edge() {
    let corners = [
        [0.0_f64, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
    ];
    let result = sealed_v1(
        &legacy_face_archive_with(&corners, &[3, 2, 3, 2], &[1, 0, 3, 2]),
        "curve-less seam partners are valid",
    );
    assert_eq!(result.ir().geometry.edges.len(), 2);
    assert_eq!(result.ir().geometry.curves.len(), 2);
    let coedges = &result.ir().geometry.coedges;
    assert_eq!(coedges[0].edge, coedges[1].edge);
    assert_eq!(coedges[2].edge, coedges[3].edge);
}

#[test]
fn v1_two_face_shared_edge_witness_checks_sense_and_radial_order() {
    use cadmpeg_ir::topology::Sense;

    let surface_over = |x0: f64, x1: f64| -> Vec<u8> {
        let mut stuff = vec![3, 0, 1, 1];
        stuff.extend(1_u16.to_le_bytes());
        stuff.extend(1_u16.to_le_bytes());
        stuff.extend([0, 0, 0, 0, 0, 0]);
        for value in [x0, 0.0, 0.0, x1, 1.0, 0.0] {
            stuff.extend(value.to_le_bytes());
        }
        for _ in 0..2 {
            stuff.extend(0.0_f64.to_le_bytes());
            stuff.extend(1.0_f64.to_le_bytes());
        }
        for point in [
            [x0, 0.0, 0.0],
            [x0, 1.0, 0.0],
            [x1, 0.0, 0.0],
            [x1, 1.0, 0.0],
        ] {
            for value in point {
                stuff.extend(value.to_le_bytes());
            }
        }
        legacy_chunk(
            TCODE_LEGACY_SRF,
            &legacy_chunk(TCODE_LEGACY_SRFSTUFF, &stuff),
        )
    };

    let make_face = |x0: f64,
                     x1: f64,
                     corners: [[f64; 3]; 4],
                     flags: [u8; 4],
                     revs: [bool; 4],
                     face_reversed: bool|
     -> Vec<u8> {
        let trims = (0..4)
            .map(|i| {
                let from = corners[i];
                let to = corners[(i + 1) % 4];
                let p_from = [from[0] - x0, from[1], 0.0];
                let p_to = [to[0] - x0, to[1], 0.0];
                // If the trim is reversed relative to the shared edge,
                // store its 3D edge curve oriented from `to` to `from`.
                let edge = (flags[i] & 1 != 0).then(|| {
                    if revs[i] {
                        legacy_line(to, from, 3)
                    } else {
                        legacy_line(from, to, 3)
                    }
                });
                legacy_trim_with(
                    flags[i],
                    revs[i],
                    &legacy_line(p_from, p_to, 2),
                    edge.as_deref(),
                )
            })
            .collect::<Vec<_>>();
        let mut face = i32::from(face_reversed).to_le_bytes().to_vec();
        face.extend(0_i32.to_le_bytes());
        face.extend(3_i32.to_le_bytes());
        for value in [x0, 0.0, 0.0, x1, 1.0, 0.0] {
            face.extend(value.to_le_bytes());
        }
        face.extend(0_i32.to_le_bytes());
        face.extend(surface_over(x0, x1));
        face.extend(legacy_boundary(0, &trims));
        legacy_chunk(
            TCODE_LEGACY_FAC,
            &legacy_chunk(TCODE_LEGACY_FACSTUFF, &face),
        )
    };

    let left = [
        [0.0_f64, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
    ];
    let right_ccw = [
        [1.0_f64, 0.0, 0.0],
        [2.0, 0.0, 0.0],
        [2.0, 1.0, 0.0],
        [1.0, 1.0, 0.0],
    ];
    // Flipped winding so trim 3 runs (1,0,0) -> (1,1,0) along the shared
    // edge, matching a face whose surface normal opposes `left`.
    let right_cw = [
        [1.0_f64, 1.0, 0.0],
        [2.0, 1.0, 0.0],
        [2.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
    ];

    // Consistent combinations: (f0_rev, f1_rev, t0_rev3d, t1_rev3d) where
    // (f0_rev ^ t0_rev3d) != (f1_rev ^ t1_rev3d) and shared 3D endpoints agree.
    let consistent = [
        (false, false, false, true, right_ccw),
        (false, false, true, false, right_ccw),
        (true, true, false, true, right_ccw),
        (true, false, false, false, right_cw),
        (false, true, true, true, right_cw),
    ];
    for (f0_rev, f1_rev, t0_rev, t1_rev, right) in consistent {
        let f0 = make_face(
            0.0,
            1.0,
            left,
            [1, 5, 1, 1],
            [false, t0_rev, false, false],
            f0_rev,
        );
        let f1 = make_face(
            1.0,
            2.0,
            right,
            [1, 1, 1, 4],
            [false, false, false, t1_rev],
            f1_rev,
        );
        let result = sealed_v1(
            &legacy_shell_archive_with(&[f0, f1], &[1, 0]),
            "consistent V1 two-face shared edge",
        );
        let geometry = &result.ir().geometry;
        assert_eq!(geometry.faces.len(), 2);
        assert_eq!(geometry.edges.len(), 7);
        let shared_edge = geometry
            .edges
            .iter()
            .find(|edge| {
                geometry
                    .coedges
                    .iter()
                    .filter(|coedge| coedge.edge == edge.id)
                    .count()
                    == 2
            })
            .expect("one shared edge");
        let pair = geometry
            .coedges
            .iter()
            .filter(|coedge| coedge.edge == shared_edge.id)
            .collect::<Vec<_>>();
        assert_eq!(pair.len(), 2);
        assert_eq!(pair[0].radial_next, pair[1].id);
        assert_eq!(pair[1].radial_next, pair[0].id);
        assert_ne!(
            pair[0].sense, pair[1].sense,
            "f0={f0_rev} f1={f1_rev} t0={t0_rev} t1={t1_rev}"
        );
        let expected_s0 = if t0_rev ^ f0_rev {
            Sense::Reversed
        } else {
            Sense::Forward
        };
        let expected_s1 = if t1_rev ^ f1_rev {
            Sense::Reversed
        } else {
            Sense::Forward
        };
        assert_eq!(pair[0].sense, expected_s0);
        assert_eq!(pair[1].sense, expected_s1);
        let report =
            cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate neutral model");
        assert!(report.is_ok(), "{report:?}");
        assert!(
            !report.findings.iter().any(|finding| {
                finding.rule.as_str() == "topology.two-member-radial-ring-equal-coedge"
            }),
            "unexpected equal-sense warning for f0={f0_rev} f1={f1_rev} t0={t0_rev} t1={t1_rev}"
        );
    }

    // Inconsistent source pair: both faces forward, both trims reversed_3d=false.
    // The decoder preserves the stored orientations and validation reports the
    // equal-sense warning rather than inventing a flip.
    let f0 = make_face(
        0.0,
        1.0,
        left,
        [1, 5, 1, 1],
        [false, false, false, false],
        false,
    );
    let f1 = make_face(
        1.0,
        2.0,
        right_ccw,
        [1, 1, 1, 4],
        [false, false, false, false],
        false,
    );
    let inconsistent = sealed_v1(
        &legacy_shell_archive_with(&[f0, f1], &[1, 0]),
        "inconsistent V1 two-face shared edge",
    );
    let report = cadmpeg_check::validate::validate_neutral(inconsistent.ir())
        .expect("validate neutral model");
    assert!(
        report.findings.iter().any(|finding| {
            finding.rule.as_str() == "topology.two-member-radial-ring-equal-coedge"
        }),
        "expected equal-sense warning: {:?}",
        report.findings
    );
}

#[test]
fn v1_face_with_mismatched_pcurve_falls_back_to_valid_carriers() {
    let trims = [
        legacy_trim_with(
            1,
            false,
            &legacy_line([0.0, 5.0, 0.0], [1.0, 5.0, 0.0], 2),
            Some(&legacy_line([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], 3)),
        ),
        legacy_trim([1.0, 0.0, 0.0], [1.0, 1.0, 0.0], 1),
        legacy_trim([1.0, 1.0, 0.0], [0.0, 1.0, 0.0], 1),
        legacy_trim([0.0, 1.0, 0.0], [0.0, 0.0, 0.0], 1),
    ];
    let result = sealed_v1(
        &legacy_face_archive_of(&trims, &[]),
        "V1 face with mismatched pcurve",
    );
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert!(
        result
            .ir()
            .geometry
            .coedges
            .iter()
            .any(|coedge| coedge.pcurves.is_empty()),
        "expected failing coedge pcurve to be dropped"
    );
    assert!(
        result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == RhinoLossCode::TrimPcurveDropped.kind()),
        "expected TrimPcurveDropped loss: {:?}",
        result.report().losses
    );
    let report =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate neutral model");
    assert!(report.is_ok(), "{report:?}");
}

#[test]
fn only_a_v1_carrier_that_joins_segments_is_derived() {
    let corners = [
        [0.0_f64, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
    ];
    let middle = [0.5, 0.0, 0.0];
    let halves = [[corners[0], middle], [middle, corners[1]]];
    let trims = [
        legacy_trim_with(
            1,
            false,
            &legacy_lines(&halves, 2),
            Some(&legacy_lines(&halves, 3)),
        ),
        legacy_trim(corners[1], corners[2], 1),
        legacy_trim(corners[2], corners[3], 1),
        legacy_trim(corners[3], corners[0], 1),
    ];
    let result = sealed_v1(
        &legacy_face_archive_of(&trims, &[]),
        "a V1 face with a side of two segments",
    );
    let exactness = result.source_fidelity().annotations.exactness();
    let is_derived = |id: &str| {
        exactness
            .get(id)
            .is_some_and(|note| note.entity() == cadmpeg_ir::Exactness::Derived)
    };
    let geometry = &result.ir().geometry;
    let mut sides = geometry
        .coedges
        .iter()
        .map(|coedge| {
            let edge = geometry
                .edges
                .iter()
                .find(|edge| edge.id == coedge.edge)
                .expect("the edge of the coedge");
            let ends = edge.ends.as_ref().expect("edge ends");
            let position = |vertex: &cadmpeg_ir::ids::VertexId| {
                let vertex = geometry
                    .vertices
                    .iter()
                    .find(|candidate| candidate.id == *vertex)
                    .expect("vertex");
                let point = geometry
                    .points
                    .iter()
                    .find(|point| point.id == vertex.point)
                    .expect("point")
                    .position()
                    .get();
                [point.x, point.y]
            };
            (
                position(&ends.start),
                [
                    is_derived(edge.curve().expect("edge curve").as_str()),
                    is_derived(coedge.pcurves[0].pcurve.as_str()),
                ],
            )
        })
        .collect::<Vec<_>>();
    sides.sort_by(|left, right| left.0.partial_cmp(&right.0).expect("finite points"));
    assert_eq!(
        sides,
        [
            ([0.0, 0.0], [true, true]),
            ([0.0, 1.0], [false, false]),
            ([1.0, 0.0], [false, false]),
            ([1.0, 1.0], [false, false]),
        ]
    );
}

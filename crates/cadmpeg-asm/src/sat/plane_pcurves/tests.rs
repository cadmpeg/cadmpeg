// SPDX-License-Identifier: Apache-2.0

use super::{convert, face_bound_pcurves};
use crate::sab::{Record, Token};
use std::collections::BTreeSet;

fn record(index: i64, name: &str, tokens: Vec<Token>) -> Record {
    crate::test_support::sab::record(
        usize::try_from(index).expect("test value fits"),
        name,
        tokens,
    )
}

fn refs(fields: &[i64]) -> Vec<Token> {
    fields.iter().copied().map(Token::Ref).collect()
}

fn ring(first: i64, count: i64, owner: i64, pcurve: i64) -> Vec<Record> {
    (0..count)
        .map(|coedge| {
            let next = first + (coedge + 1) % count;
            let fields = [-1, -1, -1, next, -1, -1, -1, -1, owner, pcurve + coedge];
            record(first + coedge, "coedge", refs(&fields))
        })
        .collect()
}

#[test]
fn faces_sharing_one_loop_bind_its_pcurves_once_per_kind() {
    const FACES: i64 = 1 << 12;
    const COEDGES: i64 = 1 << 12;
    const PCURVES: i64 = 1 << 30;
    let (cone_face, plane, cone, shared) = (FACES, FACES + 1, FACES + 2, FACES + 3);
    let face = |index, surface| {
        record(
            index,
            "face",
            refs(&[-1, -1, -1, -1, shared, -1, -1, surface]),
        )
    };
    let mut records = (0..FACES)
        .map(|index| face(index, plane))
        .collect::<Vec<_>>();
    records.push(face(cone_face, cone));
    records.push(record(plane, "plane", Vec::new()));
    records.push(record(cone, "cone", Vec::new()));
    records.push(record(
        shared,
        "loop",
        refs(&[-1, -1, -1, -1, shared + 1, 0]),
    ));
    records.extend(ring(shared + 1, COEDGES, shared, PCURVES));
    let (on_plane, elsewhere) = face_bound_pcurves(&records);
    let expected = (PCURVES..PCURVES + COEDGES)
        .map(|pcurve| usize::try_from(pcurve).expect("test value fits"))
        .collect::<BTreeSet<_>>();
    assert_eq!(on_plane, expected);
    assert_eq!(elsewhere, expected);
}

#[test]
fn many_blocks_of_one_owner_convert_with_one_copy() {
    const BLOCKS: i64 = 1 << 12;
    let (face, plane, lp, first_coedge) = (0, 1, 2, 3);
    let first_pcurve = first_coedge + BLOCKS;
    let owner = first_pcurve + BLOCKS;
    let mut records = vec![
        record(face, "face", refs(&[-1, -1, -1, -1, lp, -1, -1, plane])),
        record(plane, "plane", Vec::new()),
        record(lp, "loop", refs(&[-1, -1, -1, -1, first_coedge, face])),
    ];
    records.extend(ring(first_coedge, BLOCKS, lp, first_pcurve));
    records.extend((0..BLOCKS).map(|block| {
        let tokens = vec![
            Token::SubtypeOpen,
            Token::Ident("ref".into()),
            Token::Long(block),
            Token::SubtypeClose,
        ];
        record(first_pcurve + block, "pcurve", tokens)
    }));
    let block = |block: i64| {
        let pole = f64::from(i32::try_from(block).expect("test value fits"));
        vec![
            Token::SubtypeOpen,
            Token::Ident("exp_par_cur".into()),
            Token::Ident("nubs".into()),
            Token::Long(1),
            Token::Enum(0),
            Token::Long(2),
            Token::Double(0.0),
            Token::Long(1),
            Token::Double(1.0),
            Token::Long(1),
            Token::Double(pole),
            Token::Double(1.0),
            Token::Double(2.0),
            Token::Double(pole),
            Token::SubtypeClose,
        ]
    };
    records.push(record(
        owner,
        "intcurve",
        (0..BLOCKS).flat_map(block).collect(),
    ));
    let owner = usize::try_from(owner).expect("test value fits");
    let inch = 25.4;
    convert(&mut records, &[(0, inch), (owner + 1, 1.0)]).unwrap();
    let expected = (0..BLOCKS)
        .flat_map(|index| {
            let mut tokens = block(index);
            for coordinate in &mut tokens[10..14] {
                if let Token::Double(value) = coordinate {
                    *value = super::length_cm(*value, inch).unwrap();
                }
            }
            tokens
        })
        .collect::<Vec<_>>();
    assert_eq!(&records[owner].tokens[..], &expected[..]);
}

#[test]
fn shared_plane_and_nonplane_pcurve_reports_conflict_when_scaled() {
    let source = "700 0 1 0\n\
4 ACIS 3 7.0 9 Synthetic\n\
25.4 1e-6 1e-10\n\
body $-1 -1 $-1 $1 $-1 $-1 #\n\
lump $-1 -1 $-1 $-1 $2 $0 #\n\
shell $-1 -1 $-1 $-1 $-1 $3 $-1 $1 #\n\
face $-1 -1 $-1 $4 $5 $2 $-1 $7 forward single #\n\
face $-1 -1 $-1 $-1 $6 $2 $-1 $8 forward single #\n\
loop $-1 -1 $-1 $-1 $9 $3 #\n\
loop $-1 -1 $-1 $-1 $10 $4 #\n\
plane-surface $-1 -1 $-1 0 0 0 0 0 1 1 0 0 forward_v I I I I #\n\
cone-surface $-1 -1 $-1 0 0 0 0 0 1 1 0 0 1 I I 0 1 1 forward I I I I #\n\
coedge $-1 -1 $-1 $9 $9 $-1 $-1 forward $5 $11 #\n\
coedge $-1 -1 $-1 $10 $10 $-1 $-1 forward $6 $11 #\n\
pcurve $-1 -1 $-1 0 forward { exp_par_cur nubs 1 open 2 0 1 1 1 0 0 1 0 0 null_surface } 0 0 #\n\
End-of-ACIS-data\n";
    crate::test_support::with_service_context(source.as_bytes(), |ctx| {
        let parsed = crate::sat::parse(ctx, source.as_bytes()).unwrap();
        assert!(
            parsed
                .framing
                .iter()
                .any(|d| d.kind == crate::sat::StreamDiagnosticKind::SharedPcurveUnit),
            "expected shared plane/non-plane pcurve diagnostic, got {:?}",
            parsed.framing
        );
    })
    .unwrap();
}

#[test]
fn shared_pcurve_without_trailing_double_pair_is_not_flagged() {
    let mut records = vec![
        record(0, "face", refs(&[-1, -1, -1, -1, 2, -1, -1, 4])),
        record(1, "face", refs(&[-1, -1, -1, -1, 3, -1, -1, 5])),
        record(2, "loop", refs(&[-1, -1, -1, -1, 6, 0])),
        record(3, "loop", refs(&[-1, -1, -1, -1, 7, 1])),
        record(4, "plane", Vec::new()),
        record(5, "cone", Vec::new()),
    ];
    records.extend(ring(6, 1, 2, 8));
    records.extend(ring(7, 1, 3, 8));
    records.push(record(8, "pcurve", vec![Token::Long(0), Token::Ref(4)]));
    let conflicts = convert(&mut records, &[(0, 25.4)]).unwrap();
    assert!(
        conflicts.is_empty(),
        "expected no conflict, got {conflicts:?}"
    );
}

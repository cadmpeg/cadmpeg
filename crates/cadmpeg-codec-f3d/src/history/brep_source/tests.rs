// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::ids::BodyId;

use super::{
    active_brep_face_matches_source, entity_brep_source, historical_brep_source,
    is_history_of_blob, output_history,
};
use cadmpeg_f3d_native::history_records::AsmHistory;

fn histories<const N: usize>(blobs: [&str; N]) -> [AsmHistory; N] {
    blobs.map(|blob| {
        AsmHistory::new(
            cadmpeg_f3d_native::ids::native_scoped_id(
                &format!("Breps.BlobParts/BREP.{blob}"),
                "asm-history",
                0,
            ),
            0,
            None,
            false,
            Vec::new(),
        )
    })
}

#[test]
fn the_output_blob_disambiguates_equal_state_identifiers() {
    let histories = histories(["a", "b"]);
    let output = |ids: &[&str], primary| {
        let bodies = ids
            .iter()
            .map(|id| BodyId::mint(*id).unwrap())
            .collect::<Vec<_>>();
        output_history(&bodies, &histories, primary)
    };
    assert_eq!(output(&["f3d:brep/a/brep:entity#1"], None), Some(0));
    assert_eq!(
        output(&["f3d:brep:entity#1"], Some("Breps.BlobParts/BREP.b")),
        Some(1)
    );
    assert_eq!(output(&["f3d:brep:entity#1"], None), None);
    assert_eq!(
        output(
            &["f3d:brep/a/brep:entity#1", "f3d:brep/b/brep:entity#2"],
            None
        ),
        None
    );
}

#[test]
fn only_an_id_with_the_stream_of_its_brep_names_that_brep() {
    for (id, expected) in [
        ("f3d:brep/b.smbh/brep:entity#1", true),
        ("f3d:part@brep/b.smbh/brep:entity#1", true),
        ("f3d:brep/ab.smbh/brep:entity#1", false),
        ("f3d:brep/a.smbh/brep:entity#1", false),
        ("f3d:brep:entity#1", false),
    ] {
        assert_eq!(entity_brep_source(id) == Some("b.smbh"), expected, "{id}");
    }
}

#[test]
fn historical_brep_source_qualifies_state_local_candidates() {
    assert_eq!(
        historical_brep_source("f3d:asset/Breps.BlobParts/BREP.example.smbh:asm-delta-state#42"),
        Some("example.smbh")
    );
    assert_eq!(historical_brep_source("f3d:unqualified:state#42"), None);
}

#[test]
fn a_blob_name_with_a_character_that_an_id_escapes_names_its_history() {
    let [history] = histories(["part #1.smbh"]);
    assert_ne!(historical_brep_source(&history.id), Some("part #1.smbh"));
    assert!(is_history_of_blob(&history.id, "BREP.part #1.smbh"));
    assert!(!is_history_of_blob(&history.id, "BREP.part #2.smbh"));
}

#[test]
fn active_brep_face_namespace_accepts_default_or_matching_named_source() {
    use cadmpeg_ir::ids::FaceId;

    assert!(active_brep_face_matches_source(
        &FaceId::mint("f3d:brep:entity#17").expect("identity grammar"),
        "history"
    ));
    assert!(active_brep_face_matches_source(
        &FaceId::mint("f3d:brep/history/brep:entity#17").expect("identity grammar"),
        "history"
    ));
    assert!(!active_brep_face_matches_source(
        &FaceId::mint("f3d:brep/other/brep:entity#17").expect("identity grammar"),
        "history"
    ));
}

#[test]
fn sole_history_for_faces_disambiguates_unqualified_ids_by_primary_brep() {
    use cadmpeg_ir::ids::FaceId;

    let histories = histories(["a", "b"]);
    let unqualified = FaceId::mint("f3d:brep:entity#17").expect("identity grammar");
    let qualified_a = FaceId::mint("f3d:brep/a/brep:entity#17").expect("identity grammar");
    for mode in [super::FaceMatch::Any, super::FaceMatch::All] {
        assert_eq!(
            super::sole_history_for_faces(&histories, &[&unqualified], mode, None)
                .map(|h| h.id.as_str()),
            None
        );
        assert_eq!(
            super::sole_history_for_faces(
                &histories,
                &[&unqualified],
                mode,
                Some("Breps.BlobParts/BREP.b"),
            )
            .map(|h| h.id.as_str()),
            Some(histories[1].id.as_str())
        );
        assert_eq!(
            super::sole_history_for_faces(&histories, &[&qualified_a], mode, None)
                .map(|h| h.id.as_str()),
            Some(histories[0].id.as_str())
        );
    }
    assert_eq!(
        super::sole_history_for_faces(&histories, &[], super::FaceMatch::All, Some("BREP.a"))
            .map(|h| h.id.as_str()),
        None
    );
}

// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of an unfold.

use crate::test_support::design_facts::{feature, operation, picks, wire};

/// Each plate of 2 mm has a wall of 20 mm at x = 0 and at x = 60 mm.
#[test]
fn an_unfold_states_its_stationary_face_and_both_faces_of_each_bend() {
    for (bytes, normal, faces) in [
        // The top of the plate stays in place, and the bend at x = 60 mm opens.
        (
            &include_bytes!("../../../../corpus/f3d/unfold_one_bend.f3d")[..],
            "z",
            2,
        ),
        // The inner face of the wall at x = 62 mm stays, and both bends open.
        (
            &include_bytes!("../../../../corpus/f3d/unfold_from_wall.f3d")[..],
            "x",
            4,
        ),
    ] {
        let result = super::corpus_decode(bytes);
        let validation = cadmpeg_check::validate::validate_neutral(result.ir()).unwrap();
        assert!(validation.is_ok(), "{validation:#?}");
        let ir = wire(result.ir());
        let sheet = operation(feature(&ir, "Unfold1"), "sheet_metal");
        assert_eq!(sheet["kind"]["kind"], "unfold", "{sheet}");
        let unfold = &sheet["kind"]["value"];
        let fixed = picks(&unfold["fixed"]);
        assert_eq!(fixed.len(), 1, "{sheet}");
        let plane = &fixed[0]["witness"]["surface"];
        assert_eq!(plane["kind"], "plane", "{sheet}");
        let along = plane["normal"][normal].as_f64().expect("a normal");
        assert!((along.abs() - 1.0).abs() < 1e-9, "{plane}");
        assert_eq!(unfold["bends"]["kind"], "selected", "{sheet}");
        let bends = picks(&unfold["bends"]);
        assert_eq!(bends.len(), faces, "{sheet}");
        for bend in bends {
            assert_eq!(bend["witness"]["surface"]["kind"], "cylinder", "{sheet}");
        }
        assert!(sheet["native_options"]["f3d:unfold_all_bends"].is_null());
        let codes = result.report().losses.iter().map(|loss| &loss.code);
        assert!(codes
            .map(ToString::to_string)
            .all(|code| !code.contains("unfold-")));
    }
}

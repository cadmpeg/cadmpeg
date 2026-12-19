// SPDX-License-Identifier: Apache-2.0
//! End-to-end STEP conversion tests verifying neutral `PRODUCT` identifiers.

use std::collections::HashSet;
use std::fs;

use assert_cmd::Command;
use tempfile::tempdir;

#[test]
fn convert_fusion_and_solidworks_to_step_uses_neutral_product_ids() {
    let dir = tempdir().unwrap();
    let inputs = [
        (
            "part.f3d",
            include_bytes!(
                "../../../cadmpeg-codec-f3d/tests/golden/fixtures/cyl_spline_surface.f3d"
            )
            .as_slice(),
            "cadmpeg_model",
        ),
        (
            "assembly.f3d",
            include_bytes!("../../../../corpus/f3d/occurrence_component_renamed.f3d").as_slice(),
            "root",
        ),
        (
            "part.sldprt",
            include_bytes!(
                "../../../cadmpeg-codec-sldprt/tests/golden/fixtures/analytic_planar.sldprt"
            )
            .as_slice(),
            "cadmpeg_model",
        ),
    ];

    for (name, bytes, expected_root_id) in inputs {
        let input = dir.path().join(name);
        let output = dir.path().join(format!("{name}.step"));
        fs::write(&input, bytes).unwrap();
        Command::cargo_bin("cadmpeg")
            .unwrap()
            .args([
                "convert",
                input.to_str().unwrap(),
                "--to",
                "step",
                "-o",
                output.to_str().unwrap(),
            ])
            .assert()
            .success();

        let step = fs::read_to_string(&output).unwrap();
        let product_lines: Vec<&str> = step
            .lines()
            .filter_map(|line| line.split_once(" = PRODUCT('").map(|(_, rest)| rest))
            .collect();
        assert!(!product_lines.is_empty(), "{name}: no PRODUCT records");

        let ids: Vec<&str> = product_lines
            .iter()
            .map(|rest| rest.split('\'').next().expect("PRODUCT id"))
            .collect();
        assert!(
            ids.contains(&expected_root_id),
            "{name}: expected '{expected_root_id}' in {ids:?}"
        );
        let unique: HashSet<&str> = ids.iter().copied().collect();
        assert_eq!(
            unique.len(),
            ids.len(),
            "{name}: duplicate PRODUCT ids {ids:?}"
        );
        for id in &ids {
            assert!(!id.is_empty(), "{name}: empty PRODUCT id");
            assert!(!id.contains("f3d:"), "{name}: leaked f3d prefix in {id}");
            assert!(
                !id.contains("sldprt:"),
                "{name}: leaked sldprt prefix in {id}"
            );
            assert!(!id.contains('#'), "{name}: leaked '#' in {id}");
            assert!(!id.contains(':'), "{name}: leaked ':' in {id}");
        }
    }
}

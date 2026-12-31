// SPDX-License-Identifier: Apache-2.0
//! Saved views of the NIST MBE PMI STEP specimens.

use cadmpeg_ir::drawings::{DrawingDefinition, View};
use cadmpeg_ir::CadIr;

use super::nist_pmi_conformance::decode_specimen;
use crate::loss::StepLossCode;
use crate::test_support::assert_valid;
use crate::test_support::exchange::{decode_source, written_step};
use crate::StepSchema;

/// Each specimen, the number of cameras in it, and whether its validation
/// properties state another number of views.
const VIEWS: [(&str, usize, bool); 9] = [
    ("nist_ctc_01_asme1_ap242-e1.stp", 1, false),
    ("nist_ctc_02_asme1_ap242-e2.stp", 3, false),
    ("nist_ctc_03_asme1_ap242-e2.stp", 1, false),
    ("nist_ctc_04_asme1_ap242-e1.stp", 1, false),
    ("nist_ctc_05_asme1_ap242-e1.stp", 2, true),
    ("nist_ftc_06_asme1_ap242-e2.stp", 3, false),
    ("nist_ftc_07_asme1_ap242-e2.stp", 16, false),
    ("nist_ftc_10_asme1_ap242-e2.stp", 18, false),
    ("nist_ftc_09_asme1_rd.stp", 0, false),
];

fn views(ir: &CadIr) -> Vec<(Option<&str>, &View)> {
    let drawings = ir.model.drawings.iter();
    let views = drawings.filter_map(|drawing| match &drawing.definition {
        DrawingDefinition::View(view) => Some((drawing.name.as_deref(), &**view)),
        _ => None,
    });
    views.collect()
}

#[test]
fn each_camera_of_a_specimen_is_a_named_view() {
    for (name, number, differs) in VIEWS {
        let result = decode_specimen(name);
        let views = views(result.ir());
        assert_eq!(views.len(), number, "{name}");
        for (view_name, view) in views {
            assert!(view_name.is_some(), "{name}");
            assert!(view.axes().is_some(), "{name}: {view_name:?}");
        }
        let code = StepLossCode::ViewCountDiffers.kind();
        let mut losses = result.report().losses.iter();
        assert_eq!(losses.any(|loss| loss.code == code), differs, "{name}");
    }
}

#[test]
fn the_views_of_a_specimen_have_the_names_of_its_cameras() {
    let ir = decode_specimen("nist_ctc_02_asme1_ap242-e2.stp").ir();
    let mut names = views(ir)
        .into_iter()
        .filter_map(|(name, _)| name)
        .collect::<Vec<_>>();
    names.sort_unstable();
    assert_eq!(names, ["MBD_A", "MBD_B", "MBD_C"]);
}

#[test]
fn the_views_of_a_specimen_read_back() {
    const TOLERANCE: f64 = 1.0e-9;
    let source = decode_specimen("nist_ctc_02_asme1_ap242-e2.stp").ir();
    let (text, _) = written_step(source, StepSchema::Ap242Edition2);
    let back = decode_source(text);
    assert_valid(back.ir());
    let back = views(back.ir());
    let source = views(source);
    assert_eq!(back.len(), source.len());
    for (name, stated) in source {
        let found = back.iter().find(|(other, _)| *other == name);
        let (_, read) = found.unwrap_or_else(|| panic!("{name:?}"));
        let axes = stated.axes().into_iter().zip(read.axes());
        for (stated, read) in axes.flat_map(|(stated, read)| stated.into_iter().zip(read)) {
            assert!((stated - read).norm() < TOLERANCE, "{name:?}");
        }
        assert!(read.axes().is_some(), "{name:?}");
    }
}

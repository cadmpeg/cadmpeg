// SPDX-License-Identifier: Apache-2.0
//! A sweep along a path, from the bytes of a part to its design.

use super::{assert_valid, decode};
use crate::loss::CreoLossCode;
use crate::test_support::datum_steps::{curve_group, datum_row};
use crate::test_support::{allfeatur_row, build_prt, test_design as design};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::swept::{Sweep, SweepSection};
use cadmpeg_ir::design::options::{BodyForm, Boolean};
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_test_support::EditableDecodeResult;

/// A definition of `owner` with one line row for each start point, end point,
/// and entity number.
fn lines(owner: u8, rows: &[[u8; 3]]) -> Vec<u8> {
    let mut section = b"\xe0\x01feat_id\0".to_vec();
    section.push(owner);
    section.extend_from_slice(b"\xe0\x00ref_model_info\0\xe1segtab_ptr\0\xf8");
    section.push(u8::try_from(rows.len()).expect("fixture count fits u8"));
    section.extend_from_slice(b"\xf7\x01\xfb\xe2schema\xf2\xf7\x01\xe2");
    for [start, end, entity] in rows {
        section.extend([2, 0, 0, 0, *start, *end]);
        section.extend([0xf6, 0, 0xf6, 0xf6, 0xf6, *entity, 0xe2, 0xe3]);
    }
    section
}

/// A part whose feature 7 sweeps a triangle along the lines 5, 6 and 9 of
/// sketch feature 67. Its reference list also holds a reserved entry, two
/// datum planes, and an entry for each path curve. The entity table of feature 7 names the start cap 77 and
/// the end cap 78. `end` closes the entity of the third path curve.
fn part(form: u8, recipe: Option<&[u8]>, end: u8) -> Vec<u8> {
    let references = b"\xe3\x07\xf6\xf8\x07\xf7\x20\xfb\xe3\xf7\x21\
        \x05\x03\x43Path\0\x05\x05\x00\xf8\x03\x48\x47\x49\xf1\xf7\x20\xe3\
        \xf5\x90\x11\x62\x00\x00\xf5\x90\x11\xf5\x90\x11\x40\xf8\x01\xf5\x90\x11\xe3\
        \x0a\x05\x09Datum Plane id 9\0\x0a\x0a\x40\x0a\xe3\
        \x0c\x05\x0bDatum Plane id 11\0\x0c\x0c\x40\x0c\xe3\
        \x47\x3e\x43Path\0\x47\x47\x08\x47\xe3\
        \x48\x3e\x43Path\0\x48\x48\x08\x48\xe3\
        \x49\x3e\x43Path\0\x49\x49\x08\x49\xf2";
    let mut rows = datum_row(67, 949);
    rows.extend_from_slice(
        b"\xf8\x03\xf7\x51\xfb\xe3\
        \x47\x82\x15\x05\xf6\xe3\x48\x82\x15\x06\xf6\xe3\x49\x82\x15\x09",
    );
    rows.extend([end, 0xe3]);
    let mut sweep = vec![form];
    sweep.extend_from_slice(
        b"\xf8\x02\xf7\x1d\xfb\xe3\x4d\x80\xcc\x00\xe4\xe3\x4e\x80\xcb\x00\xe4\xe3",
    );
    rows.extend(allfeatur_row(7, [0xeb, 0x04], 917, &sweep));
    let mut status = b"Protrusion id 7\0".to_vec();
    if let Some(recipe) = recipe {
        status.extend_from_slice(b"\xf7\x01\x07\x83\x95\xf6\x01Sweep 1\0\xf6\x00");
        status.extend_from_slice(recipe);
        status.push(0);
    }
    let definitions = [
        b"feat_defs_949\0".to_vec(),
        lines(67, &[[1, 2, 5], [2, 3, 6], [3, 4, 9]]),
        b"feat_defs_917\0".to_vec(),
        lines(7, &[[1, 2, 5], [2, 3, 6], [3, 1, 8]]),
        b"feat_defs_918\0\xe0\x01feat_id\0\x07\xe0\x00ref_model_info\0\
            data(subft_crvedge_chn)\0"
            .to_vec(),
    ]
    .concat();
    build_prt(
        "c",
        &[
            ("MdlRefInfo", references.to_vec()),
            ("AllFeatur", rows),
            ("ActEntity", curve_group(67)),
            ("FeatDefs", definitions),
            ("MdlStatus", status),
        ],
    )
}

fn sweep(result: &EditableDecodeResult) -> &Sweep {
    let feature = design::feature(result.ir(), 7);
    let FeatureOperation::Sweep(sweep) = &feature.definition.operation else {
        panic!("a sweep: {feature:#?}");
    };
    sweep
}

/// How often each loss of a sweep is charged to feature 7: its assumed path,
/// constant section, form, and solid, and its unread path.
fn charged(result: &EditableDecodeResult) -> [usize; 5] {
    [
        CreoLossCode::FeatureSweepPathInferred,
        CreoLossCode::FeatureSweepSectionConstantAssumed,
        CreoLossCode::FeatureSweepFormAssumed,
        CreoLossCode::FeatureSweepSolidInferred,
        CreoLossCode::FeatureSweepPathUnresolved,
    ]
    .map(|code| {
        result
            .report()
            .losses
            .iter()
            .filter(|loss| {
                loss.code == code.kind() && loss.entity.as_deref() == Some("creo:model:feature#7")
            })
            .count()
    })
}

#[test]
fn a_sweep_names_its_section_and_the_curves_of_its_path() {
    let result = decode(part(4, Some(b"featvarswp"), 0xf6));
    let sweep = sweep(&result);
    let SweepSection::Profile(profile) = &sweep.section else {
        panic!("a profile: {:#?}", sweep.section);
    };
    let Picks::Named(profile) = &profile.picks else {
        panic!("a named section: {profile:#?}");
    };
    let [profile] = profile.as_slice() else {
        panic!("one section: {profile:#?}");
    };
    let owner = |target: &PickTarget| {
        result
            .ir()
            .design
            .sketches
            .iter()
            .find(|sketch| *target == PickTarget::Sketch(sketch.id.clone()))
            .map(|sketch| sketch.owner.as_str())
    };
    assert_eq!(owner(&profile.target), Some("creo:model:feature#7"));

    let Picks::Named(path) = &sweep.path.picks else {
        panic!("a named path: {:#?}", sweep.path);
    };
    let numbers = path
        .as_slice()
        .iter()
        .map(|pick| {
            let PickTarget::SketchEntity(curve) = &pick.target else {
                panic!("a path curve: {pick:#?}");
            };
            let entity = result
                .ir()
                .design
                .sketch_entities
                .iter()
                .find(|entity| entity.id == *curve)
                .expect("a stored path curve");
            assert_eq!(
                owner(&PickTarget::Sketch(entity.sketch.clone())),
                Some("creo:model:feature#67")
            );
            curve.as_str().rsplit(':').next().expect("a number")
        })
        .collect::<Vec<_>>();
    assert_eq!(numbers, ["5", "6", "9"]);
    assert_eq!(sweep.output.boolean, Some(Boolean::NewBody));
    assert_eq!(sweep.output.body, Some(BodyForm::Solid));
    assert_eq!(charged(&result), [1, 1, 0, 1, 0]);
    assert_valid(&result);
}

#[test]
fn a_sweep_with_an_unread_path_or_without_a_recipe_charges_what_it_assumes() {
    let unread = decode(part(4, Some(b"featvarswp"), 0x01));
    assert_eq!(sweep(&unread).path.picks, Picks::Unread);
    assert_eq!(charged(&unread), [0, 1, 0, 1, 1]);
    let form_only = decode(part(4, None, 0xf6));
    assert_eq!(charged(&form_only), [1, 1, 1, 1, 0]);
}

#[test]
fn another_form_or_recipe_is_no_sweep_along_a_path() {
    for (form, recipe) in [
        (4, Some(b"protblend".as_slice())),
        (4, Some(b"unknownrecipe".as_slice())),
        (8, Some(b"featvarswp".as_slice())),
    ] {
        let result = decode(part(form, recipe, 0xf6));
        let operation = &design::feature(result.ir(), 7).definition.operation;
        assert!(
            matches!(operation, FeatureOperation::Native { .. }),
            "{operation:#?}"
        );
        assert_eq!(charged(&result), [0; 5]);
    }
}

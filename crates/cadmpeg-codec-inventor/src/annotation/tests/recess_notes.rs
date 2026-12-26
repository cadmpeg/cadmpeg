// SPDX-License-Identifier: Apache-2.0
//! Hole notes that show the recess diameter of a counterbore or countersink.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::{Deviations, Tolerance as DimensionTolerance};
use cadmpeg_ir::pmi::{PmiQuantity, PmiValue};

use super::super::records::{value, Measure, Recess, RecessKind, Shown};
use super::{
    close, dimension_of, has_note, hole_fixture, length_option, losses, push_hole_note, run,
    structured_prefix, value_record, Fixture, InventorLossCode, HOLE_VALUE, NOMINAL_AT, OWNER_AT,
    PARAMETER, PLAIN_FLAGS, REFERENCE_AT, VALUE_AT,
};

const COUNTERSINK: u32 = 1;
const COUNTERBORE: u32 = 2;
const COUNTERBORE_TEXT: &str = "<CBORE>\\F2;n\\F1;<CBDIA> <DEPTH><CBDP>";
const COUNTERSINK_TEXT: &str = "<CSINK>\\F2;n\\F1;<CSDIA> X <CSANG>";
const DIAMETER_AT: u32 = 60;
const EXTENT_AT: u32 = 61;
const PARAMETERS: [u32; 4] = [REFERENCE_AT, DIAMETER_AT, EXTENT_AT, REFERENCE_AT];

fn recess_fixture(prefix: &[u8], text: &str) -> Fixture {
    let mut fixture = hole_fixture(PLAIN_FLAGS, text);
    let mut bytes = value_record(1, 0, 0, 0.0, 0.0);
    push_hole_note(&mut bytes, prefix, PARAMETERS, PLAIN_FLAGS, text);
    fixture
        .put(VALUE_AT, HOLE_VALUE, bytes)
        .put(DIAMETER_AT, PARAMETER, Vec::new())
        .put(EXTENT_AT, PARAMETER, Vec::new());
    fixture.parameters.insert(NOMINAL_AT, 1.0);
    fixture.parameters.insert(DIAMETER_AT, 2.0);
    fixture.parameters.insert(EXTENT_AT, 1.5);
    fixture
}

#[test]
fn a_recess_note_states_the_recess_diameter_and_its_own_tolerance() {
    let angle = PmiValue::new(1.5, PmiQuantity::Angle).expect("angle");
    for (kind, text, name, extent) in [
        (
            COUNTERBORE,
            COUNTERBORE_TEXT,
            cadmpeg_ir::codec_name!("inventor:counterbore_depth"),
            length_option(15.0),
        ),
        (
            COUNTERSINK,
            COUNTERSINK_TEXT,
            cadmpeg_ir::codec_name!("inventor:countersink_angle"),
            NativeOption::measured(angle),
        ),
    ] {
        let fixture = recess_fixture(&structured_prefix(kind, false), text);
        let (annotations, outcome) = run(&fixture, OWNER_AT);
        assert!(losses(&outcome).is_empty());
        let dimension = dimension_of(&annotations[0]);
        let nominal = dimension.literal_nominal().expect("nominal").value.get();
        assert!(close(nominal, 20.0));
        let Some(DimensionTolerance::Deviations(Deviations { lower, upper })) =
            dimension.tolerance.as_ref()
        else {
            panic!("equal bilateral tolerance");
        };
        assert!(close(lower.get(), -0.3) && close(upper.get(), 0.3));
        let options = &annotations[0].native_options;
        assert_eq!(options.get(&name), Some(&extent));
        assert_eq!(
            options.get(&cadmpeg_ir::codec_name!("inventor:hole_diameter")),
            Some(&length_option(10.0))
        );
    }
}

#[test]
fn a_recess_text_that_disagrees_with_the_hole_kind_stays_native() {
    for (prefix, text) in [
        (structured_prefix(COUNTERSINK, false), COUNTERBORE_TEXT),
        (structured_prefix(COUNTERBORE, false), COUNTERSINK_TEXT),
        (structured_prefix(0, false), COUNTERBORE_TEXT),
        (Vec::new(), COUNTERBORE_TEXT),
    ] {
        let (annotations, outcome) = run(&recess_fixture(&prefix, text), OWNER_AT);
        assert!(annotations.is_empty());
        assert!(has_note(&outcome, InventorLossCode::PmiRecordMalformed));
    }
}

#[test]
fn a_recess_note_without_its_diameter_leaves_with_that_parameter() {
    let mut fixture = recess_fixture(&structured_prefix(COUNTERBORE, false), COUNTERBORE_TEXT);
    fixture.parameters.remove(&DIAMETER_AT);
    let (annotations, outcome) = run(&fixture, OWNER_AT);
    assert!(annotations.is_empty());
    let needed: Vec<_> = outcome
        .needs_parameter
        .iter()
        .map(|need| need.parameter)
        .collect();
    assert_eq!(needed, [DIAMETER_AT]);
}

#[test]
fn the_version_28_prefix_stores_its_extension_before_the_hole_kind() {
    const STATE_HEADER_EXTENSION_AT: usize = 14;
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let shown = |extended| {
        let mut fixture =
            recess_fixture(&structured_prefix(COUNTERBORE, extended), COUNTERBORE_TEXT);
        let mut bytes = value_record(1, 0, 0, 0.0, 0.0);
        bytes.splice(STATE_HEADER_EXTENSION_AT..STATE_HEADER_EXTENSION_AT, [0; 4]);
        push_hole_note(
            &mut bytes,
            &structured_prefix(COUNTERBORE, extended),
            PARAMETERS,
            PLAIN_FLAGS,
            COUNTERBORE_TEXT,
        );
        fixture.put(VALUE_AT, HOLE_VALUE, Vec::new());
        let mut segment = fixture.segment();
        segment.version = 28;
        value(
            &ctx,
            &segment,
            View::over_retained(&bytes),
            Measure::HoleNote,
        )
        .map(|value| value.shown)
    };
    assert_eq!(
        shown(true).expect("version-28 recess note"),
        Shown::Recess(Recess {
            kind: RecessKind::Counterbore,
            diameter: DIAMETER_AT,
            extent: EXTENT_AT,
        })
    );
    assert!(matches!(shown(false), Err(CodecError::Malformed(_))));
}

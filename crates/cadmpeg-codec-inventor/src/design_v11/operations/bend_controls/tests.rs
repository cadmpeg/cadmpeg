// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::test_support::sheet_metal::Fixture;
use cadmpeg_ir::design::ops::sheet_metal::{
    AttachedRelief, AttachedReliefForm, SheetMetal, TransitionForm,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};
use cadmpeg_ir::scalar::{Length, NonNegativeLength, PositiveLength};
use cadmpeg_test_support::ids::mint;

fn id(index: u32) -> ParameterId {
    ParameterId::mint(format!("inventor:design:parameter#{index}")).expect("parameter")
}

fn bend() -> FeatureOperation {
    let positive = |value| Dimension::Literal(PositiveLength::new(value).expect("length"));
    let nonnegative = |value| Dimension::Literal(NonNegativeLength::new(value).expect("length"));
    let option =
        |value| NativeOption::Length(Dimension::Literal(Length::new(value).expect("length")));
    FeatureOperation::SheetMetal(Box::new(SheetMetal {
        kind: SheetMetalKind::AttachedBend {
            plate: mint::<cadmpeg_ir::design::ids::FeatureId>("inventor:design:feature#plate"),
            attachment: Selection {
                at: Anchor::Input,
                picks: Picks::Unread,
                native: None,
            },
            inside_radius: positive(11.0),
            relief: AttachedRelief {
                form: AttachedReliefForm::StyleDefault,
                width: positive(13.0),
                depth: positive(17.0),
                minimum_remnant: nonnegative(0.0),
                seam_gap: nonnegative(19.0),
            },
            transition_form: TransitionForm::StyleDefault,
            transition_radius: nonnegative(23.0),
        },
        allowance: None,
        native_options: NativeOptions::from([
            (
                cadmpeg_ir::codec_name!("inventor:relief_width"),
                option(13.0),
            ),
            (
                cadmpeg_ir::codec_name!("inventor:transition_radius"),
                option(23.0),
            ),
        ]),
        source_settings: NativeOptions::new(),
    }))
}

fn bound(fixture: &Fixture, parameter: impl Fn(u32) -> Option<ParameterId>) -> Box<SheetMetal> {
    let mut operation = bend();
    bind(
        &mut operation,
        &fixture.bend,
        |reference| fixture.property(reference),
        |reference| parameter(reference.index()),
    );
    let FeatureOperation::SheetMetal(sheet) = operation else {
        panic!("sheet metal");
    };
    sheet
}

#[test]
fn relief_and_transition_lengths_bind_the_parameters_their_records_name() {
    let sheet = bound(&Fixture::new(), |index| Some(id(index)));
    let SheetMetalKind::AttachedBend {
        relief,
        transition_radius,
        ..
    } = &sheet.kind
    else {
        panic!("attached bend");
    };
    assert_eq!(relief.width, Dimension::Parameter(id(26)));
    assert_eq!(relief.depth, Dimension::Parameter(id(27)));
    assert_eq!(relief.minimum_remnant, Dimension::Parameter(id(28)));
    assert_eq!(relief.seam_gap, Dimension::Parameter(id(30)));
    assert_eq!(*transition_radius, Dimension::Parameter(id(36)));
    assert_eq!(
        sheet.native_options,
        NativeOptions::from([
            (
                cadmpeg_ir::codec_name!("inventor:relief_width"),
                NativeOption::Length(Dimension::Parameter(id(26))),
            ),
            (
                cadmpeg_ir::codec_name!("inventor:transition_radius"),
                NativeOption::Length(Dimension::Parameter(id(36))),
            ),
        ])
    );
}

#[test]
fn a_length_without_a_parameter_keeps_its_value() {
    let sheet = bound(&Fixture::new(), |index| (index == 27).then(|| id(index)));
    let SheetMetalKind::AttachedBend {
        relief,
        transition_radius,
        ..
    } = &sheet.kind
    else {
        panic!("attached bend");
    };
    assert_eq!(relief.depth, Dimension::Parameter(id(27)));
    assert_eq!(
        relief.width,
        Dimension::Literal(PositiveLength::new(13.0).expect("length"))
    );
    assert_eq!(
        *transition_radius,
        Dimension::Literal(NonNegativeLength::new(23.0).expect("length"))
    );
}

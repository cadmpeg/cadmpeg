// SPDX-License-Identifier: Apache-2.0
//! The form of a hem whose form word names none.

use super::*;

const ROLLED: DesignHemParameterOwners = DesignHemParameterOwners {
    angle: Some(30),
    gap: None,
    length: None,
    radius: Some(40),
    setback: None,
};
const TEARDROP: DesignHemParameterOwners = DesignHemParameterOwners {
    radius: Some(40),
    ..GAP_LENGTH
};

fn rolled_and_teardrop() -> [(DesignHemParameterOwners, HemForm); 2] {
    [
        (
            ROLLED,
            HemForm::Rolled {
                radius: length_mm(1.0),
                angle: mm(1.5, Angle::new),
            },
        ),
        (
            TEARDROP,
            HemForm::Teardrop {
                radius: length_mm(1.0),
                length: length_mm(2.0),
                gap: length_mm(1.0),
            },
        ),
    ]
}

#[test]
fn a_rolled_or_teardrop_hem_keeps_its_form_where_its_bends_look_open_or_flat() {
    for (owners, expected) in rolled_and_teardrop() {
        for shown in [DesignHemGapForm::Open, DesignHemGapForm::Flat] {
            let stated = hem_of(DesignHemForm::Unstated, owners, Some(shown));
            assert_eq!(*hem_form(&stated), expected);
            assert!(stated.complete() && stated.marks.is_empty());
            assert!(stated.noted(F3dLossCode::HemFormAssumed));
        }
    }
}

#[test]
fn an_earlier_hem_whose_word_names_no_form_of_its_owners_takes_the_form_they_give() {
    let open = HemForm::Open {
        length: length_mm(2.0),
        length_basis: Some(HemLengthBasis::OuterApex),
        gap: length_mm(1.0),
    };
    let [rolled, teardrop] = rolled_and_teardrop().map(|(owners, form)| (owners, None, form));
    let gap_length = (GAP_LENGTH, Some(DesignHemGapForm::Open), open);
    for ((owners, shown, expected), frame) in [
        (rolled, DesignHemFrame::Earlier),
        (teardrop, DesignHemFrame::Earlier),
        (gap_length, DesignHemFrame::Fixed),
    ] {
        let mut document = hem_document(DesignHemForm::Unknown(5), owners, shown);
        let scope = &mut document.records.design_parameter_scopes[0];
        let DesignScopePayloadMut::Hem(Some(hem)) = scope.payload_mut() else {
            panic!("expected a hem scope")
        };
        hem.frame = frame;
        let stated = document.stated();
        assert_eq!(*hem_form(&stated), expected);
        assert!(stated.noted(F3dLossCode::HemFormAssumed));
        assert!(stated.noted(F3dLossCode::HemEarlierFrameAssumed));
        assert_eq!(
            sheet(&stated).native_options[&cadmpeg_ir::codec_name!("f3d:hem_form")],
            NativeOption::Integer(Dimension::Literal(5))
        );
    }
}

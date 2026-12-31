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

#[test]
fn a_hem_states_the_set_of_its_group_only_where_the_state_holds_it() {
    let interior = FinitePoint3::new(Point3::new(7.0, 0.0, 0.0)).unwrap();
    for (held, complete) in [(vec![7, 8], true), (vec![7], false)] {
        let mut document = hem_document(DesignHemForm::Flat, GAP_LENGTH, None);
        document.records.design_parameter_scopes[0].input_states = vec![state(
            4,
            held.into_iter()
                .map(|slot| edge_at(slot, interior))
                .collect(),
        )];
        document.records.design_construction_operand_groups[0].selected =
            Some(DesignGroupSelection {
                entity: DesignGroupEntity::Edge,
                state_id: 4,
                member_slots: vec![Some(7)],
                slots: vec![7, 8],
                inferred: false,
                member_evidence: Vec::new(),
            });
        let stated = document.stated();
        let SheetMetalKind::Hem(hem) = &sheet(&stated).kind else {
            panic!("expected a hem")
        };
        let Picks::Rule { resolved, .. } = &hem.edges.picks else {
            panic!("expected the rule of the group")
        };
        assert_eq!(
            resolved.as_ref().map(|set| set.as_slice().len()),
            complete.then_some(2)
        );
    }
}

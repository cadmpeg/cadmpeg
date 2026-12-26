// SPDX-License-Identifier: Apache-2.0
//! The operands of a rip and of a corner closure that have no typed form.

use super::*;
use cadmpeg_f3d_native::records::feature::sheet_metal::seam::{
    DesignCornerClosureOperation, DesignRipCut, DesignRipOperation, DesignRipPoint,
};
use cadmpeg_ir::design::construction::{Relation, ScalarDimension};
use cadmpeg_ir::design::ops::sheet_metal::{CornerSeamForm, KerfSide, Rip, RipPath, RipWidth};

fn located(value: u32) -> Located<u32> {
    Located { value, offset: 0 }
}

#[test]
fn an_offset_point_of_a_rip_charges_the_end_that_its_offset_runs_from() {
    let point = |record: u32, offset_owner: Option<u32>| DesignRipPoint {
        record: located(record),
        selection: record + 1,
        position: Located {
            value: [0.0, 3.5, 0.2].map(real),
            offset: 0,
        },
        offset_owner: offset_owner.map(located),
    };
    let end = "the end of the edge";
    for (owner, offset) in [(Some(130), true), (None, false)] {
        let stated = Document::new([scope(DesignScopePayload::Rip(Some(DesignRipOperation {
            face_group: located(100),
            body_group: located(110),
            cut: Some(DesignRipCut {
                gap_owner: located(120),
                points: [point(140, owner), point(150, None)],
            }),
        })))])
        .groups([
            group(0, 100, &[101], EDGES),
            group(1, 110, &[111], DesignOperandRole::BODIES_A),
        ])
        .owners([(120, 0.1), (130, 0.5)])
        .stated();
        let SheetMetalKind::Rip(Rip::Along {
            path: RipPath::Line { from, .. },
            width: RipWidth::Gap { gap, side },
        }) = &sheet(&stated).kind
        else {
            panic!("expected a rip along a line")
        };
        assert_eq!(*gap, length_mm(1.0));
        assert_eq!(*side, Some(KerfSide::Centered));
        let [input] = from.inputs.as_slice() else {
            panic!("expected one input")
        };
        let relation = input.role.as_ref().map(|role| role.relation.clone());
        let expected = if offset {
            Relation::AtParameter
        } else {
            Relation::Coincident
        };
        assert_eq!(relation, Some(expected));
        let value = mm(5.0, Length::new).map(ScalarDimension::Length);
        assert_eq!(input.value, value.filter(|_| offset));
        assert_eq!(stated.lost(end), offset);
    }
}

#[test]
fn a_corner_closure_charges_an_alignment_that_is_not_the_default() {
    for (alignment, controls, charged) in [
        (0, [true, false], false),
        (1, [true, false], true),
        (0, [false, false], true),
        (0, [true, true], true),
    ] {
        let stated = ruled(
            Document::new([scope(DesignScopePayload::CornerClosure(Some(
                DesignCornerClosureOperation {
                    alignment,
                    bend_transition: 0,
                    closure_type: 1,
                    settings: located(SETTINGS),
                    controls,
                    gap_owner: None,
                    dominant_group: located(100),
                    submissive_group: located(110),
                    relief: None,
                },
            )))])
            .groups([group(0, 100, &[101], EDGES), group(1, 110, &[111], EDGES)]),
        )
        .stated();
        let SheetMetalKind::CornerSeam {
            corners,
            seam,
            relief,
            rule,
        } = &sheet(&stated).kind
        else {
            panic!("expected a corner seam")
        };
        let [[dominant, submissive]] = corners.as_slice() else {
            panic!("expected one corner")
        };
        assert_eq!((names(dominant), names(submissive)), (vec![101], vec![111]));
        assert!(matches!(seam, CornerSeamForm::Native(_)));
        assert!(relief.is_none());
        assert_eq!(*rule, Some(rule_id()));
        assert_eq!(stated.lost("the alignment of the walls"), charged);
    }
}

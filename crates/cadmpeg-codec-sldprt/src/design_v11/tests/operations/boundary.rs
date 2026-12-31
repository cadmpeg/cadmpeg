//! The sections of boundary features.

use cadmpeg_ir::design::feature::FeatureOperation as Operation;
use cadmpeg_ir::design::ops::swept::{Loft, Section, SectionForm};
use cadmpeg_ir::design::options::{BodyForm, SectionCondition, Support};
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::UnitVector3;

use super::super::{objects, part_with_history, timeline_feature, typed_timeline_with};
use crate::carchive::boundary::{BoundarySection, ContactDirection};
use crate::carchive::reader::WalkedEntity;
use crate::carchive::surface_words::WalkedSurfaces;
use crate::loss::SldprtLossCode;
use crate::resolved_features::profiles::ExactProfiles;
use crate::test_support::carchive::walk_of;

/// The faces of the sheet of the feature `feature`, by the number `local`.
fn face(feature: u32, local: u32) -> Vec<u32> {
    vec![74, feature, 1, 0, local]
}

/// A condition word that stands for a contact of a form that is not known.
const UNKNOWN: u32 = 9;

/// The boundary surface whose sections have the leads and the condition words `sections`, and
/// whether its sections are unread.
fn boundary(sections: &[(u16, u32)]) -> (Loft, bool) {
    directed(sections, None)
}

/// `boundary`, whose sections with the condition word `2` hold the direction `direction`.
fn directed(sections: &[(u16, u32)], direction: Option<&ContactDirection>) -> (Loft, bool) {
    let (loft, notes) = noted(sections, direction);
    let unread = has_unread(&notes, "the sections of a loft");
    (loft, unread)
}

fn has_unread(notes: &[LossNote], clause: &str) -> bool {
    let unread = SldprtLossCode::DesignOperandUnread.kind();
    let mut notes = notes.iter();
    notes.any(|note| note.code == unread && note.message.contains(clause))
}

/// `directed`, with the losses of the operations.
fn noted(sections: &[(u16, u32)], direction: Option<&ContactDirection>) -> (Loft, Vec<LossNote>) {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Sheet1" id="7"/><Feature Name="Boundary1" Type="Boundary-Surface" id="9"/></Keywords>"#,
        &[
            ("moExtruRefSurface_c", "Sheet1", 7),
            ("moNetBlend_c", "Boundary1", 9),
        ],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let lane = &native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Boundary1");
    let at = usize::try_from(name.unwrap().offset).unwrap();
    let sections = sections.iter().zip(1_u32..);
    let sections = sections.map(|((lead, condition), local)| BoundarySection {
        at: at + usize::try_from(local).unwrap(),
        lead: *lead,
        curve: Some(WalkedEntity::Edge(vec![face(7, local), face(7, 0)])),
        faces: (*condition == 2)
            .then(|| Some(WalkedEntity::Face(face(7, local))))
            .into_iter()
            .collect(),
        direction: direction.filter(|_| *condition == 2).cloned(),
        condition: Some(*condition).filter(|condition| *condition != UNKNOWN),
    });
    let surfaces = WalkedSurfaces {
        sections: sections.collect(),
        ..WalkedSurfaces::default()
    };
    let mut exact = ExactProfiles::default();
    walk_of(&mut exact, &lane.id).surfaces = surfaces;
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
    let feature = timeline_feature(&timeline, "Boundary1");
    let Operation::Loft(loft) = &feature.definition.operation else {
        panic!("expected a loft")
    };
    ((**loft).clone(), typed.operations.clone())
}

fn is_named(section: &Section) -> bool {
    matches!(&section.form, SectionForm::Profile(profile) if matches!(profile.picks, Picks::Named(_)))
}

#[test]
fn a_boundary_feature_has_the_sections_of_each_direction() {
    let (loft, unread) = boundary(&[(2, u32::MAX), (0, 2), (2, u32::MAX), (0, u32::MAX)]);
    assert_eq!((loft.sections.len(), loft.cross.len()), (2, 2));
    assert!(loft.sections.iter().chain(&loft.cross).all(is_named));
    assert!(loft.guides.is_empty());
    assert!(matches!(
        &loft.sections[0].condition,
        Some(SectionCondition::Free { support: None })
    ));
    assert!(matches!(
        &loft.sections[1].condition,
        Some(SectionCondition::Tangent {
            support: Some(Support::Faces(_)),
            weight: None,
            flip: None
        })
    ));
    assert_eq!(loft.output.body, Some(BodyForm::Sheet));
    assert!(!unread);
}

#[test]
fn a_boundary_feature_whose_counts_miss_a_section_has_no_section() {
    for sections in [
        &[(2, u32::MAX), (0, u32::MAX), (2, u32::MAX)][..],
        &[(3, u32::MAX), (0, u32::MAX)],
        &[(1, u32::MAX), (1, u32::MAX)],
    ] {
        let (loft, unread) = boundary(sections);
        assert!(!loft.sections.iter().any(is_named));
        assert!(loft.cross.is_empty());
        assert!(unread);
    }
}

#[test]
fn a_contact_of_an_unknown_form_is_unread() {
    let clause = "how a boundary feature meets a section";
    let (loft, notes) = noted(&[(2, u32::MAX), (0, UNKNOWN)], None);
    assert!(loft.sections[1].condition.is_none());
    assert!(has_unread(&notes, clause));
    let (_, notes) = noted(&[(2, u32::MAX), (0, 2)], None);
    assert!(!has_unread(&notes, clause));
}

#[test]
fn the_order_of_more_than_two_boundary_sections_is_assumed() {
    let assumed = |sections: &[(u16, u32)]| {
        let (_, notes) = noted(sections, None);
        let code = SldprtLossCode::FeatureLoftSectionOrderAssumed.kind();
        notes.iter().filter(|note| note.code == code).count() > 0
    };
    let free = u32::MAX;
    assert!(assumed(&[(3, free), (0, free), (0, free)]));
    assert!(assumed(&[(3, free), (0, free), (0, free), (1, free)]));
    assert!(assumed(&[
        (2, free),
        (0, free),
        (3, free),
        (0, free),
        (0, free)
    ]));
    assert!(!assumed(&[(2, free), (0, free), (2, free), (0, free)]));
}

#[test]
fn one_curve_in_the_second_direction_is_a_guide() {
    let (loft, unread) = boundary(&[(2, u32::MAX), (0, u32::MAX), (1, 2)]);
    assert!(!unread);
    assert_eq!((loft.sections.len(), loft.cross.len()), (2, 0));
    let [guide] = &loft.guides[..] else {
        panic!("one guide")
    };
    assert!(matches!(guide.path.picks, Picks::Named(_)));
    assert!(matches!(
        guide.tangency,
        Some(SectionCondition::Tangent { .. })
    ));
}

#[test]
fn a_surface_leaves_a_section_along_the_direction_of_its_contact() {
    let condition = |direction| {
        let (loft, _) = directed(&[(2, u32::MAX), (0, 2)], Some(&direction));
        match &loft.sections[1].condition {
            Some(SectionCondition::Direction { direction, .. }) => direction.clone(),
            other => panic!("a direction, not {other:?}"),
        }
    };
    let vector = condition(ContactDirection::Vector([-1.0, 0.0, 0.0]));
    assert!(vector.inputs.is_empty());
    let left = UnitVector3::new(Vector3::new(-1.0, 0.0, 0.0));
    assert_eq!(vector.resolved, left);
    // The normal of a planar face.
    let face = WalkedEntity::Face(face(7, 1));
    let normal = condition(ContactDirection::Reference(Some(face)));
    assert_eq!((normal.inputs.len(), normal.resolved), (1, None));
}

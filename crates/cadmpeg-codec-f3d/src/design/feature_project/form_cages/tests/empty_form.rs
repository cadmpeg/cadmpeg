use super::*;

const BODY_TYPE: &str = "FA1F0081-C9A1-4E14-8F25-D12DD868ED90";
const SERIALIZER_TYPE: &str = "830A2A2B-0AA9-4D6A-ACA1-F7A2B2A06571";
const SURFACE_TYPE: &str = "22709494-9149-4A70-A829-7D748A7B5DB1";
const SELECTION_TYPE: &str = "E079B079-016A-43C2-ACC7-9627B32A8960";
const CONTAINER_TYPE: &str = "CD57BC48-50EC-47DC-975A-FB6DEA72F4DA";
const SCENE_TYPE: &str = "702b9cd2-537c-429e-8cc4-22beeeb98c37";
const THIRD_CAGE_UUID: &str = "33333333-3333-4333-8333-333333333333";

/// Form 220 with tracking group 226 beside Form 201, whose body records 300
/// and 500 own the cages of the two archive entries.
struct EmptyForm {
    tracking: Vec<u8>,
    extra: Vec<Vec<u8>>,
    second_run: Option<[u32; 4]>,
    tracking_version: u32,
    bodies: Vec<u32>,
    serializers: Vec<u32>,
    selection_groups: Vec<u32>,
    references: Vec<u32>,
    entries: Vec<&'static str>,
    ordinary: Option<FormMembership>,
}

impl Default for EmptyForm {
    fn default() -> Self {
        Self {
            tracking: form_selection_group_frame(226, 220, 0),
            extra: Vec::new(),
            second_run: None,
            tracking_version: 0,
            bodies: vec![500, 300],
            serializers: vec![299, 499],
            selection_groups: vec![226],
            references: vec![226],
            entries: vec![FIRST_CAGE_UUID, SECOND_CAGE_UUID],
            ordinary: None,
        }
    }
}

impl EmptyForm {
    fn read(&self) -> (FormConstruction, Vec<cadmpeg_ir::report::loss::LossNote>) {
        let mut frames = vec![
            form_selection_group_frame(207, 201, 1),
            form_serializer_frame(299, 296, FIRST_CAGE_UUID),
            form_body_frame(300, 7, [201, 22, 296, 301], None),
            form_serializer_frame(499, 496, SECOND_CAGE_UUID),
            form_body_frame(500, 23, [201, 22, 496, 501], self.second_run),
            self.tracking.clone(),
        ];
        frames.extend(self.extra.iter().cloned());
        let bytes = frames.concat();
        let meta = form_meta(&[
            (BODY_TYPE, 11, self.bodies.as_slice()),
            (SERIALIZER_TYPE, 0, self.serializers.as_slice()),
            (SURFACE_TYPE, 0, &[296, 496][..]),
            (SELECTION_TYPE, 0, &[207][..]),
            (
                SELECTION_TYPE,
                self.tracking_version,
                self.selection_groups.as_slice(),
            ),
            (CONTAINER_TYPE, 4, &[22][..]),
            (SCENE_TYPE, 1, &[301, 501][..]),
        ]);
        body_construction_in(
            &bytes,
            &meta,
            &form_scope(220, self.references.clone()),
            &[],
            &self.entries,
            self.ordinary.clone(),
        )
    }
}

fn assumed(losses: &[cadmpeg_ir::report::loss::LossNote]) -> usize {
    losses
        .iter()
        .filter(|loss| {
            loss.code == crate::loss::F3dLossCode::FeatureFormEmptyMembershipAssumed.kind()
        })
        .count()
}

/// A Form that no body record names, whose one tracking selection names it
/// and declares zero members, beside a Form that owns every archive cage,
/// owns no cage and charges `feature.form-empty-membership-assumed`
/// (f3d.md §1.1.1).
#[test]
fn a_form_that_no_body_names_and_that_tracks_nothing_owns_no_cage() {
    let (construction, losses) = EmptyForm::default().read();
    assert!(construction.membership_is_complete());
    assert!(matches!(
        construction.membership(),
        FormMembership::Complete {
            members,
            order: FormKnownOrder::Source,
            certainty: FormKnownOrder::Source,
        } if members.is_empty()
    ));
    assert_eq!(assumed(&losses), 1);
}

/// Each condition of the empty-Form reading, when it fails, keeps the open
/// membership and charges no assumed-empty note.
#[test]
fn a_form_that_fails_any_empty_form_condition_keeps_an_open_membership() {
    let base = EmptyForm::default;
    let cases = [
        (
            "tracking selection declares a member",
            EmptyForm {
                tracking: form_selection_group_frame(226, 220, 1),
                ..base()
            },
        ),
        (
            "tracking selection names another owner",
            EmptyForm {
                tracking: form_selection_group_frame(226, 201, 0),
                ..base()
            },
        ),
        (
            "tracking selection of version 1",
            EmptyForm {
                tracking_version: 1,
                ..base()
            },
        ),
        (
            "no Form selection group",
            EmptyForm {
                references: vec![224],
                ..base()
            },
        ),
        (
            "a second Form selection group that is not read",
            EmptyForm {
                extra: vec![indexed_frame(b"429", 227, 5)],
                selection_groups: vec![226, 227],
                references: vec![226, 227],
                ..base()
            },
        ),
        (
            "an archive cage that no body record owns",
            EmptyForm {
                entries: vec![FIRST_CAGE_UUID, SECOND_CAGE_UUID, THIRD_CAGE_UUID],
                ..base()
            },
        ),
        (
            "a body record with two reference runs",
            EmptyForm {
                second_run: Some([201, 22, 497, 501]),
                ..base()
            },
        ),
        (
            "a body record with no reference run",
            EmptyForm {
                bodies: vec![500, 300, 700],
                ..base()
            },
        ),
        (
            "an unbound serializer record",
            EmptyForm {
                extra: vec![form_serializer_frame(599, 596, THIRD_CAGE_UUID)],
                serializers: vec![299, 499, 599],
                ..base()
            },
        ),
        (
            "an ordinary cage-list membership",
            EmptyForm {
                ordinary: Some(FormConstruction::default().membership().clone()),
                ..base()
            },
        ),
    ];
    for (case, form) in cases {
        let (construction, losses) = form.read();
        assert!(!construction.membership_is_complete(), "{case}");
        assert_eq!(assumed(&losses), 0, "{case}");
    }
}

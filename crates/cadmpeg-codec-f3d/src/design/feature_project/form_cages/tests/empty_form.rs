use super::*;

const BODY_TYPE: &str = "FA1F0081-C9A1-4E14-8F25-D12DD868ED90";
const SERIALIZER_TYPE: &str = "830A2A2B-0AA9-4D6A-ACA1-F7A2B2A06571";
const SURFACE_TYPE: &str = "22709494-9149-4A70-A829-7D748A7B5DB1";
const SELECTION_TYPE: &str = "E079B079-016A-43C2-ACC7-9627B32A8960";
const CONTAINER_TYPE: &str = "CD57BC48-50EC-47DC-975A-FB6DEA72F4DA";
const SCENE_TYPE: &str = "702b9cd2-537c-429e-8cc4-22beeeb98c37";
const RESULT_OWNER_TYPE: &str = "493A89BA-E146-498D-9033-2783FE727AF4";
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
    surfaces: Vec<u32>,
    extra_types: Vec<(&'static str, u32, Vec<u32>)>,
    second_body: Option<Vec<u8>>,
    first_serializer: Option<Vec<u8>>,
    wide_serializer: Option<u64>,
    form_scopes: Vec<crate::records::feature::scope::DesignParameterScope>,
    result_owner_versions: Vec<u32>,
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
            references: vec![230, 226],
            entries: vec![FIRST_CAGE_UUID, SECOND_CAGE_UUID],
            ordinary: None,
            surfaces: vec![296, 496],
            extra_types: Vec::new(),
            second_body: None,
            first_serializer: None,
            wide_serializer: None,
            form_scopes: vec![form_scope(201, vec![207])],
            result_owner_versions: vec![2],
        }
    }
}

impl EmptyForm {
    fn read(&self) -> (FormConstruction, Vec<cadmpeg_ir::report::loss::LossNote>) {
        let mut frames = vec![
            form_selection_group_frame(207, 201, 1),
            self.first_serializer
                .clone()
                .unwrap_or_else(|| form_serializer_frame(299, 296, FIRST_CAGE_UUID)),
            form_body_frame(300, 7, [201, 22, 296, 301], None),
            form_serializer_frame(499, 496, SECOND_CAGE_UUID),
            self.second_body
                .clone()
                .unwrap_or_else(|| form_body_frame(500, 23, [201, 22, 496, 501], self.second_run)),
            self.tracking.clone(),
        ];
        frames.extend(self.extra.iter().cloned());
        let bytes = frames.concat();
        let mut types = vec![
            (BODY_TYPE, 11, self.bodies.as_slice()),
            (SERIALIZER_TYPE, 0, self.serializers.as_slice()),
            (SURFACE_TYPE, 0, self.surfaces.as_slice()),
            (SELECTION_TYPE, 0, &[207][..]),
            (
                SELECTION_TYPE,
                self.tracking_version,
                self.selection_groups.as_slice(),
            ),
            (CONTAINER_TYPE, 4, &[22][..]),
            (SCENE_TYPE, 1, &[301, 501][..]),
        ];
        types.extend(
            self.result_owner_versions
                .iter()
                .map(|version| (RESULT_OWNER_TYPE, *version, &[230][..])),
        );
        types.extend(
            self.extra_types
                .iter()
                .map(|(guid, version, entities)| (*guid, *version, entities.as_slice())),
        );
        let mut meta = form_meta(&types);
        if let Some(entity) = self.wide_serializer {
            let mut row = meta.types[1].clone();
            row.entities = crate::records::identity::ReferenceRun::unlocated(vec![entity]);
            meta.types.push(row);
        }
        body_construction_in(
            &bytes,
            &meta,
            &form_scope(220, self.references.clone()),
            &[],
            &self.entries,
            self.ordinary.as_ref(),
            &self.form_scopes,
        )
    }
}

/// A version-0 tracking selection of `group` with owner `owner`, member count
/// `0`, and a frame of `length` bytes.
fn tracking_frame_of_length(group: u32, owner: u32, length: usize) -> Vec<u8> {
    let mut frame = indexed_frame(b"429", group, length);
    frame[21] = 1;
    frame[22..30].copy_from_slice(&u64::from(owner).to_le_bytes());
    frame.extend_from_slice(&indexed_frame(b"264", group, 30));
    frame
}

/// A serializer record whose surface reference is null, closed by a frame of
/// record 598.
fn null_surface_serializer_frame(serializer: u32, uuid: &str) -> Vec<u8> {
    let mut frame = indexed_frame(b"377", serializer, 21);
    push_lp_utf16(&mut frame, &format!("TSpline.{uuid}.tsm"));
    frame.push(0);
    frame.extend_from_slice(&indexed_frame(b"258", 598, 15));
    frame
}

/// Registered serializer record 599 that names `surface` and the archive
/// entry of `uuid`, closed by a frame of record 598.
fn second_claimant_serializer_frame(surface: u32, uuid: &str) -> Vec<u8> {
    let mut frame = form_serializer_frame(599, surface, uuid);
    frame.extend_from_slice(&indexed_frame(b"258", 598, 15));
    frame
}

/// Cage list 2196 of Form 201 with cage object 8300 under the slot marker
/// `slot`, whose class-457 surface record 8303 stores `owner` under the marker
/// `owner_marker` and surface 8304.
fn foreign_cage_list_frames(owner: u32, slot: u8, owner_marker: u8) -> Vec<u8> {
    let mut list = indexed_frame(b"415", 2196, 99);
    list[21] = 1;
    list[22..30].copy_from_slice(&201u64.to_le_bytes());
    list[32..36].copy_from_slice(&1u32.to_le_bytes());
    list[36] = slot;
    list[37..45].copy_from_slice(&8300u64.to_le_bytes());
    list[47..99].fill(0xa5);
    let mut object = indexed_frame(b"301", 8300, 200);
    object[189] = 1;
    object[190..198].copy_from_slice(&8301u64.to_le_bytes());
    let mut first_wrapper = indexed_frame(b"373", 8301, 33);
    first_wrapper[21] = 1;
    first_wrapper[22..30].copy_from_slice(&8302u64.to_le_bytes());
    let mut second_wrapper = indexed_frame(b"362", 8302, 29);
    second_wrapper[21..29].copy_from_slice(&8303u64.to_le_bytes());
    let mut carrier = indexed_frame(b"457", 8303, 665);
    carrier[317] = owner_marker;
    carrier[318..326].copy_from_slice(&u64::from(owner).to_le_bytes());
    carrier[339] = 1;
    carrier[340..348].copy_from_slice(&8304u64.to_le_bytes());
    [
        list,
        indexed_frame(b"258", 2196, 15),
        object,
        first_wrapper,
        second_wrapper,
        carrier,
        indexed_frame(b"264", 8303, 15),
    ]
    .concat()
}

/// Body record 500 whose only reference run stores a null owner reference.
fn null_owner_body_frame() -> Vec<u8> {
    let mut frame = indexed_frame(b"274", 500, 11);
    frame.extend(std::iter::repeat_n(0xa5, 23));
    push_material_envelope(&mut frame, "PrismMaterial-018");
    frame.push(0);
    for reference in [22, 496, 501] {
        push_marked(&mut frame, reference);
    }
    push_material_envelope(&mut frame, "PrismMaterial-018_physmat_aspects:Prism-256");
    frame.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0x80, 0x3f]);
    frame.extend_from_slice(&indexed_frame(b"258", 500, 30));
    frame
}

/// Body record 500 of Form 201 whose cage surface reference to 496 stores the
/// inline type `guid`.
fn inline_surface_body_frame(guid: &str) -> Vec<u8> {
    let mut frame = indexed_frame(b"274", 500, 11);
    frame.extend(std::iter::repeat_n(0xa5, 23));
    push_material_envelope(&mut frame, "PrismMaterial-018");
    for reference in [201, 22] {
        push_marked(&mut frame, reference);
    }
    frame.push(1);
    frame.extend_from_slice(&496u64.to_le_bytes());
    frame.extend_from_slice(&u32::try_from(guid.len()).unwrap().to_le_bytes());
    frame.extend_from_slice(guid.as_bytes());
    frame.extend_from_slice(&[0, 0]);
    push_marked(&mut frame, 501);
    push_material_envelope(&mut frame, "PrismMaterial-018_physmat_aspects:Prism-256");
    frame.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0x80, 0x3f]);
    frame.extend_from_slice(&indexed_frame(b"258", 500, 30));
    frame
}

/// Body record 500 of Form 201 whose owner reference stores the inline type
/// `guid`.
fn inline_owner_body_frame(guid: &str) -> Vec<u8> {
    let mut frame = indexed_frame(b"274", 500, 11);
    frame.extend(std::iter::repeat_n(0xa5, 23));
    push_material_envelope(&mut frame, "PrismMaterial-018");
    frame.push(1);
    frame.extend_from_slice(&201u64.to_le_bytes());
    frame.extend_from_slice(&u32::try_from(guid.len()).unwrap().to_le_bytes());
    frame.extend_from_slice(guid.as_bytes());
    frame.extend_from_slice(&[0, 0]);
    for reference in [22, 496, 501] {
        push_marked(&mut frame, reference);
    }
    push_material_envelope(&mut frame, "PrismMaterial-018_physmat_aspects:Prism-256");
    frame.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0x80, 0x3f]);
    frame.extend_from_slice(&indexed_frame(b"258", 500, 30));
    frame
}

/// A Form serializer frame of class tag `315`, which the untyped serializer
/// scan reads.
fn class_315_serializer_frame(serializer: u32, surface: u32, uuid: &str) -> Vec<u8> {
    let mut frame = form_serializer_frame(serializer, surface, uuid);
    frame[4..7].copy_from_slice(b"315");
    frame
}

/// A serializer frame of class tag `315` for unregistered record 600 whose
/// surface reference is null, closed by a frame of record 598.
fn unregistered_unbound_serializer_frame() -> Vec<u8> {
    let mut frame = null_surface_serializer_frame(600, THIRD_CAGE_UUID);
    frame[4..7].copy_from_slice(b"315");
    frame
}

/// Tracking group 226 of Form 220 whose owner reference stores the inline
/// type `guid`, with member count `0` and a 52-byte tail.
fn inline_owner_tracking_frame(guid: &str) -> Vec<u8> {
    let mut frame = indexed_frame(b"429", 226, 128);
    frame[21] = 1;
    frame[22..30].copy_from_slice(&220u64.to_le_bytes());
    frame[30..34].copy_from_slice(&u32::try_from(guid.len()).unwrap().to_le_bytes());
    frame[34..70].copy_from_slice(guid.as_bytes());
    frame.extend_from_slice(&indexed_frame(b"264", 226, 30));
    frame
}

/// Body record 700 whose only reference run stores four null references.
fn null_run_body_frame() -> Vec<u8> {
    let mut frame = indexed_frame(b"274", 700, 11);
    frame.extend(std::iter::repeat_n(0xa5, 23));
    push_material_envelope(&mut frame, "PrismMaterial-018");
    frame.extend_from_slice(&[0, 0, 0, 0]);
    push_material_envelope(&mut frame, "PrismMaterial-018_physmat_aspects:Prism-256");
    frame.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0x80, 0x3f]);
    frame.extend_from_slice(&indexed_frame(b"258", 700, 30));
    frame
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
/// (DR-325 Note).
#[test]
fn a_form_that_no_body_names_and_that_tracks_nothing_owns_no_cage() {
    let (construction, losses) = EmptyForm::default().read();
    assert!(construction.membership_is_complete());
    assert!(matches!(
        construction.membership(),
        FormMembership::Complete {
            members,
            order: FormKnownOrder::Source,
            certainty: FormKnownOrder::Assumed,
        } if members.is_empty()
    ));
    assert_eq!(assumed(&losses), 1);
}

/// A Form scope whose result owner has type version 1 keeps the empty-Form
/// reading (DR-325 Note).
#[test]
fn a_form_whose_result_owner_has_type_version_1_owns_no_cage() {
    let (construction, losses) = EmptyForm {
        result_owner_versions: vec![1],
        ..EmptyForm::default()
    }
    .read();
    assert!(construction.membership_is_complete());
    assert_eq!(assumed(&losses), 1);
}

/// A cage object of Form 201 whose surface record names Form 201 keeps the
/// empty-Form reading of Form 220 (DR-325 Note).
#[test]
fn a_cage_object_of_another_form_that_names_its_own_form_keeps_the_reading() {
    let (construction, losses) = EmptyForm {
        form_scopes: vec![form_scope(201, vec![207, 2196])],
        extra: vec![foreign_cage_list_frames(201, 1, 1)],
        ..EmptyForm::default()
    }
    .read();
    assert!(construction.membership_is_complete());
    assert_eq!(assumed(&losses), 1);
}

/// A Form serializer record closed by its paired header keeps the empty-Form
/// reading (DR-325 Note).
#[test]
fn a_form_whose_serializer_has_a_paired_header_owns_no_cage() {
    let (construction, losses) = EmptyForm {
        first_serializer: Some(
            [
                form_serializer_frame(299, 296, FIRST_CAGE_UUID),
                indexed_frame(b"258", 299, 15),
            ]
            .concat(),
        ),
        ..EmptyForm::default()
    }
    .read();
    assert!(construction.membership_is_complete());
    assert_eq!(assumed(&losses), 1);
}

/// The Form scope set of a scope holds the Form scopes of its stream and no
/// scope of another kind or stream.
#[test]
fn the_form_scope_set_holds_the_form_scopes_of_the_scope_stream() {
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    let scopes = [
        form_scope(201, vec![207]),
        DesignParameterScope::empty(
            "f3d:FusionAssetName[Active]/Design1/BulkStream.dat:scope#202",
            DesignFeatureKind::BaseFeature,
            202,
        ),
        DesignParameterScope::empty(
            "f3d:FusionAssetName[Active]/Design2/BulkStream.dat:scope#203",
            DesignFeatureKind::Form,
            203,
        ),
    ];
    assert_eq!(
        super::super::stream_form_scopes(&form_scope(220, vec![226]), &scopes)
            .iter()
            .map(|scope| scope.record_index)
            .collect::<Vec<_>>(),
        [201]
    );
}

/// Each condition of the empty-Form reading, when it fails, keeps the open
/// membership and charges no assumed-empty note.
#[test]
fn a_form_that_fails_any_empty_form_condition_keeps_an_open_membership() {
    let base = EmptyForm::default;
    let cases = vec![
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
            "a referenced record that is not a Form selection group",
            EmptyForm {
                references: vec![230, 226, 22],
                ..base()
            },
        ),
        (
            "a second Form selection group that is not read",
            EmptyForm {
                extra: vec![indexed_frame(b"429", 227, 15)],
                selection_groups: vec![226, 227],
                references: vec![230, 226, 227],
                ..base()
            },
        ),
        (
            "no archive cage",
            EmptyForm {
                entries: Vec::new(),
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
                extra: vec![null_surface_serializer_frame(599, THIRD_CAGE_UUID)],
                serializers: vec![299, 499, 599],
                ..base()
            },
        ),
        (
            "a record that the scope references has no registration",
            EmptyForm {
                references: vec![230, 226, 228],
                ..base()
            },
        ),
        (
            "a body registration of an unsupported version",
            EmptyForm {
                extra_types: vec![(BODY_TYPE, 8, vec![700])],
                ..base()
            },
        ),
        (
            "a body record of another owner whose owner reference is null",
            EmptyForm {
                second_body: Some(null_owner_body_frame()),
                entries: vec![FIRST_CAGE_UUID],
                ..base()
            },
        ),
        (
            "a scope registered under two types",
            EmptyForm {
                extra_types: vec![(CONTAINER_TYPE, 4, vec![220]), (SCENE_TYPE, 1, vec![220])],
                ..base()
            },
        ),
        (
            "a tracking selection registered under two types",
            EmptyForm {
                extra_types: vec![(CONTAINER_TYPE, 4, vec![226])],
                ..base()
            },
        ),
        (
            "a tracking member count beyond the frame",
            EmptyForm {
                tracking: form_selection_group_frame(226, 220, 1000),
                ..base()
            },
        ),
        (
            "a tracking frame tail of 114 bytes",
            EmptyForm {
                tracking: tracking_frame_of_length(226, 220, 150),
                ..base()
            },
        ),
        (
            "a serializer record registered under two types",
            EmptyForm {
                extra_types: vec![(CONTAINER_TYPE, 4, vec![299])],
                ..base()
            },
        ),
        (
            "an unregistered serializer record",
            EmptyForm {
                first_serializer: Some(class_315_serializer_frame(299, 296, FIRST_CAGE_UUID)),
                serializers: vec![499],
                ..base()
            },
        ),
        (
            "a serializer record with no frame",
            EmptyForm {
                serializers: vec![299, 499, 599],
                ..base()
            },
        ),
        (
            "a serializer record whose frame is not well formed",
            EmptyForm {
                extra: vec![
                    {
                        let mut frame = form_serializer_frame(599, 496, THIRD_CAGE_UUID);
                        frame[11] = 1;
                        frame
                    },
                    indexed_frame(b"258", 598, 15),
                ],
                serializers: vec![299, 499, 599],
                ..base()
            },
        ),
        (
            "a serializer record with two frames",
            EmptyForm {
                extra: vec![
                    form_serializer_frame(299, 296, FIRST_CAGE_UUID),
                    indexed_frame(b"258", 598, 15),
                ],
                ..base()
            },
        ),
        (
            "an unregistered cage surface of another owner",
            EmptyForm {
                surfaces: vec![496],
                ..base()
            },
        ),
        (
            "a cage surface of another owner registered under two types",
            EmptyForm {
                extra_types: vec![(CONTAINER_TYPE, 4, vec![296])],
                ..base()
            },
        ),
        (
            "a scope with no Form selection group",
            EmptyForm {
                references: Vec::new(),
                ..base()
            },
        ),
        (
            "a scope that references only its result owner",
            EmptyForm {
                references: vec![230],
                ..base()
            },
        ),
        (
            "a referenced result owner registered under two types",
            EmptyForm {
                extra_types: vec![(CONTAINER_TYPE, 4, vec![230])],
                ..base()
            },
        ),
        (
            "a result owner of type version 3",
            EmptyForm {
                result_owner_versions: vec![3],
                ..base()
            },
        ),
        (
            "a result owner also registered at type version 3",
            EmptyForm {
                result_owner_versions: vec![2, 3],
                ..base()
            },
        ),
        (
            "a Form serializer registration of version 1",
            EmptyForm {
                extra_types: vec![(SERIALIZER_TYPE, 1, vec![599])],
                ..base()
            },
        ),
        (
            "a serializer record with a later header that is not its paired header",
            EmptyForm {
                extra: vec![
                    indexed_frame(b"258", 299, 15),
                    indexed_frame(b"258", 598, 15),
                ],
                ..base()
            },
        ),
        (
            "a serializer record with a header after its paired header",
            EmptyForm {
                first_serializer: Some(
                    [
                        form_serializer_frame(299, 296, FIRST_CAGE_UUID),
                        indexed_frame(b"258", 299, 15),
                    ]
                    .concat(),
                ),
                extra: vec![
                    indexed_frame(b"258", 299, 15),
                    indexed_frame(b"258", 598, 15),
                ],
                ..base()
            },
        ),
        (
            "a tracking selection whose owner reference stores an inline type",
            EmptyForm {
                tracking: inline_owner_tracking_frame(CONTAINER_TYPE),
                extra_types: vec![(CONTAINER_TYPE, 4, vec![220])],
                ..base()
            },
        ),
        (
            "a body record whose only reference run is null",
            EmptyForm {
                extra: vec![null_run_body_frame()],
                bodies: vec![500, 300, 700],
                ..base()
            },
        ),
        (
            "an unregistered serializer frame that names no surface",
            EmptyForm {
                extra: vec![unregistered_unbound_serializer_frame()],
                ..base()
            },
        ),
        (
            "a cage surface reference of another owner with another inline type",
            EmptyForm {
                second_body: Some(inline_surface_body_frame(SCENE_TYPE)),
                ..base()
            },
        ),
        (
            "a Form serializer registration whose record index does not fit in a u32",
            EmptyForm {
                wide_serializer: Some(u64::from(u32::MAX) + 1),
                ..base()
            },
        ),
        (
            "a second serializer that claims an owned entry through a surface that no body names",
            EmptyForm {
                extra: vec![second_claimant_serializer_frame(596, FIRST_CAGE_UUID)],
                serializers: vec![299, 499, 599],
                surfaces: vec![296, 496, 596],
                ..base()
            },
        ),
        (
            "two serializers that give one body surface two archive cages",
            EmptyForm {
                extra: vec![second_claimant_serializer_frame(296, THIRD_CAGE_UUID)],
                serializers: vec![299, 499, 599],
                entries: vec![FIRST_CAGE_UUID, SECOND_CAGE_UUID, THIRD_CAGE_UUID],
                ..base()
            },
        ),
        (
            "a body record whose owner is not a Form scope",
            EmptyForm {
                second_body: Some(form_body_frame(500, 23, [230, 22, 496, 501], None)),
                ..base()
            },
        ),
        (
            "a body record whose owner is a Form scope of no known scope list",
            EmptyForm {
                form_scopes: Vec::new(),
                ..base()
            },
        ),
        (
            "a body owner reference with an inline type that its owner does not have",
            EmptyForm {
                second_body: Some(inline_owner_body_frame(SCENE_TYPE)),
                ..base()
            },
        ),
        (
            "a body record also registered under another type",
            EmptyForm {
                extra_types: vec![(CONTAINER_TYPE, 4, vec![500])],
                ..base()
            },
        ),
        (
            "two body records of another owner that name one surface",
            EmptyForm {
                second_body: Some(form_body_frame(500, 23, [201, 22, 296, 501], None)),
                extra: vec![form_body_frame(700, 23, [201, 22, 496, 701], None)],
                bodies: vec![500, 300, 700],
                ..base()
            },
        ),
        (
            "a registered serializer with an inactive entry and a surface that no body names",
            EmptyForm {
                extra: vec![second_claimant_serializer_frame(596, THIRD_CAGE_UUID)],
                serializers: vec![299, 499, 599],
                surfaces: vec![296, 496, 596],
                ..base()
            },
        ),
        (
            "a body record of another owner with two reference runs and no serializer",
            EmptyForm {
                extra: vec![form_body_frame(
                    700,
                    23,
                    [201, 22, 696, 701],
                    Some([201, 22, 697, 701]),
                )],
                bodies: vec![500, 300, 700],
                ..base()
            },
        ),
        (
            "two Form result owners",
            EmptyForm {
                references: vec![230, 226, 231],
                extra_types: vec![(RESULT_OWNER_TYPE, 2, vec![231])],
                ..base()
            },
        ),
        (
            "a scope with no result owner",
            EmptyForm {
                references: vec![226],
                ..base()
            },
        ),
        (
            "a record of another type in place of the result owner",
            EmptyForm {
                references: vec![228, 226],
                extra_types: vec![(CONTAINER_TYPE, 4, vec![228])],
                ..base()
            },
        ),
        (
            "a body owner Form scope registered under two types",
            EmptyForm {
                extra_types: vec![(CONTAINER_TYPE, 4, vec![201]), (SCENE_TYPE, 1, vec![201])],
                ..base()
            },
        ),
        (
            "a body record of another owner whose cage surface is not registered",
            EmptyForm {
                extra: vec![form_body_frame(700, 23, [201, 22, 697, 701], None)],
                bodies: vec![500, 300, 700],
                ..base()
            },
        ),
        (
            "a cage object of another Form scope whose surface record names the scope",
            EmptyForm {
                form_scopes: vec![form_scope(201, vec![207, 2196])],
                extra: vec![foreign_cage_list_frames(220, 1, 1)],
                ..base()
            },
        ),
        (
            "a cage object of another Form scope whose surface record owner is unreadable",
            EmptyForm {
                form_scopes: vec![form_scope(201, vec![207, 2196])],
                extra: vec![foreign_cage_list_frames(201, 1, 0)],
                ..base()
            },
        ),
        (
            "an unmarked cage slot in a cage list of another Form scope",
            EmptyForm {
                form_scopes: vec![form_scope(201, vec![207, 2196])],
                extra: vec![foreign_cage_list_frames(201, 0, 1)],
                ..base()
            },
        ),
        (
            "two serializers of one body surface that claim one archive entry",
            EmptyForm {
                extra: vec![second_claimant_serializer_frame(296, FIRST_CAGE_UUID)],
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

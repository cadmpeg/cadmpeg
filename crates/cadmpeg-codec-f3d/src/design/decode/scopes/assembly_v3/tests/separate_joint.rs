// SPDX-License-Identifier: Apache-2.0
//! A version-3 `Assemble` scope whose joint record stands at another index
//! than the one before the scope, from its stored records to its joint.

use super::fixed_spans::{append_joint_origin, fixed_span, variable_reference_scope, Fixture};
use super::short_closing::{short_closing_fixture_with_owners, SCOPE, SECOND_CONSTRUCTION};
use super::*;
use crate::design::assembly::separate_joint::withhold_unprojected;
use crate::design::assembly::{project_assembly_joints_with_paths, AssemblyJointProjection};
use crate::design::components::paths::LocalOccurrencePaths;
use crate::design::decode::joint_motion::decode_joint_motions;
use crate::design::decode::scopes::parameter_scope::{
    decode_parameter_scopes, ParameterScopeSources,
};
use crate::loss::F3dLossCode;
use crate::records::entity_header::SegmentType;
use crate::records::feature::assembly_features::{
    DesignComponentOccurrence, DesignComponentOccurrenceDraft, DesignComponentOccurrencePlacement,
};
use crate::records::feature::joint_motion::DesignJointMotion;
use crate::records::feature::scope_joint::{JointForm, OperandContainer, ScopeJoint};
use crate::records::feature::scope_layout::OptionalTailReference;
use crate::test_support::zip_fixture::{f3d_with_configuration, with_scan};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};

const BULK: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";
const META: &str = "FusionAssetName[Active]/Design1/MetaStream.dat";
const JOINT: u32 = 140;
const MOTION: u32 = 150;
const OTHER_SCOPE: u32 = 160;
const DOCUMENT: u32 = 15;
const MOTION_TYPE_GUID: &str = "8C188F11-5D1B-4E1C-8E87-AF7214CA3C83";
const WRAPPER_TYPE_GUID: &str = "FF415D89-A1DB-44AC-B824-E9A772B86ED4";
const ROOT_KEY: &str = "00000000-0000-0000-0000-000000000000";
const TRANSLATE_Z: u32 = 8;
const MAXIMUM: f64 = 5.08;

/// The occurrences of the design: the second is in the component of the first.
const OCCURRENCES: [(u32, &str); 3] = [
    (300, "aaaaaaaa-1111-4111-8111-111111111111"),
    (301, "aaaaaaaa-2222-4222-8222-222222222222"),
    (302, "bbbbbbbb-1111-4111-8111-111111111111"),
];

/// What the joint record stores, and which other scope claims it.
#[derive(Clone)]
struct Stored {
    /// The occurrences of each connector's path, or none for a root path.
    paths: [Vec<u32>; 2],
    /// The occurrence list of each connector in the joint record.
    lists: [Vec<u32>; 2],
    joint_version: u32,
    parents: Vec<u32>,
    /// The count of the property block, or no block.
    properties: Option<u32>,
    /// The code in the last freedom slot.
    freedom: Option<u32>,
    motion_record: bool,
    /// The byte after the kind code and the u32 that follows it.
    separator: u8,
    connector_count: u32,
    identity_frame: bool,
    /// Another scope record: its index, its type, and whether its body
    /// references the joint record.
    claim: Option<(u32, &'static str, bool)>,
    /// The freedom code of a joint record at the index before the scope.
    adjacent: Option<u32>,
}

fn stored() -> Stored {
    Stored {
        paths: [vec![300, 301], vec![302]],
        lists: [vec![300, 301], vec![302]],
        joint_version: 5,
        parents: vec![300, 302],
        properties: Some(0),
        freedom: Some(TRANSLATE_Z),
        motion_record: true,
        separator: 0,
        connector_count: 2,
        identity_frame: false,
        claim: None,
        adjacent: None,
    }
}

fn key(record: u32) -> &'static str {
    OCCURRENCES
        .iter()
        .find(|(index, _)| *index == record)
        .map(|(_, key)| *key)
        .unwrap()
}

fn append_path(
    bytes: &mut Vec<u8>,
    types: &mut StreamTypes<'static>,
    locator: u32,
    occurrences: &[u32],
) {
    let guid = |bytes: &mut Vec<u8>, value: &str| {
        bytes.extend(crate::bytes::lp_utf16_bytes(value).unwrap());
    };
    indexed_header(bytes, *b"497", locator);
    bytes.extend([0; 10]);
    reference(bytes, 10, false);
    bytes.extend([1, 0]);
    reference(bytes, SCOPE, false);
    reference(bytes, locator + 2, false);
    bytes.extend(2_u32.to_le_bytes());
    bytes.extend([0; 2]);
    indexed_header(bytes, *b"496", locator + 1);
    bytes.extend([0; 10]);
    if occurrences.is_empty() {
        bytes.extend(0_u32.to_le_bytes());
        guid(bytes, ROOT_KEY);
        bytes.extend(0_u32.to_le_bytes());
        bytes.extend(1_u64.to_le_bytes());
        guid(bytes, OTHER_GUID);
        guid(bytes, OTHER_GUID);
    } else {
        bytes.extend(u32::try_from(occurrences.len()).unwrap().to_le_bytes());
        for occurrence in occurrences {
            guid(bytes, key(*occurrence));
        }
        for _ in 0..2 {
            guid(bytes, OTHER_GUID);
        }
        bytes.extend(2_u64.to_le_bytes());
        for _ in 0..2 {
            guid(bytes, OTHER_GUID);
        }
    }
    bytes.extend(2_u32.to_le_bytes());
    bytes.extend([0; 8]);
    indexed_header(bytes, *b"495", locator + 2);
    bytes.extend([0; 10]);
    bytes.push(1);
    bytes.extend(1_u32.to_le_bytes());
    reference(bytes, locator + 1, false);
    for (index, type_guid, version) in [
        (
            locator,
            super::super::super::assembly_operand_paths::WIDE_PATH_LOCATOR_TYPE_GUID,
            3,
        ),
        (
            locator + 1,
            crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID,
            4,
        ),
        (locator + 2, WRAPPER_TYPE_GUID, 1),
    ] {
        types.insert(u64::from(index), (type_guid, version));
    }
}

/// The parent run of a joint or motion record.
fn append_parents(bytes: &mut Vec<u8>, parents: &[u32]) {
    bytes.extend([0; 8]);
    bytes.push(u8::from(!parents.is_empty()));
    if !parents.is_empty() {
        bytes.extend(u32::try_from(parents.len()).unwrap().to_le_bytes());
        for parent in parents {
            reference(bytes, *parent, false);
            bytes.extend(4_u32.to_le_bytes());
        }
    }
}

fn append_joint(bytes: &mut Vec<u8>, joint: u32, stored: &Stored) {
    indexed_header(bytes, *b"331", joint);
    append_parents(bytes, &stored.parents);
    bytes.push(u8::from(stored.properties.is_some()));
    if let Some(count) = stored.properties {
        bytes.extend(count.to_le_bytes());
    }
    bytes.extend([0; 20]);
    bytes.extend(u32::from(stored.freedom.is_some()).to_le_bytes());
    if let Some(code) = stored.freedom {
        reference(bytes, joint, false);
        bytes.extend([1, 1, 0]);
        bytes.extend([0; 9]);
        for value in [MAXIMUM, 0.0, 0.0] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend(code.to_le_bytes());
    }
    bytes.extend((2 * u32::from(stored.freedom.is_some())).to_le_bytes());
    bytes.extend(1_u32.to_le_bytes());
    bytes.push(stored.separator);
    bytes.extend(stored.connector_count.to_le_bytes());
    for list in &stored.lists {
        bytes.push(u8::from(stored.identity_frame));
        if !stored.identity_frame {
            for at in 0..16 {
                bytes.extend(f64::from(u8::from(at % 5 == 0)).to_le_bytes());
            }
        }
        bytes.extend(u32::try_from(list.len()).unwrap().to_le_bytes());
        for occurrence in list {
            reference(bytes, *occurrence, false);
        }
        reference(bytes, DOCUMENT, false);
    }
    bytes.extend([0; 16]);
}

fn append_motion(bytes: &mut Vec<u8>, freedom: Option<u32>) {
    indexed_header(bytes, *b"368", MOTION);
    append_parents(bytes, &[JOINT]);
    // No property and no child record.
    bytes.extend([0; 9]);
    bytes.extend([0; 20]);
    bytes.extend(u32::from(freedom.is_some()).to_le_bytes());
    if let Some(code) = freedom {
        bytes.extend([0; 5]);
        bytes.extend(std::f64::consts::PI.to_le_bytes());
        bytes.extend(3_u32.to_le_bytes());
        bytes.extend(code.to_le_bytes());
        bytes.extend(0_f64.to_le_bytes());
    }
    bytes.push(0);
    bytes.extend(4_u32.to_le_bytes());
    bytes.push(1);
    bytes.extend([0; 16]);
}

/// The type rows of `types`, with the scope type in the row of tag `257`.
fn type_rows(types: &StreamTypes<'static>) -> Vec<SegmentType> {
    let mut rows = std::collections::BTreeMap::<_, Vec<u64>>::new();
    for (entity, row) in types {
        let order =
            u8::from(row.0 != OTHER_GUID) + u8::from(!matches!(row.0, OTHER_GUID | TYPE_GUID));
        rows.entry((order, *row)).or_default().push(*entity);
    }
    rows.into_iter()
        .enumerate()
        .map(|(ordinal, ((_, (guid, version)), entities))| {
            let mut row =
                crate::design::test_support::design_type(guid, None, version, "Fusion", entities);
            row.byte_offset = u64_from_index(ordinal) * 100;
            row.type_guid_offset = row.byte_offset + 4;
            row.version_offset = row.byte_offset + 44;
            SegmentType::try_new(
                crate::ids::native_design_type_id(META, row.byte_offset),
                row,
            )
            .unwrap()
        })
        .collect()
}

/// A decoded design: the joint scope, its motions and its occurrences.
struct Design {
    scope: DesignParameterScope,
    motions: Vec<DesignJointMotion>,
    carriers: Vec<DesignComponentOccurrence>,
    owners: Vec<DesignParameterOwner>,
    types: StreamTypes<'static>,
    losses: Vec<cadmpeg_ir::report::loss::LossNote>,
}

impl Design {
    fn assumes_its_motion_binding(&self) -> bool {
        let code = F3dLossCode::AssemblyMotionBindingAssumed.kind();
        self.losses.iter().any(|loss| loss.code == code)
    }
}

fn carriers() -> Vec<DesignComponentOccurrence> {
    let identity: [[f64; 4]; 4] =
        std::array::from_fn(|row| std::array::from_fn(|column| f64::from(u8::from(row == column))));
    OCCURRENCES
        .iter()
        .map(|(record, key)| {
            DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
                id: format!(
                    "{}:design-component-occurrence#{record}",
                    crate::ids::native_scope(BULK)
                ),
                class_tag: "339".to_owned().try_into().unwrap(),
                record_index: *record,
                byte_offset: u64::from(*record),
                component_record_index: u64::from(*record) + 100,
                component_guid: OTHER_GUID.to_owned().try_into().unwrap(),
                occurrence_guid: (*key).to_owned().try_into().unwrap(),
                placement: DesignComponentOccurrencePlacement::Explicit {
                    ordinal: std::num::NonZeroU32::new(1).unwrap(),
                    transform: identity.try_into().unwrap(),
                },
                owner_entity: 6,
            })
            .unwrap()
        })
        .collect()
}

fn decode(stored: &Stored, carriers: Vec<DesignComponentOccurrence>) -> Design {
    let (bytes, scope, owners, types) = short_closing_fixture_with_owners(
        [SCOPE, SECOND_CONSTRUCTION],
        OptionalTailReference::Null,
    );
    let base = Fixture {
        bytes,
        scope,
        owners,
        types,
    };
    decode_base(base, stored, carriers)
}

/// Decode a scope of 633 bytes, a span that also selects a fixed layout.
fn decode_fixed_span(stored: &Stored) -> Design {
    let base = fixed_span(false, true, false);
    assert_eq!(base.scope.frame_length(), 633);
    decode_base(base, stored, carriers())
}

fn decode_base(base: Fixture, stored: &Stored, carriers: Vec<DesignComponentOccurrence>) -> Design {
    let Fixture {
        mut bytes,
        scope,
        owners,
        mut types,
    } = base;
    let grammar = parse(&bytes, &scope, &types).unwrap();
    let joint_at = grammar.locator_offsets[1] + grammar.stride;
    bytes[joint_at + 1..joint_at + 9].copy_from_slice(&u64::from(JOINT).to_le_bytes());
    bytes[4..7].copy_from_slice(b"257");
    types.insert(29, (OTHER_GUID, 0));
    append_path(&mut bytes, &mut types, 40, &stored.paths[0]);
    append_path(&mut bytes, &mut types, 50, &stored.paths[1]);
    append_joint(&mut bytes, JOINT, stored);
    types.insert(u64::from(JOINT), (JOINT_TYPE_GUID, stored.joint_version));
    if stored.adjacent.is_some() {
        let adjacent = Stored {
            freedom: stored.adjacent,
            ..stored.clone()
        };
        append_joint(&mut bytes, SCOPE - 1, &adjacent);
        types.insert(u64::from(SCOPE - 1), (JOINT_TYPE_GUID, 5));
    }
    if stored.motion_record {
        append_motion(&mut bytes, stored.freedom);
        types.insert(u64::from(MOTION), (MOTION_TYPE_GUID, 3));
    }
    if let Some((index, type_guid, names_joint)) = stored.claim {
        indexed_header(&mut bytes, *b"340", index);
        bytes.extend([0; 10]);
        if names_joint {
            reference(&mut bytes, JOINT, false);
        }
        bytes.extend([0; 16]);
        types.insert(u64::from(index), (type_guid, 3));
    }
    indexed_header(&mut bytes, *b"494", 200);
    let stream = crate::ids::native_scope(BULK);
    // A slider has no angle.
    let owners = owners
        .iter()
        .map(|owner| {
            let mut wire = json::to_value(owner).unwrap();
            wire["id"] = cadmpeg_core::json!(format!(
                "{stream}:design-parameter-owner#{}",
                owner.record_index()
            ));
            if owner.evaluated_value().get().to_bits() == std::f64::consts::FRAC_PI_2.to_bits() {
                wire["evaluated_value"] = cadmpeg_core::json!(0.0);
            }
            json::from_value::<DesignParameterOwner>(wire).unwrap()
        })
        .collect::<Vec<_>>();
    let rows = type_rows(&types);
    let archive = f3d_with_configuration(&[], BULK, &bytes);
    let (scope, motions, losses) = with_scan(&archive, |scan| {
        let decoded = decode_parameter_scopes(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            scan,
            &ParameterScopeSources {
                types: &rows,
                parameter_owners: &owners,
                component_occurrences: &carriers,
                ..Default::default()
            },
        )
        .unwrap();
        let (scopes, losses) = (decoded.scopes, decoded.losses);
        let motions = decode_joint_motions(scan, &scopes, &rows).unwrap().motions;
        let scope = scopes
            .into_iter()
            .find(|scope| scope.record_index == SCOPE)
            .unwrap();
        (scope, motions, losses)
    });
    Design {
        scope,
        motions,
        carriers,
        owners,
        types,
        losses,
    }
}

fn occurrence_id(record: u32) -> OccurrenceId {
    OccurrenceId::mint(format!("f3d:model:occurrence#{}", key(record))).unwrap()
}

/// Project the joints of `design` with the occurrences `projected`, and return
/// the scope as the projection leaves it.
fn project(design: &Design, projected: &[u32]) -> (AssemblyJointProjection, DesignParameterScope) {
    let mut definitions = Vec::new();
    let mut occurrences = Vec::new();
    for carrier in design
        .carriers
        .iter()
        .filter(|carrier| projected.contains(&carrier.record_index))
    {
        let record = carrier.record_index;
        let prototype = ProductDefinitionId::mint(format!("f3d:model:component#{record}")).unwrap();
        let mut definition = ProductDefinition::new(prototype.clone(), Storage::Embedded);
        if record == 300 && projected.contains(&301) {
            definition.occurrences.push(occurrence_id(301));
        }
        definitions.push(definition);
        let mut occurrence = Occurrence::new(
            occurrence_id(record),
            prototype,
            Some(cadmpeg_ir::transform::Transform::identity()),
        );
        occurrence.native_ref = cadmpeg_ir::native::native_record_id(carrier.id.clone());
        occurrences.push(occurrence);
    }
    let mut scopes = [design.scope.clone()];
    let paths =
        LocalOccurrencePaths::new(&design.carriers, &[], &definitions, &occurrences, &scopes);
    let withheld = withhold_unprojected(&mut scopes, &paths);
    let mut projection = project_assembly_joints_with_paths(
        &scopes,
        &design.carriers,
        &crate::design::components::ComponentInserts::decide(&[], &[], &[]),
        &design.motions,
        &paths,
    );
    projection.losses.extend(withheld);
    let [scope] = scopes;
    (projection, scope)
}

fn one_joint(projection: &AssemblyJointProjection) -> &ScopeJoint {
    let [joint] = projection.joints.as_slice() else {
        panic!("one joint: {:?}", projection.losses);
    };
    let rows = joint.connectors[1].frame.rows();
    for (row, expected) in rows.iter().zip([30.0, -20.0, 40.0]) {
        assert!((row[3] - expected).abs() < EPS_ALIGNMENT);
    }
    joint
}

fn charges(projection: &AssemblyJointProjection, code: F3dLossCode) -> bool {
    projection
        .losses
        .iter()
        .any(|loss| loss.code == code.kind())
}

fn joint_reference(scope: &DesignParameterScope) -> Option<u32> {
    let joint = scope.assembly_alignment().unwrap().joint_reference.as_ref();
    joint.map(|joint| joint.value)
}

/// The joint keeps its frames, names no occurrence, and is fixed with the
/// losses of an assumed binding.
fn assert_unbound(projection: &AssemblyJointProjection, scope: &DesignParameterScope, what: &str) {
    assert_eq!(joint_reference(scope), None, "{what}");
    assert!(
        matches!(
            scope.assembly_alignment().unwrap().form,
            Some(DesignAssemblyAlignmentForm::Frames { .. })
        ),
        "{what}"
    );
    let joint = one_joint(projection);
    assert!(matches!(joint.form, JointForm::Fixed { .. }), "{what}");
    for connector in &joint.connectors {
        assert_eq!(
            connector.operand.container,
            OperandContainer::External { document: None },
            "{what}"
        );
    }
    for code in [
        F3dLossCode::AssemblyConnectorOperandsAssumed,
        F3dLossCode::AssemblyMotionBindingAssumed,
        F3dLossCode::AssemblyJointActivationAssumed,
    ] {
        assert!(charges(projection, code), "{what}: {code:?}");
    }
}

fn assert_bound(projection: &AssemblyJointProjection, containers: [&OperandContainer; 2]) {
    let joint = one_joint(projection);
    for (connector, container) in joint.connectors.iter().zip(containers) {
        assert_eq!(&connector.operand.container, container);
        assert!(connector.operand.subelements.is_empty());
    }
    for code in [
        F3dLossCode::AssemblyConnectorOperandsAssumed,
        F3dLossCode::AssemblyMotionBindingAssumed,
        F3dLossCode::AssemblyJointUnprojected,
    ] {
        assert!(!charges(projection, code), "{code:?}");
    }
}

fn occurrence(record: u32) -> OperandContainer {
    OperandContainer::Occurrence {
        occurrence: occurrence_id(record),
        occurrence_path: Vec::new(),
    }
}

const ALL: [u32; 3] = [300, 301, 302];

#[test]
fn a_joint_record_that_names_both_paths_binds_its_scope_and_motion() {
    let design = decode(&stored(), carriers());
    assert_eq!(joint_reference(&design.scope), Some(JOINT));
    let (projection, scope) = project(&design, &ALL);
    assert_eq!(scope, design.scope);
    assert_bound(&projection, [&occurrence(301), &occurrence(302)]);
    let joint = one_joint(&projection);
    let JointForm::Slider { offset } = &joint.form else {
        panic!("a slider: {:?}", joint.form);
    };
    for (actual, expected) in offset.iter().zip([20.0, -30.0, 40.0]) {
        assert!((actual.get() - expected).abs() < EPS_ALIGNMENT);
    }
    assert!(!charges(
        &projection,
        F3dLossCode::AssemblyJointActivationAssumed
    ));
    let stream = native_stream(&scope.id).unwrap();
    let motion =
        crate::design::assembly::scope_joint_motion(&scope, stream, &design.motions).unwrap();
    assert_eq!(motion.joint_record_index, JOINT);
    assert_eq!(motion.motion_record_index, MOTION);
    let limits = motion.limits.as_ref().unwrap();
    assert_eq!((limits.first_flag, limits.second_flag), (1, 1));
    assert!((limits.maximum - MAXIMUM).abs() < EPS_ALIGNMENT);
    assert!(limits.minimum.abs() < EPS_ALIGNMENT);
    let activation = motion.activation.as_ref().unwrap();
    assert!(!activation.suppressed.value && activation.light_bulb.value);
}

#[test]
fn a_joint_reference_is_validated_and_survives_the_native_wire() {
    let design = decode(&stored(), carriers());
    let alignment = design.scope.assembly_alignment().unwrap();
    let valid = |alignment: &DesignAssemblyAlignment, types: &StreamTypes<'_>| {
        valid_alignment(&design.scope, alignment, types, &design.owners)
    };
    assert!(valid(alignment, &design.types));
    let wire = json::to_value(alignment).unwrap();
    assert_eq!(wire["joint_reference"]["value"], JOINT);
    assert_eq!(
        &json::from_value::<DesignAssemblyAlignment>(wire).unwrap(),
        alignment
    );

    let mut moved = alignment.clone();
    moved.joint_reference.as_mut().unwrap().offset += 1;
    assert!(!valid(&moved, &design.types));
    let mut unqualified = alignment.clone();
    unqualified.form = Some(DesignAssemblyAlignmentForm::Frames {
        frames: alignment.operand_frames().unwrap(),
    });
    assert!(!valid(&unqualified, &design.types));
    let mut adjacent = alignment.clone();
    adjacent.joint_reference.as_mut().unwrap().value = SCOPE - 1;
    let mut types = design.types.clone();
    types.insert(u64::from(SCOPE - 1), (JOINT_TYPE_GUID, 5));
    assert!(valid(alignment, &types));
    assert!(!valid(&adjacent, &types));
    for row in [(JOINT_TYPE_GUID, 4), (OTHER_GUID, 5)] {
        types.insert(u64::from(JOINT), row);
        assert!(!valid(alignment, &types), "{row:?}");
    }
}

#[test]
fn the_optional_members_of_the_joint_record_do_not_change_the_binding() {
    let base = stored();
    for stored in [
        Stored {
            parents: Vec::new(),
            ..base.clone()
        },
        Stored {
            properties: None,
            ..base.clone()
        },
        Stored {
            identity_frame: true,
            ..base.clone()
        },
        // Another joint scope that does not name the joint record.
        Stored {
            claim: Some((OTHER_SCOPE, TYPE_GUID, false)),
            ..base
        },
    ] {
        let design = decode(&stored, carriers());
        let (projection, _) = project(&design, &ALL);
        assert_bound(&projection, [&occurrence(301), &occurrence(302)]);
        assert!(matches!(
            one_joint(&projection).form,
            JointForm::Slider { .. }
        ));
    }
}

#[test]
fn a_root_path_has_an_empty_occurrence_list() {
    let base = Stored {
        paths: [vec![300, 301], Vec::new()],
        lists: [vec![300, 301], Vec::new()],
        ..stored()
    };
    let (projection, _) = project(&decode(&base, carriers()), &ALL);
    assert_bound(&projection, [&occurrence(301), &OperandContainer::Root]);

    let named = Stored {
        lists: [vec![300, 301], vec![302]],
        ..base.clone()
    };
    let roots = Stored {
        paths: [Vec::new(), Vec::new()],
        lists: [Vec::new(), Vec::new()],
        ..base
    };
    for (what, stored) in [
        ("a root path with a list", named),
        ("two root paths", roots),
    ] {
        let (projection, scope) = project(&decode(&stored, carriers()), &ALL);
        assert_unbound(&projection, &scope, what);
    }
}

#[test]
fn a_joint_record_without_a_motion_record_states_its_freedom_in_its_lane() {
    let design = decode(
        &Stored {
            motion_record: false,
            ..stored()
        },
        carriers(),
    );
    let (projection, _) = project(&design, &ALL);
    assert_bound(&projection, [&occurrence(301), &occurrence(302)]);
    assert!(matches!(
        one_joint(&projection).form,
        JointForm::Slider { .. }
    ));
}

#[test]
fn a_joint_record_without_a_freedom_binds_a_fixed_joint() {
    let design = decode(
        &Stored {
            freedom: None,
            ..stored()
        },
        carriers(),
    );
    let (projection, _) = project(&design, &ALL);
    assert_bound(&projection, [&occurrence(301), &occurrence(302)]);
    assert!(matches!(
        one_joint(&projection).form,
        JointForm::Fixed { .. }
    ));
}

#[test]
fn a_joint_record_that_does_not_name_both_paths_does_not_bind() {
    let base = stored();
    let lists = |lists: [Vec<u32>; 2]| Stored {
        lists,
        ..base.clone()
    };
    for (what, stored) in [
        ("swapped connectors", lists([vec![302], vec![300, 301]])),
        ("swapped occurrences", lists([vec![301, 300], vec![302]])),
        ("a missing occurrence", lists([vec![300], vec![302]])),
        (
            "a further occurrence",
            lists([vec![300, 301, 302], vec![302]]),
        ),
        (
            "another second occurrence",
            lists([vec![300, 301], vec![300]]),
        ),
        (
            "an older joint record",
            Stored {
                joint_version: 4,
                ..base.clone()
            },
        ),
        (
            "a property",
            Stored {
                properties: Some(1),
                ..base.clone()
            },
        ),
        (
            "a separator that is not zero",
            Stored {
                separator: 1,
                ..base.clone()
            },
        ),
        (
            "three connectors",
            Stored {
                connector_count: 3,
                ..base.clone()
            },
        ),
    ] {
        let (projection, scope) = project(&decode(&stored, carriers()), &ALL);
        assert_unbound(&projection, &scope, what);
    }
}

#[test]
fn a_joint_record_that_another_scope_claims_does_not_bind() {
    for (what, claim) in [
        ("an Assemble scope", (OTHER_SCOPE, TYPE_GUID, true)),
        (
            "an As-built scope",
            (
                OTHER_SCOPE,
                crate::design::assembly::AS_BUILT_SCOPE_TYPE_GUID,
                true,
            ),
        ),
        ("the scope at the next index", (JOINT + 1, TYPE_GUID, false)),
    ] {
        let design = decode(
            &Stored {
                claim: Some(claim),
                ..stored()
            },
            carriers(),
        );
        let (projection, scope) = project(&design, &ALL);
        assert_unbound(&projection, &scope, what);
    }
}

#[test]
fn a_path_with_an_unknown_occurrence_does_not_bind() {
    // No local occurrence record holds the key.
    let mut partial = carriers();
    partial.remove(1);
    let (projection, scope) = project(&decode(&stored(), partial), &ALL);
    assert_unbound(&projection, &scope, "no occurrence record");

    // The record is decoded, and the occurrence is not projected.
    let design = decode(&stored(), carriers());
    for projected in [&[300, 302][..], &[300, 301], &[302]] {
        let (projection, scope) = project(&design, projected);
        assert_unbound(&projection, &scope, "no projected occurrence");
    }
}

#[test]
fn a_withheld_scope_keeps_the_freedom_of_the_joint_record_before_it() {
    let design = decode(
        &Stored {
            freedom: None,
            adjacent: Some(TRANSLATE_Z),
            ..stored()
        },
        carriers(),
    );
    // The bound scope takes the fixed joint of the record that it states.
    let (projection, scope) = project(&design, &ALL);
    assert_eq!(joint_reference(&scope), Some(JOINT));
    assert_bound(&projection, [&occurrence(301), &occurrence(302)]);
    assert!(matches!(
        one_joint(&projection).form,
        JointForm::Fixed { .. }
    ));

    let (projection, scope) = project(&design, &[300, 302]);
    assert_eq!(joint_reference(&scope), None);
    assert!(matches!(
        one_joint(&projection).form,
        JointForm::Slider { .. }
    ));
    for code in [
        F3dLossCode::AssemblyConnectorOperandsAssumed,
        F3dLossCode::AssemblyMotionBindingAssumed,
    ] {
        assert!(charges(&projection, code), "{code:?}");
    }
}

#[test]
fn a_fixed_span_scope_binds_the_joint_record_that_names_both_paths() {
    let design = decode_fixed_span(&stored());
    assert_eq!(joint_reference(&design.scope), Some(JOINT));
    let alignment = design.scope.assembly_alignment().unwrap();
    assert!(alignment.paths_place_occurrences);
    assert_eq!(alignment.frame_sense, Some(DesignJointFrameSense::Opposed));
    assert!(valid_alignment(
        &design.scope,
        alignment,
        &design.types,
        &design.owners
    ));
    assert!(!design.assumes_its_motion_binding());
    let (projection, scope) = project(&design, &ALL);
    assert_eq!(scope, design.scope);
    assert_bound(&projection, [&occurrence(301), &occurrence(302)]);
    assert!(matches!(
        one_joint(&projection).form,
        JointForm::Slider { .. }
    ));
    let stream = native_stream(&scope.id).unwrap();
    let motion =
        crate::design::assembly::scope_joint_motion(&scope, stream, &design.motions).unwrap();
    assert_eq!(motion.joint_record_index, JOINT);
}

#[test]
fn an_unbound_fixed_span_scope_keeps_its_paths_and_names_the_binding() {
    let design = decode_fixed_span(&Stored {
        lists: [vec![302], vec![300, 301]],
        ..stored()
    });
    assert_eq!(joint_reference(&design.scope), None);
    assert!(design.assumes_its_motion_binding());
    let (projection, scope) = project(&design, &ALL);
    assert_eq!(scope, design.scope);
    let joint = one_joint(&projection);
    for (connector, record) in joint.connectors.iter().zip([301, 302]) {
        assert_eq!(connector.operand.container, occurrence(record));
    }
    assert!(matches!(joint.form, JointForm::Fixed { .. }));
    assert!(!charges(
        &projection,
        F3dLossCode::AssemblyConnectorOperandsAssumed
    ));
}

#[test]
fn a_fixed_span_scope_with_an_unprojected_key_keeps_its_paths() {
    let design = decode_fixed_span(&stored());
    let (projection, scope) = project(&design, &[300, 302]);
    assert_eq!(joint_reference(&scope), None);
    assert_eq!(
        scope.assembly_alignment().unwrap().form,
        design.scope.assembly_alignment().unwrap().form
    );
    let joint = one_joint(&projection);
    for (connector, record) in joint.connectors.iter().zip([300, 302]) {
        assert_eq!(connector.operand.container, occurrence(record));
    }
    assert_eq!(joint.connectors[0].operand.subelements, [key(301)]);
    assert!(matches!(joint.form, JointForm::Fixed { .. }));
    assert!(charges(
        &projection,
        F3dLossCode::AssemblyMotionBindingAssumed
    ));
    assert!(!charges(
        &projection,
        F3dLossCode::AssemblyConnectorOperandsAssumed
    ));
}

/// The joint record names the occurrences of the operand paths. It does not
/// bind a scope whose connector references give other operands.
#[test]
fn a_variable_reference_scope_with_carriers_does_not_bind_a_separate_joint_record() {
    for origins in [false, true] {
        let mut fixture = variable_reference_scope("283", "264", false);
        let grammar = parse(&fixture.bytes, &fixture.scope, &fixture.types).unwrap();
        let joint_at = grammar.locator_offsets[1] + grammar.stride;
        fixture.bytes[joint_at + 1..joint_at + 9].copy_from_slice(&u64::from(JOINT).to_le_bytes());
        let stored = stored();
        append_path(&mut fixture.bytes, &mut fixture.types, 40, &stored.paths[0]);
        append_path(&mut fixture.bytes, &mut fixture.types, 50, &stored.paths[1]);
        append_joint(&mut fixture.bytes, JOINT, &stored);
        fixture
            .types
            .insert(u64::from(JOINT), (JOINT_TYPE_GUID, stored.joint_version));
        if origins {
            append_joint_origin(&mut fixture, 10);
            append_joint_origin(&mut fixture, 20);
        }
        indexed_header(&mut fixture.bytes, *b"494", 200);
        let stream = native_stream(&fixture.scope.id).unwrap();
        let occurrences = carriers()
            .iter()
            .map(|occurrence| {
                let mut wire = json::to_value(occurrence).unwrap();
                wire["id"] = cadmpeg_core::json!(format!(
                    "{stream}:design-component-occurrence#{}",
                    occurrence.record_index
                ));
                json::from_value::<DesignComponentOccurrence>(wire).unwrap()
            })
            .collect::<Vec<_>>();
        let claims = super::super::separate_joint::joint_claims(
            &fixture.bytes,
            &IndexedRecordOffsets::build(&fixture.bytes),
            &fixture.types,
        );
        let (decoded, losses) = fixture.decode_with(&claims, &occurrences);
        let decoded = decoded.unwrap();
        assert_eq!(decoded.frame_sense, Some(DesignJointFrameSense::Opposed));
        assert!(fixture.valid(&decoded));
        if origins {
            assert!(decoded.joint_reference.is_none());
            assert!(decoded.operand_path_refs().is_none());
            assert_eq!(losses, [F3dLossCode::AssemblyMotionBindingAssumed.kind()]);
        } else {
            let joint = decoded.joint_reference.as_ref().unwrap();
            assert_eq!(joint.value, JOINT);
            assert!(losses.is_empty(), "{losses:?}");
        }
    }
}

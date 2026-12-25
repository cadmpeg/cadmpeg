// SPDX-License-Identifier: Apache-2.0
//! The plane of a Mirror in another component than the Mirror.

use super::*;
use crate::records::feature::owner::DesignScopeOwner;
use crate::records::recipes::DesignComponentNamingSpace;
use crate::test_support::origin_types::{component_row, origin_design_types};
use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::ops::shared::MirrorLayout;
use cadmpeg_ir::design::selection::{
    DefinitionRef, OccurrencePath, PickContext, Picked, PrincipalEntity,
};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::Storage;
use cadmpeg_ir::units::UnitVector3;

/// The plane group of a Mirror at record 30 whose sole member is 31. With
/// `placed`, it names the locators of two components.
fn plane_group(
    placed: bool,
    transform: Option<[[f64; 4]; 4]>,
    identity: Option<bool>,
) -> DesignConstructionOperandGroup {
    use crate::records::topology::construction::{
        DesignConstructionOperandFlag, DesignConstructionOperandTransform,
        DesignConstructionOperandTransformDraft,
    };
    let mut group = group(1, 30, &[31], DesignOperandRole::ROLE_0X5);
    if placed {
        group.frame.auxiliary_records = [51, 52].map(|value| Located { value, offset: 0 }).to_vec();
    }
    let transforms = transform.map(|transform| {
        DesignConstructionOperandTransform::try_new(DesignConstructionOperandTransformDraft {
            record_index: 60,
            byte_offset: 1000,
            class_tag: "277".to_owned().try_into().unwrap(),
            transform: transform.try_into().unwrap(),
            transform_offset: 1022,
            following_record_index: 61,
            following_byte_offset: 1152,
            following_class_tag: "278".to_owned().try_into().unwrap(),
        })
        .unwrap()
    });
    let flags = identity.map(|value| DesignConstructionOperandFlag {
        record_index: 60,
        byte_offset: 1000,
        class_tag: "277".to_owned().try_into().unwrap(),
        value,
        value_offset: 1022,
    });
    group
        .frame
        .try_set_trailing_transforms(transforms.into_iter().collect())
        .unwrap();
    group
        .frame
        .try_set_trailing_flags(flags.into_iter().collect())
        .unwrap();
    group
}

/// The component of the plane, turned by a quarter about x and moved by
/// (12, 0, 7) mm, in the component of the Mirror.
const RELATIVE: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 1.2],
    [0.0, 0.0, -1.0, 0.0],
    [0.0, 1.0, 0.0, 0.7],
    [0.0, 0.0, 0.0, 1.0],
];

fn near(actual: [f64; 3], expected: [f64; 3]) -> bool {
    actual
        .into_iter()
        .zip(expected)
        .all(|(actual, expected)| (actual - expected).abs() < 1.0e-9)
}

fn mirror_layout(operation: &FeatureOperation) -> &MirrorLayout {
    let FeatureOperation::Pattern(pattern) = operation else {
        panic!("expected a pattern")
    };
    let PatternLayout::Mirror(mirror) = &pattern.layout else {
        panic!("expected a mirror layout")
    };
    mirror
}

fn numbers(origin: FinitePoint3, normal: UnitVector3) -> ([f64; 3], [f64; 3]) {
    let (origin, normal) = (origin.get(), Vector3::from(normal));
    (
        [origin.x, origin.y, origin.z],
        [normal.x, normal.y, normal.z],
    )
}

/// The origin and the normal of the mirror plane.
fn mirror_plane(operation: &FeatureOperation) -> ([f64; 3], [f64; 3]) {
    let plane = mirror_layout(operation).plane.resolved.as_ref().unwrap();
    numbers(plane.origin, plane.normal)
}

fn mirror_pick(operation: &FeatureOperation) -> &Picked {
    let Some(InputReference::Picks(selection)) =
        &mirror_layout(operation).plane.inputs[0].reference
    else {
        panic!("expected a picked plane")
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("expected a named pick")
    };
    &picks.as_slice()[0]
}

/// The point and the direction that witness the pick of the mirror plane.
fn mirror_witness(operation: &FeatureOperation) -> ([f64; 3], [f64; 3]) {
    let witness = mirror_pick(operation).witness.as_ref().unwrap();
    numbers(witness.point.unwrap(), witness.direction.unwrap())
}

/// The construction of a Mirror whose plane is the work plane scope
/// `work_plane`, or else the origin plane normal to y that record 31 selects.
fn construction(
    work_plane: Option<u32>,
) -> crate::records::feature::mirror::DesignMirrorConstruction {
    crate::records::feature::mirror::DesignMirrorConstruction {
        count_record_index: 11,
        count_offset: 0,
        stitch_tolerance: None,
        seed_group_record_index: 20,
        plane_group_record_index: 30,
        seed_feature_scope_record_index: None,
        plane_scope_record_index: work_plane.map(|value| Located { value, offset: 0 }),
        plane_selection_record_index: work_plane.is_none().then_some(31),
        plane: work_plane
            .is_none()
            .then(|| {
                crate::records::feature::patterns::DesignPlane::from_parts(
                    FinitePoint3::ZERO,
                    cadmpeg_ir::units::FiniteVector3::new(Vector3::new(0.0, 1.0, 0.0)).unwrap(),
                )
            })
            .flatten(),
        plane_frame: None,
        construction_plane_scope: None,
        assumed_plane_scope: None,
        combine: None,
    }
}

fn mirror_scope(
    construction: crate::records::feature::mirror::DesignMirrorConstruction,
) -> DesignParameterScope {
    let mut scope = scope(DesignFeatureKind::Mirror);
    let DesignScopePayloadMut::Mirror(slot) = scope.payload_mut() else {
        panic!("mirror scope")
    };
    *slot = Some(construction);
    scope
}

/// f3d.md: the relative placement takes the frame of a `WorkPlane` of another
/// component into the component of the Mirror.
#[test]
fn a_mirror_work_plane_of_another_component_is_stated_in_the_mirror_s_component() {
    let own = ([5.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    let moved = ([17.0, 0.0, 7.0], [0.0, -1.0, 0.0]);
    for (group, (origin, normal), assumed) in [
        (plane_group(false, None, Some(true)), own, false),
        (plane_group(false, Some(RELATIVE), None), own, false),
        (plane_group(true, None, Some(false)), own, true),
        (plane_group(true, None, None), own, true),
        (plane_group(true, None, Some(true)), own, false),
        (plane_group(true, Some(RELATIVE), None), moved, false),
    ] {
        let stated = Document::new([mirror_scope(construction(Some(41))), work_plane(41)])
            .groups([
                super::group(0, 20, &[21], DesignOperandRole::BODIES_B),
                group,
            ])
            .stated();
        assert_eq!(
            stated.noted(F3dLossCode::FeatureMirrorWorkPlaneFrameAssumed),
            assumed
        );
        let (stated_origin, stated_normal) = mirror_plane(&stated.operation);
        assert!(near(stated_origin, origin), "{stated_origin:?}");
        assert!(near(stated_normal, normal), "{stated_normal:?}");
    }
}

/// f3d.md: the relative placement does the same for an origin plane, whose
/// frame is an assumption without it.
#[test]
fn a_placed_origin_plane_of_another_component_is_no_assumption() {
    let meta_stream = "f3d:Design/MetaStream.dat";
    let own = ([0.0; 3], [0.0, 1.0, 0.0]);
    let moved = ([12.0, 0.0, 7.0], [0.0, 0.0, 1.0]);
    for (group, (origin, normal), assumed) in [
        (plane_group(false, None, Some(true)), own, true),
        (plane_group(true, None, Some(false)), own, true),
        (plane_group(true, None, Some(true)), own, false),
        (plane_group(true, Some(RELATIVE), None), moved, false),
    ] {
        let mut document = Document::new([mirror_scope(construction(None))])
            .groups([
                super::group(0, 20, &[21], DesignOperandRole::BODIES_B),
                group,
            ])
            .entities([entity(31, 44, None)]);
        document.records.design_types = origin_design_types(meta_stream, 40);
        document
            .records
            .design_types
            .push(component_row(meta_stream, [1, 2]));
        let stated = document.stated();
        assert_eq!(
            stated.noted(F3dLossCode::FeatureMirrorOriginPlaneFrameAssumed),
            assumed
        );
        for (stated_origin, stated_normal) in [
            mirror_plane(&stated.operation),
            mirror_witness(&stated.operation),
        ] {
            assert!(near(stated_origin, origin), "{stated_origin:?}");
            assert!(near(stated_normal, normal), "{stated_normal:?}");
        }
    }
}

pub(in crate::design_v11) const ROOT_UUID: &str = "aaaaaaaa-bbbb-4ccc-8ddd-000000000001";
pub(in crate::design_v11) const PART_UUID: &str = "aaaaaaaa-bbbb-4ccc-8ddd-000000000002";
/// The XZ planes of the origins of the root component and of the part.
pub(in crate::design_v11) const ROOT_XZ: u64 = 14;
pub(in crate::design_v11) const PART_XZ: u64 = 64;

fn part() -> ProductDefinitionId {
    ProductDefinitionId::mint(format!("f3d:model:component#{PART_UUID}")).unwrap()
}

pub(in crate::design_v11) fn owner(uuid: &str) -> DesignScopeOwner {
    let id = ProductDefinitionId::mint(format!("f3d:model:component#{uuid}")).unwrap();
    DesignScopeOwner::Component(id)
}

/// A Mirror of the part, where `in_part`, or of the root component, whose plane
/// is a `WorkPlane` of the root component or else the origin plane `identity`.
/// The root component places the part at each of `places`.
fn two_components(in_part: bool, identity: Option<u64>, places: &[&str]) -> Document {
    let mut mirror = mirror_scope(construction(identity.is_none().then_some(41)));
    mirror.product_owner = Some(owner(if in_part { PART_UUID } else { ROOT_UUID }));
    let mut plane = work_plane(41);
    plane.product_owner = Some(owner(ROOT_UUID));
    let document = Document::new([mirror, plane])
        .groups([
            super::group(0, 20, &[21], DesignOperandRole::BODIES_B),
            plane_group(true, Some(RELATIVE), None),
        ])
        .entities(identity.map(|identity| entity(31, identity, None)));
    with_part(document, in_part, places)
}

/// `document` with the part, which the root component places at each of
/// `places`, and the origins of both. Its first feature belongs to the part,
/// where `in_part`, or to the root component.
pub(in crate::design_v11) fn with_part(
    document: Document,
    in_part: bool,
    places: &[&str],
) -> Document {
    let meta_stream = "f3d:Design/MetaStream.dat";
    let mut document = document.occurrences(places);
    for occurrence in &mut document.occurrences {
        occurrence.prototype = part();
    }
    document
        .definitions
        .push(ProductDefinition::new(part(), Storage::Embedded));
    document.component = in_part.then(part);
    let mut types = origin_design_types(meta_stream, 10);
    types.extend(origin_design_types(meta_stream, 60));
    types.push(component_row(meta_stream, [1, 50]));
    document.records.design_types = types;
    document.records.design_component_naming_spaces = [(1, ROOT_UUID), (50, PART_UUID)]
        .map(|(record, uuid)| DesignComponentNamingSpace {
            id: format!("{STREAM}:design-component-naming-space#{record}"),
            byte_offset: 0,
            component_record_index: record,
            context_uuid: uuid.to_owned().try_into().unwrap(),
            context_uuid_offset: 0,
            name: None,
            name_offset: None,
            body_context: None,
        })
        .into();
    document
}

pub(in crate::design_v11) fn placed_at(key: &str) -> OccurrencePath {
    [occurrence(key)].into_iter().collect()
}

pub(in crate::design_v11) fn whole(definition: ProductDefinitionId) -> DefinitionRef {
    DefinitionRef {
        definition,
        configuration: None,
    }
}

/// cadir-v11.md §5.8: a pick resolves in the component of its feature unless its
/// context names another one.
#[test]
fn the_pick_of_a_mirror_plane_states_the_component_that_holds_it() {
    let from_part = PickContext::InContext {
        assembly: whole(crate::tree::file_root_id()),
        own: Some(placed_at("part")),
        target: None,
    };
    let once: &[&str] = &["part"];
    let twice: &[&str] = &["part", "second"];
    for (in_part, identity, places, context) in [
        (true, Some(ROOT_XZ), once, Some(from_part.clone())),
        (true, Some(PART_XZ), once, None),
        (
            false,
            Some(PART_XZ),
            once,
            Some(PickContext::Occurrence(placed_at("part"))),
        ),
        (
            false,
            Some(PART_XZ),
            twice,
            Some(PickContext::Definition(whole(part()))),
        ),
        (true, None, once, Some(from_part)),
        (false, None, once, None),
    ] {
        let stated = two_components(in_part, identity, places).stated();
        let pick = mirror_pick(&stated.operation);
        let target = match identity {
            Some(_) => PickTarget::Principal {
                entity: PrincipalEntity::XzPlane,
                container: None,
            },
            None => datum(&work_plane(41)),
        };
        assert_eq!(pick.target, target, "{identity:?}");
        assert_eq!(pick.context, context, "{identity:?} {places:?}");
        if context.is_some() {
            // The resolved plane alone states the frame of the Mirror.
            assert_eq!(pick.witness, None);
            let (origin, normal) = mirror_plane(&stated.operation);
            let moved = if identity.is_some() {
                ([12.0, 0.0, 7.0], [0.0, 0.0, 1.0])
            } else {
                ([17.0, 0.0, 7.0], [0.0, -1.0, 0.0])
            };
            assert!(near(origin, moved.0), "{origin:?}");
            assert!(near(normal, moved.1), "{normal:?}");
        }
    }
}

/// f3d.md: a plane selection that binds no plane is read as the frame that it
/// stores, moved by the relative placement of the plane group.
#[test]
fn a_mirror_plane_that_is_not_bound_is_the_stored_frame_of_its_selection() {
    use crate::records::feature::mirror::DesignMirrorPlaneFrame;
    let frame = DesignMirrorPlaneFrame {
        record_index: 70,
        origin_offset: 0,
        origin: FinitePoint3::new(Point3::new(0.5, 0.0, 0.0)).unwrap(),
        u_axis: UnitVector3::X_AXIS,
        v_axis: UnitVector3::Y_AXIS,
    };
    let own = ([5.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    let moved = ([17.0, 0.0, 7.0], [0.0, -1.0, 0.0]);
    for (group, plane_frame, expected, unplaced) in [
        (
            plane_group(false, None, Some(true)),
            Some(frame),
            Some(own),
            false,
        ),
        (plane_group(true, None, None), Some(frame), Some(own), true),
        (
            plane_group(true, None, Some(true)),
            Some(frame),
            Some(own),
            false,
        ),
        (
            plane_group(true, Some(RELATIVE), None),
            Some(frame),
            Some(moved),
            false,
        ),
        (plane_group(false, None, Some(true)), None, None, false),
    ] {
        let mut construction = construction(None);
        construction.plane = None;
        construction.plane_frame = plane_frame;
        let stated = Document::new([mirror_scope(construction)])
            .groups([
                super::group(0, 20, &[21], DesignOperandRole::BODIES_B),
                group,
            ])
            .stated();
        assert_eq!(
            stated.noted(F3dLossCode::FeatureMirrorPlaneStoredFrameAssumed),
            expected.is_some()
        );
        assert_eq!(
            stated.noted(F3dLossCode::FeatureMirrorPlaneUnresolved),
            expected.is_none()
        );
        assert_eq!(
            stated.noted(F3dLossCode::FeatureMirrorWorkPlaneFrameAssumed),
            unplaced
        );
        let Some((origin, normal)) = expected else {
            assert!(mirror_layout(&stated.operation).plane.resolved.is_none());
            continue;
        };
        let (stated_origin, stated_normal) = mirror_plane(&stated.operation);
        assert!(near(stated_origin, origin), "{stated_origin:?}");
        assert!(near(stated_normal, normal), "{stated_normal:?}");
    }
}

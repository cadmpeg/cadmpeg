// SPDX-License-Identifier: Apache-2.0
//! The construction and origin entities that a sketch derivation takes as its
//! source.

use super::*;
use crate::design_v11::body::tests::mirror_plane_placement::{
    owner, placed_at, whole, with_part, PART_UUID, ROOT_UUID, ROOT_XZ,
};
use crate::design_v11::body::tests::{scope_at, work_plane, SCOPE};
use crate::design_v11::read::SoleTypes;
use crate::test_support::origin_types::origin_point_row;
use cadmpeg_ir::design::container::{Container, OrderedKind};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{PickContext, PrincipalEntity};

const PLANE: u32 = 41;
const ROOT_POINT: u32 = 9;
const PART_POINT: u32 = 59;
const PART_X: u32 = 60;

type Entity = Option<(PickTarget, Option<PickContext>)>;

fn document(in_part: bool, plane_owner: &str) -> Document {
    let mut sketch = scope_at(DesignFeatureKind::Sketch, SCOPE);
    sketch.product_owner = Some(owner(if in_part { PART_UUID } else { ROOT_UUID }));
    let mut plane = work_plane(PLANE);
    plane.product_owner = Some(owner(plane_owner));
    let mut document = with_part(Document::new([sketch, plane]), in_part, &["part"]);
    for point in [ROOT_POINT, PART_POINT] {
        document.records.design_types.push(origin_point_row(
            "f3d:Design/MetaStream.dat",
            u64::from(point),
        ));
    }
    document
}

fn entity(document: &Document, record: u32) -> Entity {
    let holder = document.id();
    let sketch = document
        .records
        .design_parameter_scopes
        .iter()
        .find(|scope| scope.record_index == SCOPE)
        .expect("the sketch");
    document.with_read(|read, _, _| {
        read.datum_entity(
            (&holder, sketch),
            record,
            document.component.as_ref(),
            &mut SoleTypes::default(),
        )
    })
}

fn principal(entity: PrincipalEntity) -> PickTarget {
    PickTarget::Principal {
        entity,
        container: None,
    }
}

/// cadir-v11.md §5.8: a pick resolves in the component of its feature unless its
/// context names another one.
#[test]
fn an_origin_entity_states_the_component_that_holds_it() {
    let in_part = PickContext::Occurrence(placed_at("part"));
    let from_part = PickContext::InContext {
        assembly: whole(crate::tree::file_root_id()),
        own: Some(placed_at("part")),
        target: None,
    };
    let root_xz = u32::try_from(ROOT_XZ).unwrap();
    for (inside, record, named, context) in [
        (false, root_xz, PrincipalEntity::XzPlane, None),
        (true, root_xz, PrincipalEntity::XzPlane, Some(from_part)),
        (false, PART_X, PrincipalEntity::XAxis, Some(in_part.clone())),
        (true, PART_X, PrincipalEntity::XAxis, None),
        (false, ROOT_POINT, PrincipalEntity::Origin, None),
        (false, PART_POINT, PrincipalEntity::Origin, Some(in_part)),
    ] {
        assert_eq!(
            entity(&document(inside, ROOT_UUID), record),
            Some((principal(named), context)),
            "{inside} {record}"
        );
    }
}

#[test]
fn a_work_plane_before_the_sketch_is_a_source_and_a_later_one_is_none() {
    for (plane_owner, context) in [
        (ROOT_UUID, None),
        (PART_UUID, Some(PickContext::Occurrence(placed_at("part")))),
    ] {
        for plane_first in [true, false] {
            let mut document = document(false, plane_owner);
            let mut members = document
                .records
                .design_parameter_scopes
                .iter()
                .map(|scope| Member::Feature(crate::record_ids::neutral_feature_id(scope)))
                .collect::<Vec<_>>();
            if plane_first {
                members.reverse();
            }
            document.ir.design.containers = vec![Container::Ordered {
                id: ContainerId::mint("synthetic:test:container#1").unwrap(),
                name: None,
                kind: OrderedKind::Timeline,
                members,
                folders: Vec::new(),
                rollback: None,
                placement: None,
            }];
            let found = entity(&document, PLANE - 1);
            if plane_first {
                let (target, held) = found.expect("the work plane");
                assert!(matches!(target, PickTarget::Datum { part: None, .. }));
                assert_eq!(held, context);
            } else {
                assert_eq!(found, None);
            }
        }
    }
}

#[test]
fn a_work_plane_of_the_document_is_in_the_root_component() {
    let mut document = document(false, ROOT_UUID);
    document.records.design_parameter_scopes[1].product_owner =
        Some(cadmpeg_f3d_native::records::feature::owner::DesignScopeOwner::Document);
    let (_, context) = entity(&document, PLANE - 1).expect("the work plane");
    assert_eq!(context, None);
}

#[test]
fn an_origin_entity_of_the_root_component_is_in_the_scope_that_the_sketch_resolves_in() {
    let root_xz = u32::try_from(ROOT_XZ).unwrap();
    let named = Some((principal(PrincipalEntity::XzPlane), None));

    let mut of_document = document(false, ROOT_UUID);
    of_document.records.design_parameter_scopes[0].product_owner =
        Some(cadmpeg_f3d_native::records::feature::owner::DesignScopeOwner::Document);
    assert_eq!(entity(&of_document, root_xz), named);
    let point = Some((principal(PrincipalEntity::Origin), None));
    assert_eq!(entity(&of_document, ROOT_POINT), point);

    // A feature of an archive member states no component.
    let mut of_member = document(true, ROOT_UUID);
    of_member.component = None;
    assert_eq!(entity(&of_member, root_xz), named);
}

#[test]
fn a_work_axis_and_a_work_point_are_sources() {
    const DATUM: u32 = 46;
    for kind in [DesignFeatureKind::WorkAxis, DesignFeatureKind::WorkPoint] {
        let mut document = document(false, ROOT_UUID);
        let mut datum = scope_at(kind, DATUM);
        datum.product_owner = Some(owner(ROOT_UUID));
        let feature = crate::record_ids::neutral_feature_id(&datum);
        document.records.design_parameter_scopes.push(datum);
        let target = PickTarget::Datum {
            feature,
            part: None,
        };
        assert_eq!(entity(&document, DATUM - 1), Some((target, None)));
    }
}

#[test]
fn a_record_of_no_construction_or_origin_entity_is_no_source() {
    assert_eq!(entity(&document(false, ROOT_UUID), 900), None);

    let mut document = document(false, ROOT_UUID);
    let points = document.records.design_types.len() - 2;
    document.records.design_types[points].set_version(1);
    assert_eq!(entity(&document, ROOT_POINT), None);
    assert!(entity(&document, PART_POINT).is_some());
}

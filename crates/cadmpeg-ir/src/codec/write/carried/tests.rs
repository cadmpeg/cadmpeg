// SPDX-License-Identifier: Apache-2.0

use super::{EntityLocation, FindingLocator};
use crate::examples::unit_cube;
use crate::ids::Identity;
use crate::report::check::{Check, Finding};
use crate::report::Severity;
use crate::schema::{EntityKind, EntitySchema};
use crate::{CadIr, NativeRecord};

const NATIVE_ID: &str = "f3d:test:asm-history#0";

fn finding(entity: Option<&str>, related: &[&str], message: &str) -> Finding {
    Finding {
        related: related.iter().map(|id| (*id).to_owned()).collect(),
        entity: entity.map(str::to_owned),
        ..Finding::new(
            Check::ReferentialIntegrity,
            crate::rule_name!("test.fixture-reference"),
            Severity::Error,
            message.into(),
        )
    }
}

fn insert_native(ir: &mut CadIr, format: &str, ids: &[&str]) {
    ir.native
        .namespace_any_mut(crate::design::names::CodecId::new(format).expect("a codec id"))
        .arenas_mut()
        .insert(
            cadmpeg_core::nonblank_literal!("asm_histories"),
            ids.iter()
                .map(|id| {
                    NativeRecord::new(
                        Identity::new(*id).expect("valid identity"),
                        serde_json::Map::default(),
                    )
                    .expect("valid native identity")
                })
                .collect(),
        );
    ir.finalize();
}

#[test]
fn no_entity_is_unlocated_even_with_a_resolving_related_id() {
    let ir = unit_cube().expect("valid cube");
    let finding = finding(
        None,
        &[ir.geometry.faces[0].identity()],
        "invalid reference",
    );
    let locator = FindingLocator::new(&ir, [&finding]);
    assert_eq!(locator.scope(&finding), None);
}

#[test]
fn native_related_id_resolves_a_face() {
    let mut ir = unit_cube().expect("valid cube");
    insert_native(&mut ir, "f3d", &[NATIVE_ID]);
    let finding = finding(
        Some(NATIVE_ID),
        &[ir.geometry.faces[0].identity()],
        &format!("invalid reference `{}`.", ir.geometry.faces[0].identity()),
    );
    let locator = FindingLocator::new(&ir, [&finding]);
    assert_eq!(
        locator.scope(&finding),
        Some(vec![
            EntityLocation::Native("f3d"),
            EntityLocation::Model(EntityKind::Face),
        ])
    );
}

#[test]
fn unresolved_related_ids_are_ignored() {
    let ir = unit_cube().expect("valid cube");
    let finding = finding(
        Some(ir.geometry.faces[0].identity()),
        &["test:model:surface#missing"],
        "unresolved typed reference test:model:surface#missing ordinary:word #fragment",
    );
    let locator = FindingLocator::new(&ir, [&finding]);
    assert_eq!(
        locator.scope(&finding),
        Some(vec![EntityLocation::Model(EntityKind::Face)])
    );
}

#[test]
fn duplicate_identities_keep_each_distinct_location_once() {
    let mut ir = unit_cube().expect("valid cube");
    let face = ir.geometry.faces[0].clone();
    let id = face.identity().to_owned();
    ir.geometry.faces.push(face);
    insert_native(&mut ir, "f3d", &[&id, &id]);
    insert_native(&mut ir, "step", &[&id]);
    let finding = finding(Some(&id), &[&id, &id], &format!("{id} `{id}`."));
    let locator = FindingLocator::new(&ir, [&finding]);
    assert_eq!(
        locator.scope(&finding),
        Some(vec![
            EntityLocation::Model(EntityKind::Face),
            EntityLocation::Native("f3d"),
            EntityLocation::Native("step"),
        ])
    );
}

#[test]
fn distinct_related_ids_resolve_exactly() {
    let mut ir = CadIr::empty();
    insert_native(&mut ir, "f3d", &[NATIVE_ID, "test:native:record#target."]);
    insert_native(&mut ir, "step", &["test:native:record#target"]);
    let finding = finding(
        Some(NATIVE_ID),
        &["test:native:record#target.", "test:native:record#target"],
        "test:native:record#target.",
    );
    let locator = FindingLocator::new(&ir, [&finding]);
    assert_eq!(
        locator.scope(&finding),
        Some(vec![
            EntityLocation::Native("f3d"),
            EntityLocation::Native("step"),
        ])
    );
}

#[test]
fn message_only_identity_is_not_located() {
    let mut ir = unit_cube().expect("valid cube");
    insert_native(&mut ir, "f3d", &[NATIVE_ID]);
    let finding = finding(Some(NATIVE_ID), &[], ir.geometry.faces[0].identity());
    let locator = FindingLocator::new(&ir, [&finding]);
    assert_eq!(
        locator.scope(&finding),
        Some(vec![EntityLocation::Native("f3d")])
    );
}

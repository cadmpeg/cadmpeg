// SPDX-License-Identifier: Apache-2.0
//! The records of the documents.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::arenas::home::EntityRewrite;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::configuration::{DesignConfiguration, OccurrenceOverride, Overrides};
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::nested_override::NestedOverride;
use cadmpeg_ir::design::ops::assembly::Place;
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{CadIr, ExternalDocument};

use super::{body, configuration, definition, occurrence, occurrence_path};
use crate::ids::mint;
use crate::model::translate;
use crate::polyhedron::{box_faces, polyhedron};

struct Named<'c> {
    ctx: &'c DecodeContext<'c>,
    key: &'c str,
}

impl EntityRewrite for Named<'_> {
    type Error = CodecError;

    fn rewrite<T: RewriteIdentities>(&mut self, entity: T) -> Result<T, CodecError> {
        let scope = format!("test:{}:", self.key);
        let mut map =
            IdentityMap::new(|id: &str| Ok(id.replacen("synthetic:polyhedron:", &scope, 1)));
        let entity = entity.rewrite_identities(self.ctx, &mut map)?;
        map.finish()?;
        Ok(entity)
    }
}

/// Adds the body `key`, a box of 10 by 20 by `height` mm with one corner at
/// the origin.
pub(super) fn add_box(geometry: &mut Topology, key: &str, height: f64) {
    let corners = [0.0, height]
        .into_iter()
        .flat_map(|z| [[0.0, 0.0], [10.0, 0.0], [10.0, 20.0], [0.0, 20.0]].map(|[x, y]| [x, y, z]))
        .collect::<Vec<_>>();
    let faces = box_faces([0, 1, 2, 3, 4, 5, 6, 7]);
    let solid = polyhedron(&corners, &faces.each_ref().map(<[usize; 4]>::as_slice)).expect("a box");
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    geometry
        .extend_rewritten(solid.geometry, &mut Named { ctx: &ctx, key })
        .expect("name the box");
}

fn push_definition(ir: &mut CadIr, key: &str, kind: ProductDefinitionKind, storage: Storage) {
    ir.model.product_definitions.push(ProductDefinition {
        kind: Some(kind),
        label: Some(key.to_owned()),
        ..ProductDefinition::new(definition(key), storage)
    });
}

/// Adds the part `key`, which holds the body `key`.
pub(super) fn add_part(ir: &mut CadIr, key: &str, height: f64) {
    add_box(&mut ir.geometry, key, height);
    push_definition(ir, key, ProductDefinitionKind::Part, Storage::Embedded);
    definition_mut(ir, key).bodies.push(body(key));
}

/// Adds the sub-assembly `key`, which holds nothing.
pub(super) fn add_assembly(ir: &mut CadIr, key: &str) {
    push_definition(ir, key, ProductDefinitionKind::Assembly, Storage::Embedded);
}

/// Places `prototype` in `owner`, as the occurrence `key`.
pub(super) fn place(
    ir: &mut CadIr,
    owner: &str,
    key: &str,
    prototype: &str,
    at: impl Into<Option<Transform>>,
) {
    let record = Occurrence::new(occurrence(key), definition(prototype), at.into());
    definition_mut(ir, owner)
        .occurrences
        .push(record.id.clone());
    ir.model.occurrences.push(record);
}

fn bare_root() -> CadIr {
    let mut ir = CadIr::empty();
    push_definition(
        &mut ir,
        "root",
        ProductDefinitionKind::Assembly,
        Storage::File {
            document: ExternalDocument::default(),
            source: None,
        },
    );
    add_part(&mut ir, "short", 10.0);
    add_part(&mut ir, "tall", 20.0);
    ir
}

/// The root places `short-1` at the origin and `tall-1` at x = 40 mm.
pub(super) fn two_parts() -> CadIr {
    let mut ir = bare_root();
    place(
        &mut ir,
        "root",
        "short-1",
        "short",
        translate(0.0, 0.0, 0.0),
    );
    place(&mut ir, "root", "tall-1", "tall", translate(40.0, 0.0, 0.0));
    ir
}

/// The root places the sub-assembly `arm` as each of `arms`.
pub(super) fn arms(arms: &[(&str, Transform)]) -> CadIr {
    let mut ir = bare_root();
    add_assembly(&mut ir, "arm");
    place(
        &mut ir,
        "arm",
        "arm.short",
        "short",
        translate(0.0, 0.0, 0.0),
    );
    place(
        &mut ir,
        "arm",
        "arm.tall",
        "tall",
        translate(40.0, 0.0, 0.0),
    );
    for (key, at) in arms {
        place(&mut ir, "root", key, "arm", *at);
    }
    ir
}

/// `ir` with its records in order, where the bodies of each scope that none of
/// its current states holds are its unproduced ones.
pub(super) fn finished(mut ir: CadIr) -> CadIr {
    ir.finalize();
    for at in 0..ir.design.scopes.len() {
        let unproduced = ir.unproduced_bodies(&ir.design.scopes[at]);
        ir.design.scopes[at].unproduced = unproduced;
    }
    ir
}

pub(super) fn definition_mut<'a>(ir: &'a mut CadIr, key: &str) -> &'a mut ProductDefinition {
    let id = definition(key);
    ir.model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.id == id)
        .expect("a definition of the document")
}

pub(super) fn occurrence_mut<'a>(ir: &'a mut CadIr, key: &str) -> &'a mut Occurrence {
    let id = occurrence(key);
    ir.model
        .occurrences
        .iter_mut()
        .find(|occurrence| occurrence.id == id)
        .expect("an occurrence of the document")
}

/// Adds the configuration `key` of the scope of `owner`, which inherits from
/// `parent` and overrides the occurrences that `overrides` names.
pub(super) fn add_configuration(
    ir: &mut CadIr,
    owner: &str,
    key: &str,
    parent: Option<&str>,
    overrides: Vec<(&str, OccurrenceOverride)>,
) {
    ir.scope_entry(&definition(owner));
    ir.design.configurations.push(DesignConfiguration {
        name: NonBlankString::new(key.to_owned()),
        parent: parent.map(configuration),
        ..DesignConfiguration::new(configuration(key), definition(owner), overriding(overrides))
    });
}

pub(super) fn overriding(occurrences: Vec<(&str, OccurrenceOverride)>) -> Overrides {
    Overrides {
        occurrences: occurrences
            .into_iter()
            .map(|(key, state)| (occurrence(key), state))
            .collect(),
        ..Overrides::default()
    }
}

/// Puts the configuration `key` in force in the scope of `owner`.
pub(super) fn activate(ir: &mut CadIr, owner: &str, key: &str) {
    ir.scope_entry(&definition(owner)).active_configuration = Some(configuration(key));
}

pub(super) fn suppressed(suppressed: bool) -> OccurrenceOverride {
    OccurrenceOverride {
        suppressed: Some(suppressed),
        ..OccurrenceOverride::default()
    }
}

pub(super) fn moved(at: Transform) -> OccurrenceOverride {
    OccurrenceOverride {
        transform: Some(at),
        ..OccurrenceOverride::default()
    }
}

pub(super) fn nested(path: &[&str], at: Transform) -> NestedOverride {
    NestedOverride {
        transform: Some(at),
        ..NestedOverride::new(occurrence_path(path))
    }
}

/// Adds the timeline of the root's scope, whose one feature places
/// `occurrence` and stands before the end of the rollback, with the state
/// after it as the current one. That state holds every body.
pub(super) fn add_built_timeline(ir: &mut CadIr, placed: &str) -> Position {
    let feature = crate::design::feature_id("place");
    let member = Member::Feature(feature.clone());
    let timeline: cadmpeg_ir::design::ids::ContainerId = mint("test:product:container#timeline");
    ir.design.features.push(crate::design::bare_feature(
        feature,
        FeatureOperation::Place(Box::new(Place::new(occurrence(placed)))),
    ));
    ir.design.containers.push(Container::Ordered {
        id: timeline.clone(),
        name: None,
        kind: OrderedKind::Timeline,
        members: vec![member.clone()],
        folders: Vec::new(),
        rollback: Some(Rollback::End),
        placement: None,
    });
    let bodies = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect();
    let at = Position::After(member);
    let scope = ir.scope_entry(&definition("root"));
    scope.roots.push(timeline);
    scope.current.push(CurrentState {
        bodies,
        ..CurrentState::new(at.clone(), EvaluationStatus::Current)
    });
    at
}

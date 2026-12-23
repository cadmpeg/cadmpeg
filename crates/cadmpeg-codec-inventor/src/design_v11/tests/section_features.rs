// SPDX-License-Identifier: Apache-2.0
//! Fixtures that the Loft and Sweep projection tests share.

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::selection::{OrderedSelection, PickTarget, Picks};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::design::PmDcParameter;
use crate::design_v11::Reads;
use crate::feature::loft_sweep::ResolvedSelection;
use crate::feature::node::{Node, NodeKind, Nodes};
use crate::feature::{
    FeatureInventory, PmDcFeature, PmDcFeatureEnumFamily, PmDcFeatureProperty,
    PmDcFeaturePropertyKind,
};
use crate::pmdc::{PmDcReference, PmDcReferenceList};
use crate::test_support::design_node;
use crate::test_support::reference_list::counted_list;

pub(in crate::design_v11) fn reference(ordinal: u32) -> PmDcReference {
    PmDcReference::from_packed(0x8000_0000 | (ordinal + 1))
}

pub(in crate::design_v11) fn list(ordinals: &[u32]) -> PmDcReferenceList {
    counted_list(
        2,
        ordinals.iter().map(|ordinal| reference(*ordinal)).collect(),
    )
}

pub(in crate::design_v11) fn enumeration(
    family: PmDcFeatureEnumFamily,
    type_value: i16,
    value: u16,
) -> PmDcFeaturePropertyKind {
    PmDcFeaturePropertyKind::Enumeration {
        family,
        type_value,
        value,
    }
}

pub(in crate::design_v11) fn prop_mut(
    properties: &mut [PmDcFeatureProperty],
    ordinal: u32,
) -> &mut PmDcFeatureProperty {
    properties
        .iter_mut()
        .find(|record| record.identity.record_ordinal == ordinal)
        .expect("property ordinal")
}

pub(in crate::design_v11) fn set_enum(
    properties: &mut [PmDcFeatureProperty],
    ordinal: u32,
    family: PmDcFeatureEnumFamily,
    type_value: i16,
    value: u16,
) {
    prop_mut(properties, ordinal)
        .edit(|record| record.kind = enumeration(family, type_value, value));
}

pub(in crate::design_v11) fn property_at(
    properties: &[PmDcFeatureProperty],
    ordinal: u32,
) -> Option<&PmDcFeatureProperty> {
    properties
        .iter()
        .find(|record| record.identity.record_ordinal == ordinal)
}

pub(in crate::design_v11) fn lookup<'a>(
    properties: &'a [PmDcFeatureProperty],
) -> impl Fn(u32) -> Option<&'a PmDcFeatureProperty> {
    move |ordinal| property_at(properties, ordinal)
}

/// The history node of `source` as a feature of the family `family`.
pub(in crate::design_v11) fn family_node(source: &PmDcFeature, family: &str) -> Node {
    Node {
        id: crate::feature::history_feature_id(&source.identity).expect("feature id"),
        record: source.id(),
        name: None,
        kind: NodeKind::Feature(family.to_owned()),
        ..design_node("source", 0)
    }
}

/// The projection of one feature family over a part.
pub(in crate::design_v11) type Projector = fn(
    &DecodeContext<'_>,
    &mut CadIr,
    &FeatureInventory,
    &[PmDcParameter],
    Reads<'_>,
    &BTreeMap<String, ResolvedSelection>,
    &mut Vec<LossNote>,
) -> Result<(), CodecError>;

/// Projects `source` with its `properties` and the selections that `resolve`
/// returns, as the one history node of the family `family`. Returns the feature
/// of that node and the losses of the part.
pub(in crate::design_v11) fn project_one_feature(
    project: Projector,
    family: &str,
    source: PmDcFeature,
    properties: Vec<PmDcFeatureProperty>,
    resolve: impl FnOnce(&FeatureInventory) -> BTreeMap<String, ResolvedSelection>,
) -> (Feature, Vec<LossNote>) {
    let node = family_node(&source, family);
    let nodes = [node.clone()];
    let reads = Reads {
        nodes: Nodes {
            nodes: &nodes,
            operations: &crate::feature::operation::NO_OPERATIONS,
        },
        ..Reads::EMPTY
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    let mut ir = crate::test_support::root_part_ir();
    let mut losses = Vec::new();
    crate::design_v11::project_history(&ctx, &mut ir, reads, false, &mut losses).expect("history");
    let mut inventory = FeatureInventory::default();
    inventory.features.push(source);
    inventory.properties.extend(properties);
    let selections = resolve(&inventory);
    project(
        &ctx,
        &mut ir,
        &inventory,
        &[],
        reads,
        &selections,
        &mut losses,
    )
    .expect("partial projection");
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.id == node.id)
        .expect("part feature")
        .clone();
    (feature, losses)
}

/// Whether every pick of `selection` names a sketch entity.
pub(in crate::design_v11) fn names_sketch_entities(selection: &OrderedSelection) -> bool {
    match &selection.picks {
        Picks::Named(members) => members
            .as_slice()
            .iter()
            .all(|pick| matches!(&pick.target, PickTarget::SketchEntity(_))),
        _ => false,
    }
}

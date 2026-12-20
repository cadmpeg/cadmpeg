// SPDX-License-Identifier: Apache-2.0
//! The projection of the assembly's own features into history features of the
//! assembly's scope.
//!
//! A joined feature item projects as a feature of the root assembly's scope
//! whose operation states its kind's family unresolved and whose participants
//! are the occurrences its participant paths name, under the instances
//! effect. The construction inputs of the feature stay in the native records:
//! its property records resolve to kernel entity links of the kernel carrier
//! the design segment embeds and to geometry of the referenced parts, which
//! the decoder does not read, and no stored solid of the document states the
//! participant's body before the feature, so the operation's effect is not
//! checked. An item that fails a gate stays in the native records.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::container::{Container, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId};
use cadmpeg_ir::design::ops::assembly::{AssemblyContext, ContextEffect};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{
    Anchor, Members, OccurrencePath, PathStep, PickContext, PickTarget, Picked, Picks,
    SetSelection, StepRef,
};
use cadmpeg_ir::ids::{Identity, IdentityKey, OccurrenceId};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::decode::Coverage;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::assembly::features::{FeatureJoins, FeatureKind, Joined, Rejection};
use crate::loss::InventorLossCode;

/// The most examples a loss note lists.
// resource-cap: MAX_LOSS_EXAMPLES = 4
const MAX_LOSS_EXAMPLES: usize = 3;

/// The counts of one document's feature projection, for the coverage report.
#[derive(Debug, Default)]
pub(crate) struct FeatureCounts {
    /// The feature item records seen, parsed or not.
    pub(crate) items: usize,
    /// The items projected as history features.
    pub(crate) projected: usize,
    /// The projected items of each kind.
    pub(crate) extrusions: usize,
    pub(crate) revolutions: usize,
    pub(crate) holes: usize,
    pub(crate) fillets: usize,
    pub(crate) chamfers: usize,
}

impl FeatureCounts {
    /// Records the counts in the decode coverage.
    pub(crate) fn record(&self, coverage: &mut Coverage) {
        coverage.record(crate::coverage::ASSEMBLY_FEATURE_ITEMS, self.items);
        coverage.record(
            crate::coverage::ASSEMBLY_FEATURES_TRANSFERRED,
            self.projected,
        );
        coverage.record(
            crate::coverage::ASSEMBLY_FEATURE_EXTRUSIONS,
            self.extrusions,
        );
        coverage.record(
            crate::coverage::ASSEMBLY_FEATURE_REVOLUTIONS,
            self.revolutions,
        );
        coverage.record(crate::coverage::ASSEMBLY_FEATURE_HOLES, self.holes);
        coverage.record(crate::coverage::ASSEMBLY_FEATURE_FILLETS, self.fillets);
        coverage.record(crate::coverage::ASSEMBLY_FEATURE_CHAMFERS, self.chamfers);
    }
}

/// The occurrences of the model by their numeric occurrence id. An id more
/// than one occurrence carries selects nothing.
type OccurrenceIndex = HashMap<u32, Option<OccurrenceId>>;

/// Projects the joined feature items of a document as history features of
/// the root assembly's scope, and charges the losses of the records that
/// stay native.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    joins: &FeatureJoins,
    losses: &mut Vec<LossNote>,
) -> Result<FeatureCounts, CodecError> {
    let mut counts = FeatureCounts {
        items: joins.items,
        ..FeatureCounts::default()
    };
    let mut rejected = joins.rejected.clone();
    let root = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root());
    let mut features = Vec::new();
    if let Some(root) = root {
        let transferred: HashSet<OccurrenceId> = root.occurrences.iter().cloned().collect();
        let occurrences = occurrence_index(ir);
        for joined in &joins.joined {
            let mut participants = Vec::new();
            let mut missing = false;
            for step in &joined.participants {
                match occurrences.get(step) {
                    Some(Some(id)) if transferred.contains(id) => {
                        if !participants.contains(id) {
                            participants.push(id.clone());
                        }
                    }
                    _ => {
                        missing = true;
                        break;
                    }
                }
            }
            if missing || participants.is_empty() {
                rejected.push((joined.identity.clone(), Rejection::Occurrence));
                continue;
            }
            let feature = feature(joined, participants)?;
            ctx.charge_entities(1, "project Inventor assembly feature")?;
            match joined.kind {
                FeatureKind::Extrusion => counts.extrusions += 1,
                FeatureKind::Revolution => counts.revolutions += 1,
                FeatureKind::Hole => counts.holes += 1,
                FeatureKind::Fillet => counts.fillets += 1,
                FeatureKind::Chamfer => counts.chamfers += 1,
            }
            counts.projected += 1;
            features.push(feature);
        }
    } else {
        for joined in &joins.joined {
            rejected.push((joined.identity.clone(), Rejection::Occurrence));
        }
    }
    charge_rejections(&rejected, losses);
    if counts.projected != 0 {
        losses.push(
            InventorLossCode::AssemblyFeatureOperandsNative.note(format!(
                "Projected {} Inventor assembly feature(s) as history features with their \
             participants; their construction inputs stay in the native records: the profile, \
             extent, position, and edge records resolve to kernel entity links of the kernel \
             carrier the design segment embeds and to geometry of the referenced parts, which \
             the decoder does not read. Kinds: {} extrusion(s), {} revolution(s), {} hole(s), \
             {} fillet(s), {} chamfer(s).",
                counts.projected,
                counts.extrusions,
                counts.revolutions,
                counts.holes,
                counts.fillets,
                counts.chamfers
            )),
        );
    }
    if features.is_empty() {
        return Ok(counts);
    }
    let Some(root) = root else {
        return Ok(counts);
    };
    let root_id = root.id.clone();
    let scope_index = match ir
        .design
        .scopes
        .iter()
        .position(|scope| scope.definition == root_id)
    {
        Some(index) => index,
        None => {
            let Some(scope) = super::scope_for(ir, &BTreeSet::new(), true)? else {
                return Ok(counts);
            };
            ctx.charge_entities(1, "project Inventor assembly design scope")?;
            ir.design.scopes.push(scope);
            ir.design.scopes.len() - 1
        }
    };
    features.sort_by(|a, b| a.id.cmp(&b.id));
    let group = ContainerId::from(Identity::compose(
        &cadmpeg_ir::identity_namespace!("inventor", "design", "container"),
        cadmpeg_ir::identity_key!("features"),
    ));
    ctx.charge_entities(1, "project Inventor assembly feature group")?;
    ir.design.containers.push(Container::Unordered {
        name: None,
        id: group.clone(),
        kind: UnorderedKind::Group,
        members: features
            .iter()
            .map(|feature| Member::Feature(feature.id.clone()))
            .collect(),
    });
    ir.design.features.extend(features);
    let roots = &mut ir.design.scopes[scope_index].roots;
    if !roots.contains(&group) {
        roots.push(group);
    }
    Ok(counts)
}

/// Charges the loss of the items that stay native, by reason.
fn charge_rejections(
    rejected: &[(crate::record_identity::RecordIdentity, Rejection)],
    losses: &mut Vec<LossNote>,
) {
    if rejected.is_empty() {
        return;
    }
    let mut holder = 0usize;
    let mut node = 0usize;
    let mut participants = 0usize;
    let mut occurrence = 0usize;
    let mut examples: Vec<String> = Vec::new();
    for (identity, reason) in rejected {
        match reason {
            Rejection::Holder => holder += 1,
            Rejection::Node => node += 1,
            Rejection::Participants => participants += 1,
            Rejection::Occurrence => occurrence += 1,
        }
        if examples.len() < MAX_LOSS_EXAMPLES {
            examples.push(format!(
                "inventor:pmdc:assembly-feature-item#{}-{}",
                identity.segment_token, identity.record_ordinal
            ));
        }
    }
    losses.push(InventorLossCode::AssemblyFeatureNative.note(format!(
        "Retained {} Inventor assembly feature item record(s) as native records: {holder} \
         item(s) whose holder node did not join, {node} whose feature nodes did not join or \
         classify to one kind, {participants} whose participants did not join, and {occurrence} \
         whose participants name an occurrence the decode does not transfer; first: {}",
        rejected.len(),
        examples.join("; ")
    )));
}

/// The occurrences of the model by numeric occurrence id.
fn occurrence_index(ir: &CadIr) -> OccurrenceIndex {
    let mut index = HashMap::new();
    for occurrence in &ir.model.occurrences {
        let Some(key) = occurrence
            .id
            .as_str()
            .strip_prefix("inventor:assembly:instance#")
        else {
            continue;
        };
        let Ok(id) = key.parse::<u32>() else {
            continue;
        };
        index
            .entry(id)
            .and_modify(|entry| *entry = None)
            .or_insert_with(|| Some(occurrence.id.clone()));
    }
    index
}

/// Builds the history feature of one joined item: its kind's family as an
/// unresolved operation that keeps the item's flags and number as native
/// options, and its participants as component picks through their occurrence
/// paths under the instances effect.
fn feature(joined: &Joined, participants: Vec<OccurrenceId>) -> Result<Feature, CodecError> {
    let key = IdentityKey::try_new(format!(
        "{}-{}",
        joined.identity.segment_token, joined.identity.record_ordinal
    ))
    .map_err(CodecError::malformed)?;
    let picks = participants
        .into_iter()
        .map(|occurrence| Picked {
            target: PickTarget::Component,
            context: Some(PickContext::Occurrence(OccurrencePath(vec![PathStep {
                occurrence: StepRef::Occurrence(occurrence),
                configuration: None,
            }]))),
            native: None,
            domain: None,
            witness: None,
            resolved: None,
            resolution: None,
        })
        .collect::<Vec<_>>();
    let members = Members::new(picks).map_err(CodecError::malformed)?;
    let selection = SetSelection {
        at: Anchor::Current,
        picks: Picks::Named(members),
        native: None,
    };
    let mut context = BTreeMap::new();
    context.insert(Some(ContextEffect::Instances), selection);
    let family = match joined.kind {
        FeatureKind::Extrusion => OperationFamily::Extrude,
        FeatureKind::Revolution => OperationFamily::Revolve,
        FeatureKind::Hole => OperationFamily::Hole,
        FeatureKind::Fillet => OperationFamily::Fillet,
        FeatureKind::Chamfer => OperationFamily::Chamfer,
    };
    Ok(Feature {
        id: FeatureId::compose(
            &cadmpeg_ir::identity_namespace!("inventor", "design", "feature"),
            key,
        ),
        name: None,
        suppressed: None,
        definition: FeatureDefinition {
            operation: FeatureOperation::Unresolved {
                family,
                native_options: NativeOptions::from([
                    (
                        cadmpeg_ir::codec_name!("inventor:feature-item-flags"),
                        NativeOption::Integer(Dimension::Literal(i64::from(joined.flags))),
                    ),
                    (
                        cadmpeg_ir::codec_name!("inventor:feature-item-number"),
                        NativeOption::Integer(Dimension::Literal(i64::from(joined.number))),
                    ),
                ]),
                source_settings: NativeOptions::new(),
            },
            assembly: Some(AssemblyContext {
                participants: context,
            }),
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        native_ref: native_record_id(format!(
            "inventor:pmdc:assembly-feature-item#{}-{}",
            joined.identity.segment_token, joined.identity.record_ordinal
        )),
        unstated: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
    use cadmpeg_ir::ids::ProductDefinitionId;
    use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
    use cadmpeg_ir::transform::Transform;

    use crate::record_identity::{RecordIdentity, RecordTypeId};

    /// The root assembly with two placed occurrences of one embedded part.
    fn assembly_ir() -> CadIr {
        let mut ir = crate::test_support::root_part_ir();
        crate::test_support::hold_native_record(
            &mut ir,
            "inventor:pmdc:assembly-feature-item#t-13",
        );
        ir.model.product_definitions[0].kind = Some(ProductDefinitionKind::Assembly);
        let prototype =
            ProductDefinitionId::mint("inventor:product:definition#part").expect("prototype");
        ir.model
            .product_definitions
            .push(ProductDefinition::new(prototype.clone(), Storage::Embedded));
        for id in [1u32, 2] {
            let occurrence = OccurrenceId::compose(
                &cadmpeg_ir::identity_namespace!("inventor", "assembly", "instance"),
                id,
            );
            ir.model.product_definitions[0]
                .occurrences
                .push(occurrence.clone());
            ir.model.occurrences.push(Occurrence::new(
                occurrence,
                prototype.clone(),
                Some(Transform::identity()),
            ));
        }
        ir
    }

    /// A joined item of `kind` on the numeric occurrence ids `participants`.
    fn joined_item(kind: FeatureKind, participants: Vec<u32>) -> Joined {
        Joined {
            identity: RecordIdentity {
                segment_token: IdentityKey::try_new("t").expect("segment token"),
                record_ordinal: 13,
                type_id: RecordTypeId::from_bytes(crate::design::ASSEMBLY_FEATURE_ITEM_TYPE),
            },
            flags: 0x20,
            number: 7,
            kind,
            participants,
        }
    }

    fn design_errors(ir: &CadIr) -> Vec<String> {
        cadmpeg_ir::validate::validate_neutral(ir)
            .expect("validation")
            .findings
            .into_iter()
            .filter(|finding| {
                finding.check == cadmpeg_ir::report::check::Check::Design
                    && finding.severity == cadmpeg_ir::report::Severity::Error
            })
            .map(|finding| finding.message)
            .collect()
    }

    #[test]
    fn a_joined_hole_projects_an_unresolved_feature_on_its_participants() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let mut ir = assembly_ir();
        let joins = FeatureJoins {
            joined: vec![joined_item(FeatureKind::Hole, vec![1, 2])],
            rejected: Vec::new(),
            items: 1,
        };
        let mut losses = Vec::new();
        let counts = project(&ctx, &mut ir, &joins, &mut losses).expect("projection");
        assert_eq!(counts.items, 1);
        assert_eq!(counts.projected, 1);
        assert_eq!(counts.holes, 1);
        assert_eq!(ir.design.features.len(), 1);
        let feature = &ir.design.features[0];
        let FeatureOperation::Unresolved {
            family,
            native_options,
            ..
        } = &feature.definition.operation
        else {
            panic!("unresolved operation expected")
        };
        assert_eq!(*family, OperationFamily::Hole);
        assert_eq!(native_options.len(), 2);
        let assembly = feature
            .definition
            .assembly
            .as_ref()
            .expect("assembly context");
        let selection = assembly
            .participants
            .get(&Some(ContextEffect::Instances))
            .expect("instances effect");
        assert_eq!(selection.at, Anchor::Current);
        let Picks::Named(members) = &selection.picks else {
            panic!("named picks expected")
        };
        assert_eq!(members.as_slice().len(), 2);
        let mut seen: Vec<String> = Vec::new();
        for pick in members.as_slice() {
            assert_eq!(pick.target, PickTarget::Component);
            let Some(PickContext::Occurrence(path)) = &pick.context else {
                panic!("occurrence context expected")
            };
            assert_eq!(path.0.len(), 1);
            let PathStep {
                occurrence: StepRef::Occurrence(id),
                ..
            } = &path.0[0]
            else {
                panic!("occurrence step expected")
            };
            seen.push(id.as_str().to_owned());
        }
        seen.sort();
        assert_eq!(
            seen,
            vec![
                "inventor:assembly:instance#1".to_owned(),
                "inventor:assembly:instance#2".to_owned()
            ]
        );
        assert_eq!(ir.design.containers.len(), 1);
        assert_eq!(ir.design.scopes.len(), 1);
        assert_eq!(ir.design.scopes[0].roots.len(), 1);
        assert_eq!(losses.len(), 1);
        assert!(losses[0]
            .code
            .to_string()
            .contains("assembly.feature-operands-native"));
        assert!(design_errors(&ir).is_empty());
    }

    #[test]
    fn a_rejected_item_keeps_its_native_record() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let mut ir = assembly_ir();
        let joins = FeatureJoins {
            joined: Vec::new(),
            rejected: vec![(
                joined_item(FeatureKind::Hole, vec![1]).identity,
                Rejection::Node,
            )],
            items: 1,
        };
        let mut losses = Vec::new();
        let counts = project(&ctx, &mut ir, &joins, &mut losses).expect("projection");
        assert_eq!(counts.projected, 0);
        assert!(ir.design.features.is_empty());
        assert_eq!(losses.len(), 1);
        assert!(losses[0]
            .code
            .to_string()
            .contains("assembly.feature-native"));
    }

    #[test]
    fn an_item_on_an_untransferred_occurrence_keeps_its_native_record() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let mut ir = assembly_ir();
        let joins = FeatureJoins {
            joined: vec![joined_item(FeatureKind::Extrusion, vec![1, 99])],
            rejected: Vec::new(),
            items: 1,
        };
        let mut losses = Vec::new();
        let counts = project(&ctx, &mut ir, &joins, &mut losses).expect("projection");
        assert_eq!(counts.projected, 0);
        assert_eq!(counts.extrusions, 0);
        assert!(ir.design.features.is_empty());
        assert_eq!(losses.len(), 1);
        assert!(losses[0]
            .code
            .to_string()
            .contains("assembly.feature-native"));
    }
}

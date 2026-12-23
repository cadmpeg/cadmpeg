// SPDX-License-Identifier: Apache-2.0
//! The links of derived features to their source documents, and those that the
//! decoder reads from a `DerivedContext` record (f3d.md §1.5).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, Link, StoredOrigin};
use cadmpeg_ir::design::ids::{FeatureId, SketchId};
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::selection::{
    Anchor, DefinitionRef, Members, PickContext, PickTarget, Picked, Picks, SetSelection,
};
use cadmpeg_ir::ids::{Identity, IdentityKey, ProductDefinitionId};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::{CadIr, Exactness};

use super::exactness::Mark;
use super::timeline::Projected;
use crate::ids::native_stream;
use crate::loss::F3dLossCode;
use crate::records::feature::derived_base::owned_derived_bases;
use crate::records::feature::derived_context::{DesignDerivedContext, DesignDerivedSourceKind};
use crate::records::feature::scope::DesignParameterScope;

/// The operand that every link of a derive record leaves unread, except where
/// a history holds the derived body.
pub(super) const UNREAD_FRAME: &str = "the frame of the derived bodies";

/// The derive records by stream and record index.
pub(super) type Contexts<'a> = HashMap<(&'a str, u32), &'a DesignDerivedContext>;

pub(super) fn index(contexts: &[DesignDerivedContext]) -> Contexts<'_> {
    contexts
        .iter()
        .filter_map(|context| Some(((native_stream(&context.id)?, context.record_index), context)))
        .collect()
}

/// The definition of the document that `context` names: one for each cloud
/// file version. Records without one share a definition where their asset GUID
/// and their name are equal. A record without an asset GUID has its own.
fn definition_id(context: &DesignDerivedContext) -> ProductDefinitionId {
    let name = &context.source_name;
    let key = match (&context.source_version_urn, &context.source_asset) {
        (Some(version), _) => format!("version {version}"),
        (None, Some(asset)) => format!("asset {} {name}", asset.to_ascii_lowercase()),
        (None, None) => format!("record {}", context.id),
    };
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "derive", "document"),
        IdentityKey::encode_segment(&key),
    )
}

/// The lineage URN of the cloud file at the version URN `version`, which has
/// the same key (f3d.md, "**`RedirectionsStream.dat`**").
fn lineage(version: &str) -> Option<NonBlankString> {
    let (key, number) = version
        .strip_prefix("urn:adsk.wipprod:fs.file:vf.")?
        .split_once("?version=")?;
    let numbered = !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit());
    (!key.is_empty() && numbered)
        .then(|| NonBlankString::new(format!("urn:adsk.wipprod:dm.lineage:{key}")))?
}

fn definition(context: &DesignDerivedContext) -> ProductDefinition {
    let version = context.source_version_urn.as_deref();
    let document_id = version.and_then(lineage);
    let unstated = document_id.is_none().then_some(Unstated::Members);
    let mut definition = ProductDefinition::new(
        definition_id(context),
        Storage::External(ExternalDocument {
            document_id,
            version: version.and_then(NonBlankString::new),
            ..ExternalDocument::default()
        }),
    );
    definition.source_name = Some(context.source_name.clone());
    definition.unstated = unstated;
    definition
}

/// What a derive operation names of its source document.
pub(crate) enum LinkSource {
    Elements(SetSelection),
    Document(ProductDefinitionId),
}

/// The origin of a derived feature: a link to `source` that states no map.
pub(crate) fn derived_origin(source: LinkSource, native_ref: Option<Identity>) -> StoredOrigin {
    let (source, document) = match source {
        LinkSource::Elements(source) => (Some(source), None),
        LinkSource::Document(definition) => (
            None,
            Some(DefinitionRef {
                definition,
                configuration: None,
            }),
        ),
    };
    StoredOrigin::Linked(Box::new(Link {
        source,
        document,
        transform: None,
        scale: None,
        associative: Some(true),
        state: None,
        native_ref,
    }))
}

/// The selection of the source elements of the document `definition`: one
/// native pick for each body record index in `bodies`, named by its record
/// index in that document, and one sketch pick for each sketch of `sketches`.
/// A source element that the derive names twice is picked once. `None` when
/// the derive names none.
pub(crate) fn source_selection(
    bodies: &[u64],
    sketches: &[SketchId],
    definition: &ProductDefinitionId,
) -> Option<SetSelection> {
    let context = || {
        Some(PickContext::Definition(DefinitionRef {
            definition: definition.clone(),
            configuration: None,
        }))
    };
    let mut picks = Vec::with_capacity(bodies.len() + sketches.len());
    let mut seen_bodies = BTreeSet::new();
    for target in bodies {
        if !seen_bodies.insert(target) {
            continue;
        }
        picks.push(Picked {
            target: PickTarget::Native { within: None },
            context: context(),
            native: Some(NativeName {
                codec: cadmpeg_ir::codec_id!("f3d"),
                value: NativeNameValue::Integers(vec![i64::try_from(*target).ok()?]),
            }),
            domain: None,
            witness: None,
            resolved: None,
            resolution: None,
        });
    }
    let mut seen_sketches = BTreeSet::new();
    for sketch in sketches {
        if !seen_sketches.insert(sketch) {
            continue;
        }
        picks.push(Picked {
            target: PickTarget::Sketch(sketch.clone()),
            context: context(),
            native: None,
            domain: None,
            witness: None,
            resolved: None,
            resolution: None,
        });
    }
    if picks.is_empty() {
        return None;
    }
    Some(SetSelection {
        at: Anchor::Current,
        picks: Picks::Named(Members::new(picks).ok()?),
        native: None,
    })
}

/// The source bodies that the derive operation `context` names for its scopes
/// `led`, where each of them names one or more bodies with the document
/// identity of the root component element and nothing else. Otherwise, what
/// the link leaves unread of them.
fn bodies(
    context: &DesignDerivedContext,
    led: &BTreeSet<u32>,
) -> Result<SetSelection, &'static str> {
    const UNREAD: &str = "the source bodies (the derive record names none)";
    const PARTIAL: &str = "the source bodies (the derive record names none for a scope or for a reference of a scope)";
    let scopes = context
        .scopes
        .iter()
        .filter(|scope| led.contains(&scope.scope_record_index))
        .collect::<Vec<_>>();
    let mut sources = scopes.iter().flat_map(|scope| &scope.sources);
    if sources.all(Option::is_none) {
        return Err(UNREAD);
    }
    let mut bodies = Vec::new();
    for scope in scopes {
        if scope.sources.is_empty() {
            return Err(PARTIAL);
        }
        for source in &scope.sources {
            let source = source.as_ref().ok_or(PARTIAL)?;
            match (source.kind, source.matches_source_identity) {
                (DesignDerivedSourceKind::Body, Some(true)) => bodies.push(source.record_index),
                (DesignDerivedSourceKind::Sketch, _) => {
                    return Err("the source elements (the derive record names a sketch)");
                }
                (_, Some(false)) => {
                    return Err(
                        "the source bodies (the derive record names one with another document identity)",
                    );
                }
                (_, None) => {
                    return Err(
                        "the source bodies (the derive record does not settle the document of one)",
                    );
                }
            }
        }
    }
    source_selection(&bodies, &[], &definition_id(context))
        .ok_or("the source bodies (the record index of one exceeds the range of a name)")
}

/// The link that the decoder reads from a derive record.
pub(super) struct Linked {
    pub(super) origin: StoredOrigin,
    /// What the link leaves unread of the source.
    pub(super) unread: Option<&'static str>,
    /// The reading that no stored field settles.
    pub(super) assumed: String,
    /// The path of the field that states this reading.
    pub(super) field: &'static str,
}

/// The link of a feature that holds the scopes `led` of the derive operation
/// `context`: it names the document alone where the source bodies are unread.
pub(super) fn linked(context: &DesignDerivedContext, led: &BTreeSet<u32>) -> Linked {
    let name = &context.source_name;
    let (source, unread, assumed, field) = match bodies(context, led) {
        Ok(bodies) => (
            LinkSource::Elements(bodies),
            None,
            format!("the document `{name}` that the derive record names is read as the source of the derive, and the bodies with its document identity as the source bodies (DR-4509)"),
            "value.origin.source",
        ),
        Err(unread) => (
            LinkSource::Document(definition_id(context)),
            Some(unread),
            format!("the document `{name}` that the derive record names is read as the source of the derive (DR-4509)"),
            "value.origin.document",
        ),
    };
    Linked {
        origin: derived_origin(source, native_record_id(context.id.clone())),
        unread,
        assumed,
        field,
    }
}

/// State the timeline item of each derive record without a scope as a link
/// that stores no bodies, and add it to `incomplete`. The item of a record
/// that a derived base scope of `scopes` names as its owner stays native.
pub(super) fn link_items(
    documents: &mut BTreeMap<String, Projected>,
    contexts: &Contexts<'_>,
    scopes: &[DesignParameterScope],
    (marks, incomplete): (&mut Vec<Mark>, &mut BTreeSet<FeatureId>),
    losses: &mut Vec<LossNote>,
) {
    let owned = owned_derived_bases(scopes);
    for projected in documents.values_mut() {
        for feature in &mut projected.features {
            let FeatureOperation::Native {
                native_options,
                source_settings,
                ..
            } = &feature.definition.operation
            else {
                continue;
            };
            let Some(context) = projected
                .items
                .get(&feature.id)
                .and_then(|(stream, record)| {
                    let key = (stream.as_str(), u32::try_from(*record).ok()?);
                    contexts.get(&key).filter(|_| !owned.contains_key(&key))
                })
                .filter(|context| context.scopes.is_empty())
            else {
                continue;
            };
            let link = linked(context, &BTreeSet::new());
            feature.definition.operation = FeatureOperation::Stored {
                bodies: None,
                tessellations: Vec::new(),
                origin: link.origin,
                native_options: native_options.clone(),
                source_settings: source_settings.clone(),
            };
            incomplete.insert(feature.id.clone());
            losses.push(F3dLossCode::FeatureDesignOperandOmitted.note(format!(
                "feature {}: the design operation does not state {}.",
                feature.id,
                Vec::from_iter(link.unread.into_iter().chain([UNREAD_FRAME])).join(", ")
            )));
            losses.push(
                F3dLossCode::FeatureDerivedSourceAssumed
                    .note(format!("feature {}: {}.", feature.id, link.assumed)),
            );
            marks.push(Mark {
                feature: feature.id.clone(),
                field: link.field.to_owned(),
                exactness: Exactness::Inferred,
            });
        }
    }
}

/// The native record of the link that `feature` states.
fn link_record(feature: &Feature) -> Option<&str> {
    match &feature.definition.operation {
        FeatureOperation::Stored {
            origin: StoredOrigin::Linked(link),
            ..
        } => link.native_ref.as_ref().map(Identity::as_str),
        _ => None,
    }
}

/// Add the external definition of the document of each derive record that a
/// feature of `ir` links to. Of the records that share a definition, the first
/// gives its name.
pub(super) fn define(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    contexts: &[DesignDerivedContext],
) -> Result<(), CodecError> {
    let named = ir
        .design
        .features
        .iter()
        .filter_map(link_record)
        .collect::<BTreeSet<_>>();
    let mut known = ir
        .model
        .product_definitions
        .iter()
        .map(|definition| definition.id.clone())
        .collect::<BTreeSet<_>>();
    for context in contexts
        .iter()
        .filter(|context| named.contains(context.id.as_str()))
    {
        if known.insert(definition_id(context)) {
            ctx.charge_entities(1, "F3D derive source definition")?;
            ir.model.product_definitions.push(definition(context));
        }
    }
    unite(ir)
}

/// The lineage and the version of the document of `definition`.
fn identity(definition: &ProductDefinition) -> Option<(NonBlankString, NonBlankString)> {
    match &definition.storage {
        Storage::File { document, .. } | Storage::External(document) => {
            Some((document.document_id.clone()?, document.version.clone()?))
        }
        Storage::Embedded => None,
    }
}

/// Link each derive to the definition that `ir` already has of its source
/// document at that version, first to one that the decode read
/// (`cadir-v11.md` §8.1), and remove the definition of the derive.
fn unite(ir: &mut CadIr) -> Result<(), CodecError> {
    let definitions = &mut ir.model.product_definitions;
    let (derived, others) = definitions
        .iter()
        .partition::<Vec<_>, _>(|definition| definition.id.as_str().contains("derive:document#"));
    let (files, external) = others
        .into_iter()
        .partition::<Vec<_>, _>(|definition| matches!(definition.storage, Storage::File { .. }));
    let mut held = BTreeMap::new();
    for definition in files.into_iter().chain(external) {
        if let Some(identity) = identity(definition) {
            held.entry(identity)
                .or_insert_with(|| definition.id.clone());
        }
    }
    let united = derived
        .into_iter()
        .filter_map(|definition| {
            let held = held.get(&identity(definition)?)?;
            Some((definition.id.clone(), held.clone()))
        })
        .collect::<BTreeMap<_, _>>();
    if united.is_empty() {
        return Ok(());
    }
    definitions.retain(|definition| !united.contains_key(&definition.id));
    let name = |document: &mut DefinitionRef| {
        if let Some(held) = united.get(&document.definition) {
            document.definition = held.clone();
        }
    };
    for feature in &mut ir.design.features {
        let FeatureOperation::Stored {
            origin: StoredOrigin::Linked(link),
            ..
        } = &mut feature.definition.operation
        else {
            continue;
        };
        link.document.iter_mut().for_each(name);
        if let Some(Picks::Named(members)) = link.source.as_mut().map(|source| &mut source.picks) {
            let mut picks = std::mem::take(members).into_vec();
            for pick in &mut picks {
                if let Some(PickContext::Definition(document)) = &mut pick.context {
                    name(document);
                }
            }
            *members = Members::new(picks).map_err(CodecError::malformed)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;

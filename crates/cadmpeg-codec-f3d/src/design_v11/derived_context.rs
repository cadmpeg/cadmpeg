// SPDX-License-Identifier: Apache-2.0
//! The links of derived features to their source documents, and those that the
//! decoder reads from a `DerivedContext` record (f3d.md §1.5) or from versions `0`
//! to `3` of an `ExternalDerived` record (f3d-open-items.md, DR-4548 and DR-4764).

use std::borrow::Cow;
use std::collections::btree_map::Entry;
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

use super::exactness::{Mark, MarkOwner};
use super::stored::consumed;
use super::timeline::Projected;
use crate::loss::F3dLossCode;
use crate::xref::message_name;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::derived_base::owned_results;
use cadmpeg_f3d_native::records::feature::derived_context::{
    DesignDerivedContext, DesignDerivedContextScope, DesignDerivedSourceKind,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;

/// The operand that every link of a derive record leaves unread, except where
/// a history holds the derived body.
pub(super) const UNREAD_FRAME: &str = "the frame of the derived bodies";

/// The operand that the decoder reads from no field of a derive record.
pub(super) const UNREAD_ASSOCIATIVITY: &str = "the associativity of the link";

/// The reading of the record itself, on which each link rests.
fn read_form(context: &DesignDerivedContext) -> &'static str {
    if context.external_derived {
        "the derive record is read in the layout that its `history.external-derive-layout-assumed` loss states"
    } else {
        "the derive record is read in the form that the version of its base type is assumed to select"
    }
}

/// A derive record with the position of each scope that it names.
pub(super) struct Context<'a> {
    pub(super) record: &'a DesignDerivedContext,
    positions: HashMap<u32, usize>,
}

impl<'a> Context<'a> {
    pub(super) fn new(record: &'a DesignDerivedContext) -> Self {
        let scopes = record.scopes.iter().enumerate();
        Self {
            record,
            positions: scopes
                .map(|(position, scope)| (scope.scope_record_index, position))
                .collect(),
        }
    }

    /// The scopes with the record indices `led`, in stored order. `None` where
    /// the record leaves out one of them.
    pub(super) fn scopes(
        &self,
        led: impl IntoIterator<Item = u32>,
    ) -> Option<Vec<&'a DesignDerivedContextScope>> {
        let positions = led.into_iter().map(|scope| self.positions.get(&scope));
        let positions = positions.collect::<Option<BTreeSet<_>>>()?;
        let scopes = positions.into_iter();
        Some(scopes.map(|at| &self.record.scopes[*at]).collect())
    }
}

const COMPONENTS: &str = "the source occurrences and the scopes that insert them";
const LISTED: &str = "the source components and joints that the derive record lists";

/// The derive records by stream and record index.
pub(super) type Contexts<'a> = HashMap<(&'a str, u32), Context<'a>>;

pub(super) fn index(contexts: &[DesignDerivedContext]) -> Contexts<'_> {
    contexts
        .iter()
        .filter_map(|context| {
            let key = (native_stream(&context.id)?, context.record_index);
            Some((key, Context::new(context)))
        })
        .collect()
}

/// The stored document name `name` as a message prints it: without folders,
/// where it is a path.
fn shown_name(name: &str) -> Cow<'_, str> {
    message_name(name, std::iter::empty())
}

/// The definition of the document that `context` names: one for each cloud
/// file version. Records without one share a definition where their name and
/// their asset GUID, or its absence, are equal.
pub(crate) fn definition_id(context: &DesignDerivedContext) -> ProductDefinitionId {
    let name = &context.source_name;
    let key = match (&context.source_version_urn, &context.source_asset) {
        (Some(version), _) => format!("version {version}"),
        (None, Some(asset)) => format!("asset {} {name}", asset.to_ascii_lowercase()),
        (None, None) => format!("name {name}"),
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
    definition.label = Some(context.source_name.clone());
    definition.unstated = unstated;
    definition
}

/// What a derive operation names of its source document.
pub(crate) enum LinkSource {
    Elements(SetSelection),
    Document(ProductDefinitionId),
    /// The document, and elements that the decoder does not state.
    Unread(ProductDefinitionId),
}

/// The origin of a derived feature: a link to `source` that states no map.
pub(crate) fn derived_origin(
    source: LinkSource,
    associative: Option<bool>,
    native_ref: Option<Identity>,
) -> StoredOrigin {
    let document = |definition| Some(DefinitionRef::new(definition));
    let (source, document) = match source {
        LinkSource::Elements(source) => (Some(source), None),
        LinkSource::Document(definition) => (None, document(definition)),
        LinkSource::Unread(definition) => {
            let source = SetSelection {
                at: Anchor::Current,
                picks: Picks::Unread,
                native: None,
            };
            (Some(source), document(definition))
        }
    };
    StoredOrigin::Linked(Box::new(Link {
        source,
        document,
        associative,
        native_ref,
        ..Link::new()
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
        Some(PickContext::Definition(DefinitionRef::new(
            definition.clone(),
        )))
    };
    let mut picks = Vec::with_capacity(bodies.len() + sketches.len());
    let mut seen_bodies = BTreeSet::new();
    for target in bodies {
        if !seen_bodies.insert(target) {
            continue;
        }
        picks.push(Picked {
            context: context(),
            native: Some(NativeName {
                codec: cadmpeg_ir::codec_id!("f3d"),
                value: NativeNameValue::Integers(vec![i64::try_from(*target).ok()?]),
            }),
            ..Picked::new(PickTarget::Native { within: None })
        });
    }
    let mut seen_sketches = BTreeSet::new();
    for sketch in sketches {
        if !seen_sketches.insert(sketch) {
            continue;
        }
        picks.push(Picked {
            context: context(),
            ..Picked::new(PickTarget::Sketch(sketch.clone()))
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

/// What the derive operation names for its scopes.
#[derive(Default)]
struct Sources {
    /// The bodies with the source identity of the root component element.
    bodies: Vec<u64>,
    /// The other elements that the record names.
    held: BTreeSet<&'static str>,
    /// What the record does not name.
    absent: Option<&'static str>,
}

/// The source elements that the derive operation `context` names for its scopes
/// `scopes`, and those that it names for no scope.
fn sources(context: &DesignDerivedContext, scopes: &[&DesignDerivedContextScope]) -> Sources {
    let mut sources = Sources::default();
    let mut absent = false;
    for scope in scopes {
        absent |= scope.sources.is_empty();
        for source in &scope.sources {
            let Some(source) = source else {
                absent = true;
                continue;
            };
            let held = match (source.kind, source.matches_source_identity) {
                (DesignDerivedSourceKind::Sketch, _) => "a source sketch",
                (DesignDerivedSourceKind::Occurrence, _) => COMPONENTS,
                (DesignDerivedSourceKind::Component | DesignDerivedSourceKind::Joint, _) => LISTED,
                (_, Some(false)) => "a source body with another source identity",
                (_, None) => "a source body whose document the derive record does not settle",
                _ if i64::try_from(source.record_index).is_err() => {
                    "a source body whose record index exceeds the range of a name"
                }
                _ => {
                    sources.bodies.push(source.record_index);
                    continue;
                }
            };
            sources.held.insert(held);
        }
    }
    if !context.component_scopes.is_empty() {
        sources.held.insert(COMPONENTS);
    }
    if !context.listed_sources.is_empty() {
        sources.held.insert(LISTED);
    }
    if sources.bodies.is_empty() && sources.held.is_empty() {
        sources.absent = Some("the source bodies (the derive record names none for the feature)");
    } else if absent {
        sources.absent = Some("the source body of a scope or of a reference of a scope (the derive record names none)");
    }
    sources
}

/// The link that the decoder reads from a derive record.
pub(super) struct Linked {
    pub(super) origin: StoredOrigin,
    /// What the link does not state of the source.
    pub(super) unread: Vec<&'static str>,
    /// The elements that the record names and that a selection of others
    /// leaves out.
    pub(super) unstated: Vec<&'static str>,
    /// The reading that no stored field settles.
    pub(super) assumed: String,
    /// The path of the field that states this reading.
    pub(super) field: &'static str,
}

/// The link of a feature that holds the scopes `scopes` of the derive operation
/// `context`: it names the document alone where the source bodies are unread.
pub(super) fn linked(
    context: &DesignDerivedContext,
    scopes: &[&DesignDerivedContextScope],
) -> Linked {
    let name = shown_name(&context.source_name);
    let definition = definition_id(context);
    let Sources {
        bodies,
        held,
        absent,
    } = sources(context, scopes);
    let mut unread = absent.into_iter().collect::<Vec<_>>();
    let mut unstated = held.into_iter().collect::<Vec<_>>();
    let (source, assumed, field) = if let Some(picks) = source_selection(&bodies, &[], &definition)
    {
        (
            LinkSource::Elements(picks),
            format!("{}, the document `{name}` that it names as the source of the derive, and the bodies with the source identity of its root component as the source bodies (DR-4509)", read_form(context)),
            "value.origin.source",
        )
    } else {
        let source = if unstated.is_empty() {
            LinkSource::Document(definition)
        } else {
            LinkSource::Unread(definition)
        };
        unread.append(&mut unstated);
        (
            source,
            format!(
                "{}, and the document `{name}` that it names as the source of the derive (DR-4509)",
                read_form(context)
            ),
            "value.origin.document",
        )
    };
    Linked {
        origin: derived_origin(source, None, native_record_id(context.id.clone())),
        unread,
        unstated,
        assumed,
        field,
    }
}

/// State the timeline item of each derive record that names no derived base scope
/// as a link, and add it to `incomplete`. The link stores no bodies where no scope of
/// `scopes` names the record as its owner. Otherwise it names the result bodies of
/// these scopes for [`super::stored::consumed::restate`], and the item stays native
/// where the results of one of them are not read.
pub(super) fn link_items(
    documents: &mut BTreeMap<String, Projected>,
    contexts: &Contexts<'_>,
    scopes: &[DesignParameterScope],
    (marks, incomplete): (&mut Vec<Mark>, &mut BTreeSet<FeatureId>),
    losses: &mut Vec<LossNote>,
) {
    let owned = owned_results(scopes);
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
            let Some((context, results)) =
                projected
                    .items
                    .get(&feature.id)
                    .and_then(|(stream, record)| {
                        let key = (stream.as_str(), u32::try_from(*record).ok()?);
                        let context = contexts
                            .get(&key)
                            .filter(|context| context.record.scopes.is_empty())?;
                        Some((context, owned.get(&key)))
                    })
            else {
                continue;
            };
            let mut native_options = native_options.clone();
            let bodies = match results {
                None => None,
                Some(Some(results)) => {
                    if let Some(suffixes) = consumed::suffix_list(results.iter().copied()) {
                        native_options.insert(consumed::suffix_option(), suffixes);
                    }
                    losses.push(F3dLossCode::FeatureDesignOperandOmitted.note(
                        consumed::unread_bodies(&feature.id, consumed::UNREAD_RESULTS),
                    ));
                    Some(Vec::new())
                }
                Some(None) => continue,
            };
            let link = linked(context.record, &[]);
            feature.definition.operation = FeatureOperation::Stored {
                bodies,
                tessellations: Vec::new(),
                origin: link.origin,
                native_options,
                source_settings: source_settings.clone(),
            };
            incomplete.insert(feature.id.clone());
            losses.push(F3dLossCode::FeatureDesignOperandOmitted.note(format!(
                "feature {}: the design operation does not state {}.",
                feature.id,
                link.unread
                    .into_iter()
                    .chain([UNREAD_FRAME, UNREAD_ASSOCIATIVITY])
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
            losses.push(
                F3dLossCode::FeatureDerivedSourceAssumed
                    .note(format!("feature {}: {}.", feature.id, link.assumed)),
            );
            marks.push(Mark {
                owner: MarkOwner::Feature(feature.id.clone()),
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
/// gives its name. A loss names each other one with another name or asset GUID,
/// and each that shares it without a stored version. Returns the definitions
/// whose label is one of several stored names.
pub(super) fn define(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    contexts: &[DesignDerivedContext],
    losses: &mut Vec<LossNote>,
) -> Result<BTreeSet<ProductDefinitionId>, CodecError> {
    let named = ir
        .design
        .features
        .iter()
        .filter_map(link_record)
        .collect::<BTreeSet<_>>();
    let mut known = BTreeMap::new();
    let mut chosen = BTreeSet::new();
    for context in contexts
        .iter()
        .filter(|context| named.contains(context.id.as_str()))
    {
        match known.entry(definition_id(context)) {
            Entry::Vacant(vacant) => {
                // The first record, and the first one with an asset GUID.
                vacant.insert((context, context));
                ctx.charge_entities(1, "F3D derive source definition")?;
                ir.model.product_definitions.push(definition(context));
            }
            Entry::Occupied(mut held) => {
                let (first, stated) = held.get_mut();
                let mut assume = |reason: &str, of: &DesignDerivedContext, basis: &str| {
                    losses.push(F3dLossCode::FeatureDerivedSourceAssumed.note(format!(
                        "derive record {}: the document `{}` has {reason} the document `{}` of derive record {} {basis}, and both are read as one (DR-4509).",
                        context.id, shown_name(&context.source_name), shown_name(&of.source_name), of.id
                    )));
                };
                let version = "with the same stored version";
                let none = "and no stored version";
                match (&context.source_version_urn, &context.source_asset) {
                    (None, None) => assume("the name of", first, none),
                    (None, Some(_)) => assume("the name and the asset GUID of", first, none),
                    (Some(_), asset) => {
                        if first.source_name != context.source_name {
                            assume("another name than", first, version);
                            chosen.insert(definition_id(context));
                        }
                        match (&stated.source_asset, asset) {
                            (Some(asset), Some(own)) if !asset.eq_ignore_ascii_case(own) => {
                                assume("another asset GUID than", stated, version);
                            }
                            (None, Some(_)) => *stated = context,
                            _ => {}
                        }
                    }
                }
            }
        }
    }
    Ok(chosen)
}

/// The identities that `definition` states of its document.
fn document(definition: &ProductDefinition) -> Option<&ExternalDocument> {
    match &definition.storage {
        Storage::File { document, .. } | Storage::External(document) => Some(document),
        Storage::Embedded => None,
    }
}

/// Whether the document `held` can be `source`, whose version URN it states.
/// One version URN names one lineage, so two stated lineages that differ refuse
/// the pair.
fn same_lineage(source: &ExternalDocument, held: &ExternalDocument) -> bool {
    let lineages = source.document_id.as_ref().zip(held.document_id.as_ref());
    lineages.is_none_or(|(source, held)| source == held)
}

/// Whether `definition` is the one that [`define`] adds for a derive record.
fn is_derive_document(definition: &ProductDefinition) -> bool {
    definition.id.as_str().contains("derive:document#")
}

/// Link each derive to the definition that `ir` already has of its source
/// document at that version, first one that the decode read (`cadir-v11.md`
/// §8.1), and remove the definition of the derive. A loss names that
/// definition with the others at the version, or the document that keeps its own
/// definition, which a member of an `archive` can hold. It names a document by
/// the file name of its path, or by its label. Returns the removed definitions.
pub(crate) fn unite(
    ir: &mut CadIr,
    archive: bool,
    losses: &mut Vec<LossNote>,
) -> Result<BTreeSet<ProductDefinitionId>, CodecError> {
    let definitions = &mut ir.model.product_definitions;
    let mut held = definitions
        .iter()
        .filter(|row| !is_derive_document(row))
        .collect::<Vec<_>>();
    // The documents that the decode read go before the others.
    held.sort_by_key(|row| !matches!(row.storage, Storage::File { .. }));
    let known = definitions
        .iter()
        .filter_map(|row| document(row)?.path.as_ref())
        .map(NonBlankString::as_str)
        .collect::<Vec<_>>();
    let shown = |row: &ProductDefinition| {
        let kind = match row.storage {
            Storage::External(_) => "external document",
            _ => "document",
        };
        match document(row).and_then(|held| held.path.as_ref()) {
            Some(path) => {
                let name = message_name(path.as_str(), known.iter().copied());
                format!("{kind} {name}")
            }
            None => match &row.label {
                Some(label) => format!("{kind} {label}"),
                None => format!("{kind} without a name"),
            },
        }
    };
    let mut by_version = BTreeMap::<_, Vec<_>>::new();
    for row in held {
        if let Some((version, held)) =
            document(row).and_then(|held| Some((held.version.as_ref()?, held)))
        {
            by_version.entry(version).or_default().push((row, held));
        }
    }
    let mut united = BTreeMap::new();
    for definition in definitions.iter().filter(|row| is_derive_document(row)) {
        let name = shown_name(definition.label.as_deref().unwrap_or_default());
        let source = document(definition);
        let same = source
            .and_then(|source| Some((source, by_version.get(source.version.as_ref()?)?)))
            .into_iter()
            .flat_map(|(source, rows)| rows.iter().filter(|(_, held)| same_lineage(source, held)))
            .map(|(row, _)| *row)
            .collect::<Vec<_>>();
        let assumed = match same.as_slice() {
            [first, others @ ..] => {
                let others = match others {
                    [] => String::new(),
                    _ => format!(
                        ", and these definitions have the same one: {}",
                        others
                            .iter()
                            .map(|other| shown(other))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                };
                format!(
                    "the derive links the {} as the source `{name}` by its stored version URN alone{others}",
                    shown(first)
                )
            }
            [] => {
                let member = if archive {
                    ", although a member of the archive can hold it"
                } else {
                    ""
                };
                format!(
                    "no other definition is read as the derive source `{name}`, which stays an external document of its own{member}. The decoder does not compare the derived references that no other derive links"
                )
            }
        };
        losses.push(F3dLossCode::FeatureDerivedSourceAssumed.note(format!("{assumed} (DR-4509).")));
        if let Some(first) = same.first() {
            united.insert(definition.id.clone(), first.id.clone());
        }
    }
    if united.is_empty() {
        return Ok(BTreeSet::new());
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
    Ok(united.into_keys().collect())
}

/// The definitions of [`define`] whose document identity is the lineage that
/// the version URN gives, which no record stores.
pub(super) fn computed_lineages(ir: &CadIr) -> impl Iterator<Item = &ProductDefinitionId> {
    ir.model
        .product_definitions
        .iter()
        .filter(|row| is_derive_document(row))
        .filter(|row| document(row).is_some_and(|document| document.document_id.is_some()))
        .map(|row| &row.id)
}

#[cfg(test)]
mod tests;

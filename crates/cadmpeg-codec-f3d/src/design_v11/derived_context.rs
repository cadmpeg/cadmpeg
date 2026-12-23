// SPDX-License-Identifier: Apache-2.0
//! The links of derived features to their source documents, and those that a
//! `DerivedContext` record states (f3d.md §1.5).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, Link, StoredOrigin};
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::selection::{
    Anchor, DefinitionRef, Members, PickContext, PickTarget, Picked, Picks, SetSelection,
};
use cadmpeg_ir::ids::{Identity, IdentityKey, ProductDefinitionId};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition, Storage};
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::CadIr;

use super::timeline::Projected;
use crate::ids::native_stream;
use crate::records::feature::derived_context::{DesignDerivedContext, DesignDerivedSourceKind};

/// The derive records by stream and record index.
pub(super) type Contexts<'a> = HashMap<(&'a str, u32), &'a DesignDerivedContext>;

pub(super) fn index(contexts: &[DesignDerivedContext]) -> Contexts<'_> {
    contexts
        .iter()
        .filter_map(|context| Some(((native_stream(&context.id)?, context.record_index), context)))
        .collect()
}

/// The definition of the source document of `context`: one for each asset,
/// cloud file version, and name, so that the derives of one document at one
/// version share it.
fn definition_id(context: &DesignDerivedContext) -> ProductDefinitionId {
    let asset = context.source_asset.as_deref().unwrap_or("-");
    let version = context.source_version_urn.as_deref().unwrap_or("-");
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("f3d", "derive", "document"),
        IdentityKey::encode_segment(&format!("{asset} {version} {}", context.source_name)),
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

/// What the derive operation `context` names: the source bodies where the
/// record names only bodies of the source document, with one or more for each
/// scope, and the document alone where it names no source element. `None` for
/// any other record.
fn named(context: &DesignDerivedContext) -> Option<LinkSource> {
    let definition = definition_id(context);
    let mut sources = context.scopes.iter().flat_map(|scope| &scope.sources);
    if sources.all(Option::is_none) {
        return Some(LinkSource::Document(definition));
    }
    let mut bodies = Vec::new();
    for scope in &context.scopes {
        if scope.sources.is_empty() {
            return None;
        }
        for source in &scope.sources {
            let body = source.filter(|source| {
                source.in_source_document == Some(true)
                    && source.kind == DesignDerivedSourceKind::Body
            })?;
            bodies.push(body.record_index);
        }
    }
    source_selection(&bodies, &[], &definition).map(LinkSource::Elements)
}

/// The origin of the derive operation `context`, and what it leaves unread.
pub(super) fn origin(context: &DesignDerivedContext) -> Option<(StoredOrigin, &'static str)> {
    let source = named(context)?;
    let unread = match source {
        LinkSource::Elements(_) => "the frame of the derived bodies",
        LinkSource::Document(_) => "the source bodies and the frame of the derived bodies",
    };
    let native_ref = native_record_id(context.id.clone());
    Some((derived_origin(source, native_ref), unread))
}

/// State the timeline item of each derive record without a scope as a link
/// that stores no bodies.
pub(super) fn link_items(documents: &mut BTreeMap<String, Projected>, contexts: &Contexts<'_>) {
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
            let Some((origin, _)) = projected
                .items
                .get(&feature.id)
                .and_then(|(stream, record)| {
                    contexts.get(&(stream.as_str(), u32::try_from(*record).ok()?))
                })
                .filter(|context| context.scopes.is_empty())
                .and_then(|context| origin(context))
            else {
                continue;
            };
            feature.definition.operation = FeatureOperation::Stored {
                bodies: None,
                tessellations: Vec::new(),
                origin,
                native_options: native_options.clone(),
                source_settings: source_settings.clone(),
            };
        }
    }
}

fn linked(feature: &Feature) -> Option<&str> {
    match &feature.definition.operation {
        FeatureOperation::Stored {
            origin: StoredOrigin::Linked(link),
            ..
        } => link.native_ref.as_ref().map(Identity::as_str),
        _ => None,
    }
}

/// Add the external definition of the source document of each derive record
/// that a feature of `ir` links to.
pub(super) fn define(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    contexts: &[DesignDerivedContext],
) -> Result<(), CodecError> {
    if contexts.is_empty() {
        return Ok(());
    }
    let named = ir
        .design
        .features
        .iter()
        .filter_map(linked)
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
    Ok(())
}

#[cfg(test)]
mod tests;

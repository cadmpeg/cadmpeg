// SPDX-License-Identifier: Apache-2.0
//! Decode of an Alibre assembly: its inclusions as occurrences of component
//! files, each component decoded from the file the assembly names.
//!
//! An inclusion names a component by a path without extension. The decode
//! reads the file name of that path from the directory of the assembly, as
//! the companion source resolves it, and decodes a part or a subassembly
//! recursively. A component that is not available stays an external
//! definition, with the loss that says so.

use cadmpeg_core::text::is_guid_hyphenated;
use cadmpeg_ir::math::array::cross;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{CompanionLoad, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::design::configuration::{DesignConfiguration, OccurrenceOverride, Overrides};
use cadmpeg_ir::design::construction::{
    AxisValue, Construction, ConstructionInput, InputReference, PlaneValue,
};
use cadmpeg_ir::design::container::{Container, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::{ConfigurationId, ContainerId, FeatureId};
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::shared::{Alignment, Joint, JointConnector, JointKind};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::refs::{ConfigurationRef, Member};
use cadmpeg_ir::design::scope::{DesignScope, OccurrenceDesign};
use cadmpeg_ir::design::selection::{
    Anchor, Members, OccurrencePath, PathStep, PickContext, PickTarget, Picked, Picks, Selection,
    StepRef,
};
use cadmpeg_ir::document::{CadIr, SourceMeta};
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::ids::{BodyId, Identity, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::{
    ExternalDocument, NestedOverride, Occurrence, ProductDefinition, ProductDefinitionKind, Storage,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::reference::ReferenceRule;
use cadmpeg_ir::units::{FinitePoint3, Tolerances, UnitVector3};

use crate::assembly::{
    self, Assembly, Constraint, Datum, DatumKind, Inclusion, MateKind, Placement, Target,
    DEFAULT_UNITS,
};
use crate::configurations;
use crate::container::{
    AlibreContainer, DocumentKind, CONSTITUENTS_STREAM, STEP_STREAM, VERSION_STREAM,
};
use crate::dialect::classify_assembly;
use crate::loss::AlibreLossCode;
use crate::merge::{merge_component, scoped_datums};
use crate::nested::{answered, Answer, Below, Facts, Members as NamedMembers, Reached};
use crate::operands::{self, Elements};
use crate::parameters;
use crate::part21;
use crate::references::{self, extensions, Reference, EXTENSIONS};

/// Deepest nesting of subassemblies that one expansion reads. A subassembly
/// below it stays an external definition.
// resource-cap: MAX_NESTING = 4
const MAX_NESTING: usize = 8;
/// Most occurrences that one expansion places, subassemblies included. Past it
/// the expansion stops.
// resource-cap: MAX_OCCURRENCES = 4
const MAX_OCCURRENCES: usize = 10_000;
/// Most entity names that the loss of unknown entities lists.
// resource-cap: MAX_UNREAD_NAMES = 4
const MAX_UNREAD_NAMES: usize = 16;
/// Most examples that one aggregated loss lists by inclusion.
// resource-cap: MAX_LOSS_EXAMPLES = 4
const MAX_LOSS_EXAMPLES: usize = 16;
/// Largest rounding of the stored axes of a placement
/// ([`Transform::similarity`]) and of the values that a mate states.
const AXIS_TOLERANCE: f64 = 1e-6;

/// The state that one expansion shares across its nesting levels.
#[derive(Debug)]
pub(crate) struct Expansion {
    /// The identities of the files being decoded, outermost first.
    stack: Vec<String>,
    /// The occurrences placed so far.
    occurrences: usize,
    /// The digest of the file the expansion started from, which no component
    /// may repeat: the root has no companion identity of its own.
    root: Option<Sha256Digest>,
    /// The most occurrences the expansion places.
    limit: usize,
    /// What the assembly that was decoded last gives to a parent assembly.
    below: Option<Below>,
}

impl Default for Expansion {
    fn default() -> Self {
        Self {
            stack: Vec::new(),
            occurrences: 0,
            root: None,
            limit: MAX_OCCURRENCES,
            below: None,
        }
    }
}

/// The decode of one assembly while its components are resolved.
struct Build {
    ir: CadIr,
    fidelity: cadmpeg_ir::SourceFidelity,
    losses: Vec<LossNote>,
    geometry_transferred: bool,
    /// The document tolerances of each merged component with geometry, by
    /// component file stem.
    tolerances: Vec<(String, Tolerances)>,
    /// The definitions of the components, by lower-case file stem and upper-case
    /// document GUID, so that two documents of one file name stay apart.
    definitions: BTreeMap<(String, String), ProductDefinitionId>,
    /// The next scope number.
    scopes: u32,
    /// The next external definition number.
    externals: u32,
    /// The occurrences of each file stem so far.
    ordinals: BTreeMap<String, u32>,
    /// The inclusions without a readable placement, with the reason.
    unplaced: Vec<(u32, String)>,
    /// Whether the components are read for the datums that constraints name.
    wants_datums: bool,
    /// The elements of each component definition that a constraint can name,
    /// the definitions below a subassembly included.
    elements: BTreeMap<ProductDefinitionId, Elements>,
    /// The configurations of each decoded component definition.
    configurations: BTreeMap<ProductDefinitionId, configurations::Component>,
    /// The configuration of its component that an occurrence uses, where it is
    /// not the active one.
    configured: BTreeMap<OccurrenceId, ConfigurationRef>,
    /// The inclusions whose configuration name the occurrence does not carry,
    /// with the reason.
    unconfigured: Vec<(u32, String)>,
    /// The occurrences of the anchored inclusions.
    grounded: BTreeSet<OccurrenceId>,
    /// The occurrences of the flexible inclusions.
    flexible: BTreeSet<OccurrenceId>,
    /// The components below each subassembly definition that a nested member
    /// can name.
    nested: BTreeMap<ProductDefinitionId, NamedMembers>,
    /// The hidden nested members that no occurrence of a decoded subassembly
    /// answers, by inclusion.
    nested_unread: BTreeMap<u32, usize>,
    /// The components that the file of a subassembly hides and whose nested
    /// member states no hidden state, by inclusion.
    nested_shown: BTreeMap<u32, usize>,
    /// The nested members without a hidden state that name no member of their
    /// decoded component file, by inclusion.
    nested_absent: BTreeMap<u32, usize>,
    /// The group that holds the joint features of the constraints, where the
    /// assembly has any.
    joints: Option<ContainerId>,
}

fn next(counter: &mut u32) -> Result<u32, CodecError> {
    let current = *counter;
    *counter = current
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("Alibre assembly counter overflows"))?;
    Ok(current)
}

/// The file name of a stored path: the text after its last separator.
fn stem(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// The file name that the decode may ask the companion source for: a bare
/// name that no loader reads as a path, an escape, or a drive. The companion
/// source of the command line decodes `%XX` escapes and follows absolute
/// paths, so the name must hold none of those characters.
fn bare_stem(path: &str) -> Result<&str, &'static str> {
    let name = stem(path);
    if name.is_empty() || name == "." || name == ".." {
        return Err("names no file");
    }
    if name.len() > 255 {
        return Err("names a file longer than 255 octets");
    }
    if name
        .chars()
        .any(|c| c.is_control() || matches!(c, '%' | ':' | '/' | '\\'))
    {
        return Err("holds an escape, a drive, a separator or a control character");
    }
    Ok(name)
}

/// Decodes an assembly. `anchor` identifies the file the assembly was read
/// from, so that its components resolve beside it.
pub(crate) fn decode_assembly<'a>(
    ctx: &DecodeContext<'a>,
    token: NativeToken,
    root: View<'a>,
    container: &AlibreContainer<'a>,
    anchor: Option<&str>,
    expansion: &mut Expansion,
) -> Result<Decoded, CodecError> {
    decode_assembly_with_facts(
        ctx,
        token,
        root,
        container,
        anchor,
        expansion,
        &mut Facts::default(),
    )
}

fn decode_assembly_with_facts<'a>(
    ctx: &DecodeContext<'a>,
    token: NativeToken,
    root: View<'a>,
    container: &AlibreContainer<'a>,
    anchor: Option<&str>,
    expansion: &mut Expansion,
    facts: &mut Facts,
) -> Result<Decoded, CodecError> {
    let digest = Sha256Digest::digest(root.window());
    if anchor.is_none() {
        expansion.root = Some(digest.clone());
    }
    let mut losses = container.deviation_losses();
    let classification = classify_assembly();
    if ctx.container_only() {
        let ir = CadIr::decoded(SourceMeta::classified(
            classification.layers()?,
            cadmpeg_core::text::named_entries("the alibre assembly", BTreeMap::new())?,
        ));
        let mut body =
            DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::ContainerOnly {});
        body.losses = losses;
        return Ok(Decoded {
            ir,
            body,
            source_fidelity: cadmpeg_ir::SourceFidelity::new(digest),
        });
    }
    let step = container.stream(ctx, STEP_STREAM)?;
    let part = part21::parse(ctx, step.window())?;
    if !part.is_alibre() {
        return Err(CodecError::malformed(
            "the STEP_DATA stream of the assembly does not name the ALIBRE_SCHEMA",
        ));
    }
    let model = assembly::read(&part)?;
    let wants_elements = facts.wants_elements;
    if wants_elements {
        facts.elements.datums = assembly::datums(&part);
    }
    facts.configurations = configurations::stated(&part);
    let mut attributes = BTreeMap::new();
    if let Some(version) = &model.product_version {
        attributes.insert("product_version".to_owned(), version.clone());
    }
    let ir = CadIr::decoded(SourceMeta::classified(
        classification.layers()?,
        cadmpeg_core::text::named_entries("the alibre assembly", attributes)?,
    ));
    let constituents = match container.stream(ctx, CONSTITUENTS_STREAM) {
        Ok(stream) => references::constituents(stream),
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(_) => None,
    };
    let own = own_reference(ctx, container)?;
    losses.extend(
        container.undecoded_assembly_streams_loss(
            ctx,
            constituents
                .as_deref()
                .is_some_and(|records| references::repeats(records, own.as_ref())),
        ),
    );
    losses.extend(reference_losses(&model, constituents.as_deref()));
    losses.extend(model_losses(&model));
    let mut build = Build {
        ir,
        fidelity: cadmpeg_ir::SourceFidelity::new(digest),
        losses,
        geometry_transferred: false,
        tolerances: Vec::new(),
        definitions: BTreeMap::new(),
        scopes: 0,
        externals: 0,
        ordinals: BTreeMap::new(),
        unplaced: Vec::new(),
        wants_datums: wants_elements || !model.constraints.is_empty(),
        elements: BTreeMap::new(),
        configurations: BTreeMap::new(),
        configured: BTreeMap::new(),
        unconfigured: Vec::new(),
        grounded: BTreeSet::new(),
        flexible: BTreeSet::new(),
        nested: BTreeMap::new(),
        nested_unread: BTreeMap::new(),
        nested_shown: BTreeMap::new(),
        nested_absent: BTreeMap::new(),
        joints: None,
    };
    let mut owned = Vec::new();
    let mut prototypes = Vec::new();
    let mut stopped = 0_usize;
    for inclusion in &model.inclusions {
        if expansion.occurrences >= expansion.limit {
            stopped += 1;
            continue;
        }
        expansion.occurrences += 1;
        ctx.charge_entities(1, "place Alibre occurrence")?;
        let prototype = component(ctx, token, anchor, inclusion, &mut build, expansion)?;
        owned.push(place(
            ctx,
            token,
            &mut build,
            &model,
            inclusion,
            prototype.clone(),
        )?);
        prototypes.push(prototype);
    }
    state_tolerances(&mut build);
    if !build.unplaced.is_empty() {
        let examples = build
            .unplaced
            .iter()
            .take(MAX_LOSS_EXAMPLES)
            .map(|(id, reason)| format!("#{id} ({reason})"))
            .collect::<Vec<_>>()
            .join(", ");
        build
            .losses
            .push(AlibreLossCode::AssemblyPlacementUnreadable.note(format!(
                "{} inclusion(s) have no readable placement and their occurrences have none: {examples}{}",
                build.unplaced.len(),
                more(build.unplaced.len())
            )));
    }
    if !build.unconfigured.is_empty() {
        let examples = build
            .unconfigured
            .iter()
            .take(MAX_LOSS_EXAMPLES)
            .map(|(id, reason)| format!("#{id} names {reason}"))
            .collect::<Vec<_>>()
            .join("; ");
        build
            .losses
            .push(AlibreLossCode::AssemblyConfigurationUnmapped.note(format!(
                "{} occurrence(s) name a configuration of their component that the decode does not state: {examples}{}",
                build.unconfigured.len(),
                more(build.unconfigured.len())
            )));
    }
    if stopped > 0 {
        build
            .losses
            .push(AlibreLossCode::AssemblyExpansionTruncated.note(format!(
                "{stopped} inclusion(s) lie past the limit of {} occurrences and were left out",
                expansion.limit
            )));
    }
    let name = model.name.clone();
    let root = ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("alibre", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    );
    constrain(&mut build, &model, &owned, &prototypes);
    let features = &build.ir.design.features;
    let stated = parameters::of_assembly(
        &model,
        &root,
        |constraint| {
            let joint = joint_id(constraint);
            features
                .iter()
                .any(|feature| feature.id == joint)
                .then_some(joint)
        },
        &mut build.losses,
    )?;
    build.ir.design.parameters.extend(stated);
    if let Some(definition) =
        build
            .ir
            .state_root_definition(ctx, root.clone(), ExternalDocument::default())?
    {
        definition.kind = Some(ProductDefinitionKind::Assembly);
        definition.source_name = name;
        definition.units = model.display_units.system();
        definition.occurrences.clone_from(&owned);
    }
    let active = configure(&mut build, &model, &owned, &prototypes, &root);
    if !build.nested_unread.is_empty() {
        let inclusions = build.nested_unread.keys().copied().collect::<Vec<_>>();
        let total = build.nested_unread.values().sum::<usize>();
        let note = format!(
            "{} inclusion(s) hide {total} component(s) of their subassembly that no occurrence \
             of a decoded subassembly answers: {}; the occurrence states no hidden state for them",
            inclusions.len(),
            numbers(&inclusions)
        );
        build
            .losses
            .push(AlibreLossCode::AssemblyNestedStateUnread.note(note));
    }
    let nested = nested_losses(&build);
    build.losses.extend(nested);
    scope(&mut build, active);
    expansion.below = Some(Below {
        members: reached(&build, &model, &owned, &prototypes),
        elements: if wants_elements {
            std::mem::take(&mut build.elements)
        } else {
            BTreeMap::new()
        },
    });
    let mut body = DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
        cadmpeg_core::decode::DecodeDepth::Design,
        build.geometry_transferred,
    ));
    body.losses = build.losses;
    Ok(Decoded {
        ir: build.ir,
        body,
        source_fidelity: build.fidelity,
    })
}

/// States the design scope of the root definition: its occurrences with their
/// grounding, the group of its joint features, the `active` configuration, and as unproduced bodies the bodies
/// of the definitions the scope spans, which no member produces. An assembly
/// with one configuration, no anchored inclusion, no flexible inclusion, no
/// occurrence in another configuration than the active one of its component, no
/// joint, and no parameter has no scope.
fn scope(build: &mut Build, active: Option<ConfigurationId>) {
    let Some(root) = build
        .ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
    else {
        return;
    };
    let parameters = &build.ir.design.parameters;
    if build.grounded.is_empty()
        && build.flexible.is_empty()
        && build.configured.is_empty()
        && active.is_none()
        && build.joints.is_none()
        && parameters
            .iter()
            .all(|parameter| parameter.scope != root.id)
    {
        return;
    }
    let occurrences = root
        .occurrences
        .iter()
        .map(|id| {
            (
                id.clone(),
                OccurrenceDesign {
                    configuration: build.configured.get(id).cloned(),
                    arrangements: Vec::new(),
                    grounded: build.grounded.contains(id).then_some(true),
                    flexible: build.flexible.contains(id).then_some(true),
                    parameters: BTreeMap::new(),
                },
            )
        })
        .collect();
    let spanned = build.ir.spanned_definitions(&root.id);
    let unproduced = build
        .ir
        .model
        .product_definitions
        .iter()
        .filter(|definition| spanned.contains(definition.id.as_str()))
        .flat_map(|definition| definition.bodies.iter().cloned())
        .collect::<BTreeSet<BodyId>>();
    let scope = DesignScope {
        definition: root.id.clone(),
        roots: build.joints.iter().cloned().collect(),
        active_configuration: active,
        active_arrangements: BTreeSet::new(),
        occurrences,
        current: Vec::new(),
        unproduced,
        unstated: None,
    };
    build.ir.design.scopes.push(scope);
}

/// The suffix of an aggregated loss that lists `total` examples up to the cap.
fn more(total: usize) -> String {
    if total > MAX_LOSS_EXAMPLES {
        format!(" and {} more", total - MAX_LOSS_EXAMPLES)
    } else {
        String::new()
    }
}

/// The losses of the nested members that differ from the file of their
/// subassembly without a hidden state of their own.
fn nested_losses(build: &Build) -> Vec<LossNote> {
    let mut losses = Vec::new();
    for (counts, code, what) in [
        (
            &build.nested_shown,
            AlibreLossCode::AssemblyNestedStateUnread,
            "component(s) as not hidden that the file of the subassembly hides; the decode assumes \
             that the component stays hidden",
        ),
        (
            &build.nested_absent,
            AlibreLossCode::AssemblyReferenceMismatch,
            "member(s) that the component file does not hold, so the file is not the one that the \
             assembly was saved with; the occurrence places the file as it is",
        ),
    ] {
        if counts.is_empty() {
            continue;
        }
        let inclusions = counts.keys().copied().collect::<Vec<_>>();
        let total = counts.values().sum::<usize>();
        losses.push(code.note(format!(
            "inclusion(s) {} list {total} {what}",
            numbers(&inclusions)
        )));
    }
    losses
}

/// The reference that the `VERSION` stream of a file states for the file.
fn own_reference<'a>(
    ctx: &DecodeContext<'a>,
    container: &AlibreContainer<'a>,
) -> Result<Option<references::Record>, CodecError> {
    match container.stream(ctx, VERSION_STREAM) {
        Ok(stream) => Ok(references::version(stream)),
        Err(error @ CodecError::ResourceLimit(_)) => Err(error),
        Err(_) => Ok(None),
    }
}

/// The losses of the references of the inclusions: their difference from the
/// `CONSTITUENTS` records, and the attributes that the decode does not map.
fn reference_losses(
    model: &Assembly,
    constituents: Option<&[references::Record]>,
) -> Vec<LossNote> {
    let mut losses = Vec::new();
    let stated = model
        .inclusions
        .iter()
        .filter_map(|inclusion| inclusion.reference.as_ref());
    if let Some(difference) =
        constituents.and_then(|records| references::difference(records, stated))
    {
        losses.push(AlibreLossCode::AssemblyReferenceMismatch.note(format!(
            "the CONSTITUENTS stream differs from the references of the inclusions, which the decode follows: {difference}"
        )));
    }
    let odd = model
        .inclusions
        .iter()
        .filter(|inclusion| !inclusion.reference_unmapped.is_empty())
        .collect::<Vec<_>>();
    if let Some(first) = odd.first() {
        let ids = odd.iter().map(|inclusion| inclusion.id).collect::<Vec<_>>();
        losses.push(AlibreLossCode::AssemblyReferenceMismatch.note(format!(
            "the reference of {} inclusion(s) states attributes that the decode does not map: {}; \
             that of inclusion #{} states attributes {:?}",
            odd.len(),
            numbers(&ids),
            first.id,
            first.reference_unmapped
        )));
    }
    losses
}

/// The inclusion numbers of an aggregated loss, up to the cap.
fn numbers(ids: &[u32]) -> String {
    let shown = ids
        .iter()
        .take(MAX_LOSS_EXAMPLES)
        .map(|id| format!("#{id}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("{shown}{}", more(ids.len()))
}

/// The losses of the assembly records that the decode does not map. Each loss
/// that could repeat for every inclusion is one loss with a count.
fn model_losses(model: &Assembly) -> Vec<LossNote> {
    let mut losses = Vec::new();
    if !model.unread.is_empty() {
        let total = model.unread.len();
        let names = model
            .unread
            .iter()
            .take(MAX_UNREAD_NAMES)
            .map(|(name, count)| format!("{name} x{count}"))
            .collect::<Vec<_>>();
        let rest = if total > MAX_UNREAD_NAMES {
            format!(" and {} more names", total - MAX_UNREAD_NAMES)
        } else {
            String::new()
        };
        losses.push(AlibreLossCode::AssemblyEntitiesUnread.note(format!(
            "the feature model holds entities that the assembly reader does not know: {}{rest}",
            names.join(", ")
        )));
    }
    losses.extend(model.losses.iter().cloned());
    losses.push(AlibreLossCode::HistoryPresentationUnmapped.note(
        match (model.display_units.length, model.display_units.angle) {
            (Some(_), Some(_)) => "document profile pairs other than Default Units and the primary length and angle units, measurement format controls, font, hatch, and version records of the assembly are not mapped",
            (Some(_), None) => "document profile pairs other than Default Units and the primary length unit, measurement format controls, font, hatch, and version records of the assembly are not mapped",
            (None, _) => "document profile pairs other than Default Units, measurement format, font, hatch, and version records of the assembly are not mapped",
        },
    ));
    if model.relation_references > 0 {
        losses.push(AlibreLossCode::AssemblyEntitiesUnread.note(format!(
            "the assembly entity lists {} reference(s) at attributes 22 and 23, which the reader does not map",
            model.relation_references
        )));
    }
    if !model.constraints.is_empty() {
        losses.extend(field_loss(&model.constraints));
    }
    if !model.unreadable.is_empty() {
        let shown = model
            .unreadable
            .iter()
            .take(MAX_LOSS_EXAMPLES)
            .cloned()
            .collect::<Vec<_>>()
            .join("; ");
        losses.push(AlibreLossCode::AssemblyRecordUnreadable.note(format!(
            "{} assembly record(s) do not read or disagree: {shown}{}",
            model.unreadable.len(),
            more(model.unreadable.len())
        )));
    }
    // With an active configuration the configurations read as design
    // configurations (`configure`); without one none can be told from the
    // base.
    let others = if model.active.is_none() {
        model.configurations.len()
    } else {
        0
    };
    if others > 0 {
        losses.push(AlibreLossCode::AssemblyConfigurationUnmapped.note(format!(
            "{others} assembly configuration(s) are not read because none is the active one"
        )));
    }
    let odd = model
        .configurations
        .iter()
        .filter(|configuration| !configuration.unmapped.is_empty())
        .collect::<Vec<_>>();
    if !odd.is_empty() {
        let shown = odd
            .iter()
            .take(MAX_LOSS_EXAMPLES)
            .map(|configuration| format!("#{} {:?}", configuration.id, configuration.unmapped))
            .collect::<Vec<_>>()
            .join(", ");
        losses.push(AlibreLossCode::AssemblyConfigurationUnmapped.note(format!(
            "{} assembly configuration(s) state attributes that the decode does not map, or list a record that is \
             neither an inclusion nor a member of the assembly: {shown}{}",
            odd.len(),
            more(odd.len())
        )));
    }
    let unmapped = model
        .inclusions
        .iter()
        .filter(|inclusion| !inclusion.unmapped.is_empty())
        .collect::<Vec<_>>();
    if !unmapped.is_empty() {
        let ids = unmapped
            .iter()
            .map(|inclusion| inclusion.id)
            .collect::<Vec<_>>();
        let first = unmapped[0];
        losses.push(AlibreLossCode::AssemblyInclusionUnmapped.note(format!(
            "{} inclusion(s) state attributes that the occurrence does not carry: {}; \
             inclusion #{} states attributes {:?}",
            unmapped.len(),
            numbers(&ids),
            first.id,
            first.unmapped
        )));
    }
    match model.default_units.as_deref() {
        Some(DEFAULT_UNITS) => {}
        Some(other) => losses.push(AlibreLossCode::AssemblyUnitUnverified.note(format!(
            "the assembly states the default units {other:?}, and the decoder reads every length in \
             the {DEFAULT_UNITS:?} that the specimens state; lengths may be off by the ratio"
        ))),
        None => losses.push(AlibreLossCode::AssemblyUnitUnverified.note(format!(
            "the assembly states no default units; the decoder reads every length in {DEFAULT_UNITS:?}"
        ))),
    }
    if let Some(problem) = &model.datum_problem {
        losses.push(AlibreLossCode::AssemblyDatumsUnread.note(format!(
            "the origin datums of the assembly are not the standard frame at the origin: {problem}; \
             the occurrences are placed in the frame the inclusions state"
        )));
    }
    // Per inclusion: the members that state a GUID, and the GUIDs they state
    // (attribute 5, and attribute 6 for a member of a subassembly).
    let guided = model
        .inclusions
        .iter()
        .filter(|inclusion| inclusion.guid.is_none())
        .map(|inclusion| {
            inclusion
                .members
                .iter()
                .map(|member| usize::from(member.guid.is_some()) + usize::from(member.nested()))
                .filter(|guids| *guids > 0)
                .fold((0_usize, 0_usize), |(members, total), guids| {
                    (members + 1, total + guids)
                })
        })
        .collect::<Vec<_>>();
    let members = guided.iter().map(|(members, _)| members).sum::<usize>();
    if members > 0 {
        let guids = guided.iter().map(|(_, guids)| guids).sum::<usize>();
        let inclusions = guided.iter().filter(|(count, _)| *count > 0).count();
        losses.push(AlibreLossCode::AssemblyMemberGuidUnmapped.note(format!(
            "{inclusions} inclusion(s) list {members} member(s) that state {guids} GUID(s) \
             (attribute 5 of DESIGNMEMBER, and attribute 6 for a member that names a member of \
             a subassembly); the inclusion has no GUID through which the occurrence can reference a native record"
        )));
    }
    losses
}

/// A component file the companion source opened.
struct Opened<'a> {
    id: String,
    name: String,
    view: View<'a>,
}

/// The largest linear and the largest angular tolerance of `stated`.
fn largest_tolerances(stated: &[(String, Tolerances)]) -> Option<Tolerances> {
    stated
        .iter()
        .map(|(_, tolerances)| *tolerances)
        .reduce(|largest, next| Tolerances {
            linear: if next.linear.get() > largest.linear.get() {
                next.linear
            } else {
                largest.linear
            },
            angular: if next.angular.get() > largest.angular.get() {
                next.angular
            } else {
                largest.angular
            },
        })
}

/// States the document tolerances of the assembly, which stores none of its
/// own: the largest that a component states. A component that states a
/// tighter value is reported.
fn state_tolerances(build: &mut Build) {
    let Some(largest) = largest_tolerances(&build.tolerances) else {
        return;
    };
    build.ir.tolerances = largest;
    for (file, tolerances) in &build.tolerances {
        if *tolerances != largest {
            build
                .losses
                .push(AlibreLossCode::AssemblyMemberToleranceUnmerged.note(format!(
                    "component {file}: states the document tolerances linear {} mm and angular {} rad; \
                     the assembly states the largest of its components, linear {} mm and angular {} rad",
                    tolerances.linear.get(),
                    tolerances.angular.get(),
                    largest.linear.get(),
                    largest.angular.get()
                )));
        }
    }
}

/// Whether a reason says that the file does not exist.
fn is_missing(reason: &str) -> bool {
    let reason = reason.to_ascii_lowercase();
    reason.contains("not found") || reason.contains("no such file")
}

/// The reason to report for a component that no extension opened: the first
/// reason that says more than that the file is missing, else the first.
fn informative(reasons: &[String]) -> String {
    let tried = EXTENSIONS.join(", ");
    match reasons.iter().find(|reason| !is_missing(reason)) {
        Some(reason) => reason.clone(),
        None => format!(
            "{} (tried the extensions {tried})",
            reasons.first().map_or("not found", String::as_str)
        ),
    }
}

/// The key of a component in the build: its file stem and document GUID.
fn definition_key(file: &str, inclusion: &Inclusion) -> (String, String) {
    (
        file.to_ascii_lowercase(),
        inclusion
            .document_id
            .as_deref()
            .map(str::to_ascii_uppercase)
            .unwrap_or_default(),
    )
}

/// The component an inclusion places: its definition in the build, decoded and
/// merged when the file is available and external when it is not.
fn component(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    anchor: Option<&str>,
    inclusion: &Inclusion,
    build: &mut Build,
    expansion: &mut Expansion,
) -> Result<ProductDefinitionId, CodecError> {
    let file = stem(&inclusion.path);
    let key = definition_key(file, inclusion);
    if let Some(definition) = build.definitions.get(&key) {
        return Ok(definition.clone());
    }
    let mut reference = ExternalDocument::path(&inclusion.path);
    reference.document_id =
        cadmpeg_core::text::NonBlankString::new(inclusion.document_id.clone().unwrap_or_default());
    let wants = build.wants_datums;
    let definition = match load(
        ctx,
        token,
        anchor,
        inclusion,
        expansion,
        wants,
        &mut build.losses,
    )? {
        Loaded::Decoded {
            opened,
            decoded,
            facts,
            below,
        } => {
            let scope = format!("m{}", next(&mut build.scopes)?);
            let mut document = reference.clone();
            document.path = cadmpeg_core::text::NonBlankString::new(opened.name.clone());
            let merged = merge_component(
                ctx,
                token,
                &mut build.ir,
                &mut build.fidelity,
                *decoded,
                &scope,
                document,
            )?;
            build.geometry_transferred |= merged.geometry_transferred;
            build
                .losses
                .extend(merged.losses.into_iter().map(|mut loss| {
                    // A loss that a subassembly restated already names its own
                    // component: extend the path and do not repeat the word.
                    loss.message = match loss.message.strip_prefix("component ") {
                        Some(inner) => format!("component {file}/{inner}"),
                        None => format!("component {file}: {}", loss.message),
                    };
                    // The kernel layer belongs to the component, not to the
                    // assembly, whose own layers hold no kernel.
                    if loss.code == AlibreLossCode::SourceDialectUnverified.kind() {
                        loss.code = AlibreLossCode::AssemblyMemberDialectUnverified.kind();
                    }
                    loss
                }));
            if let Some(tolerances) = merged.tolerances {
                build.tolerances.push((file.to_owned(), tolerances));
            }
            let below = below.scoped(ctx, &scope)?;
            build
                .nested
                .insert(merged.definition.clone(), below.members);
            build.elements.extend(below.elements);
            build.configurations.insert(
                merged.definition.clone(),
                configurations::Component::new(
                    facts.configurations,
                    &merged.definition,
                    &build.ir.design.configurations,
                ),
            );
            build.elements.insert(
                merged.definition.clone(),
                Elements {
                    datums: scoped_datums(ctx, &scope, facts.elements.datums)?,
                    refused: facts.elements.refused,
                },
            );
            merged.definition
        }
        Loaded::Absent => {
            ctx.charge_entities(1, "place Alibre external component")?;
            let id = ProductDefinitionId::compose(
                &cadmpeg_ir::identity_namespace!("alibre", "model", "product-definition"),
                cadmpeg_ir::identity_key!("external").dash(next(&mut build.externals)?),
            );
            build
                .ir
                .model
                .product_definitions
                .push(ProductDefinition::new(
                    id.clone(),
                    Storage::External(reference),
                ));
            id
        }
    };
    build.definitions.insert(key, definition.clone());
    Ok(definition)
}

/// The result of reading the component file of one inclusion.
enum Loaded<'a> {
    Decoded {
        opened: Opened<'a>,
        decoded: Box<Decoded>,
        facts: Box<Facts>,
        /// The components below a subassembly; empty for a part.
        below: Box<Below>,
    },
    Absent,
}

fn load<'a>(
    ctx: &DecodeContext<'a>,
    token: NativeToken,
    anchor: Option<&str>,
    inclusion: &Inclusion,
    expansion: &mut Expansion,
    wants_datums: bool,
    losses: &mut Vec<LossNote>,
) -> Result<Loaded<'a>, CodecError> {
    let file = stem(&inclusion.path);
    if expansion.stack.len() >= MAX_NESTING {
        losses.push(AlibreLossCode::AssemblyExpansionTruncated.note(format!(
            "component {file} lies past the nesting limit of {MAX_NESTING} files and stays external"
        )));
        return Ok(Loaded::Absent);
    }
    let name = match bare_stem(&inclusion.path) {
        Ok(name) => name,
        Err(why) => {
            losses.push(AlibreLossCode::AssemblyMemberUnavailable.note(format!(
                "component {:?} is not looked up: its stored path {:?} {why}",
                file, inclusion.path
            )));
            return Ok(Loaded::Absent);
        }
    };
    let mut reasons = Vec::new();
    // The first file of the name that is another document, and the first that
    // is already being decoded.
    let mut other = None;
    let mut open_already = None;
    for extension in extensions(inclusion.reference.as_ref().map(Reference::kind)) {
        let file_name = format!("{name}.{extension}");
        let opened = match ctx.open_companion(anchor, &file_name)? {
            CompanionLoad::Loaded { id, view } => Opened {
                id,
                name: file_name,
                view,
            },
            CompanionLoad::Unavailable(why) => {
                reasons.push(format!("{file_name}: {why}"));
                continue;
            }
        };
        let is_root = expansion
            .root
            .as_ref()
            .is_some_and(|root| *root == Sha256Digest::digest(opened.view.window()));
        if is_root || expansion.stack.contains(&opened.id) {
            // An assembly and a part of one name can stand side by side, so
            // the component can be the file of another extension.
            open_already.get_or_insert(opened.name);
            continue;
        }
        let _depth = ctx.enter_nested("decode Alibre component")?;
        expansion.stack.push(opened.id.clone());
        expansion.below = None;
        let result = decode_file(
            ctx,
            token,
            opened.view,
            &opened.id,
            inclusion.document_id.as_deref(),
            expansion,
            wants_datums,
        );
        expansion.stack.pop();
        match result {
            Ok(FileDecode::Decoded(decoded, facts)) => {
                let differs = inclusion
                    .reference
                    .as_ref()
                    .zip(facts.reference.as_ref())
                    .and_then(|(reference, own)| reference.differs(own));
                if let Some(differs) = differs {
                    losses.push(AlibreLossCode::AssemblyReferenceMismatch.note(format!(
                        "component {name}: {differs}; the occurrence places the file as it is"
                    )));
                }
                return Ok(Loaded::Decoded {
                    opened,
                    decoded,
                    facts: Box::new(facts),
                    below: Box::new(expansion.below.take().unwrap_or_default()),
                });
            }
            Ok(FileDecode::OtherDocument(actual)) => {
                if other.is_none() {
                    other = Some((opened.name, actual));
                }
            }
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(error) => {
                losses.push(
                    AlibreLossCode::AssemblyMemberUndecoded
                        .note(format!("component {name} does not decode: {error}")),
                );
                return Ok(Loaded::Absent);
            }
        }
    }
    let wanted = inclusion.document_id.as_deref().unwrap_or("of no GUID");
    losses.push(match (other, open_already) {
        (None, Some(file_name)) => AlibreLossCode::AssemblyMemberCycle.note(format!(
            "component {name}: the file {file_name} is already being decoded, and no other file of the name opens; \
             the inclusion references the document {wanted}, and the occurrence stays external"
        )),
        (Some((file_name, actual)), _) => AlibreLossCode::AssemblyMemberDocumentMismatch.note(format!(
            "the file {file_name} beside the assembly is the document {actual}, and the inclusion references the document {wanted}; \
             the occurrence stays external"
        )),
        (None, None) => AlibreLossCode::AssemblyMemberUnavailable.note(format!(
            "component {name} is not available: {}; the inclusion references the document {wanted}",
            informative(&reasons)
        )),
    });
    Ok(Loaded::Absent)
}

/// What reading one component file gave.
enum FileDecode {
    Decoded(Box<Decoded>, Facts),
    /// The file states another document GUID than the inclusion references.
    OtherDocument(String),
}

/// Decodes one component file: a part or a subassembly, when its document is
/// the one that `expected` names.
fn decode_file<'a>(
    ctx: &DecodeContext<'a>,
    token: NativeToken,
    view: View<'a>,
    id: &str,
    expected: Option<&str>,
    expansion: &mut Expansion,
    wants_datums: bool,
) -> Result<FileDecode, CodecError> {
    let container = AlibreContainer::open(ctx, view)?;
    if let (Some(expected), Some(actual)) = (expected, container.document_guid(ctx)) {
        if !actual.eq_ignore_ascii_case(expected) {
            return Ok(FileDecode::OtherDocument(actual));
        }
    }
    let mut facts = Facts {
        wants_elements: wants_datums,
        reference: own_reference(ctx, &container)?,
        ..Facts::default()
    };
    let decoded = match container.kind() {
        DocumentKind::Part => {
            crate::decode::decode_part_with_facts(ctx, token, view, &container, &mut facts)?
        }
        DocumentKind::Assembly => decode_assembly_with_facts(
            ctx,
            token,
            view,
            &container,
            Some(id),
            expansion,
            &mut facts,
        )?,
    };
    Ok(FileDecode::Decoded(Box::new(decoded), facts))
}

/// The occurrence an inclusion places, stated in the build; its identity.
fn place(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    build: &mut Build,
    model: &Assembly,
    inclusion: &Inclusion,
    prototype: ProductDefinitionId,
) -> Result<OccurrenceId, CodecError> {
    let id = OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("alibre", "model", "occurrence"),
        inclusion.id,
    );
    let transform = match inclusion.placement.as_ref() {
        Some(placement) => transform(placement),
        None => Err("no CARTESIAN_TRANSFORMATION_OPERATOR_3D".to_owned()),
    };
    if let Err(reason) = &transform {
        build.unplaced.push((inclusion.id, reason.clone()));
    }
    let transform = transform.ok();
    let configuration = model.active_configuration();
    let own = inclusion.members.iter().filter(|member| !member.nested());
    let evidence = own.clone().next().is_some();
    let hidden = own.into_iter().any(|member| {
        member.hidden
            || configuration.is_some_and(|configuration| configuration.hidden.contains(&member.id))
    });
    let file = stem(&inclusion.path);
    if let Some(name) = &inclusion.configuration {
        match configurations::used(build.configurations.get(&prototype), file, name) {
            Ok(Some(used)) => {
                build.configured.insert(id.clone(), used);
            }
            Ok(None) => {}
            Err(reason) => build.unconfigured.push((inclusion.id, reason)),
        }
    }
    let known = build.nested.get(&prototype);
    let counter = build.ordinals.entry(file.to_ascii_lowercase()).or_insert(1);
    let ordinal = next(counter)?;
    let mut occurrence = Occurrence::new(id.clone(), prototype, transform);
    occurrence.name = Some(format!("{file}<{ordinal}>"));
    if let Some(guid) = &inclusion.guid {
        ctx.charge_entities(1, "store Alibre inclusion native record")?;
        let id = Identity::new(format!("alibre:model:inclusion#{guid}"))
            .map_err(CodecError::malformed)?;
        let mut fields = serde_json::Map::new();
        fields.insert("guid".to_owned(), serde_json::Value::String(guid.clone()));
        fields.insert(
            "members".to_owned(),
            cadmpeg_core::json!(inclusion
                .members
                .iter()
                .map(|member| cadmpeg_core::json!({
                    "record": member.id,
                    "guid": member.guid,
                    "target": member.target,
                }))
                .collect::<Vec<_>>()),
        );
        let record = cadmpeg_ir::NativeRecord::new(id.clone(), fields)?;
        build
            .ir
            .native
            .own_mut(token)
            .arenas_mut()
            .entry(cadmpeg_core::nonblank_literal!("inclusions"))
            .or_default()
            .push(record);
        occurrence.native_ref = Some(id);
    }
    // A hidden member that names a member of the subassembly hides the nested
    // occurrence of that member.
    let (mut unread, mut shown, mut absent) = (0_usize, 0_usize, 0_usize);
    for member in inclusion.members.iter().filter(|member| member.nested()) {
        let answer = known.map(|members| answered(members, member));
        match (hides(configuration, member), answer) {
            (true, Some(Answer::Component(target))) => occurrence
                .overrides
                .push(nested_visibility(&target.path, false)),
            (true, _) => unread += 1,
            (false, Some(Answer::Component(target))) => shown += usize::from(target.hidden),
            (false, Some(Answer::Absent)) => absent += 1,
            (false, Some(Answer::Unreached) | None) => {}
        }
    }
    for (count, counts) in [
        (unread, &mut build.nested_unread),
        (shown, &mut build.nested_shown),
        (absent, &mut build.nested_absent),
    ] {
        if count > 0 {
            counts.insert(inclusion.id, count);
        }
    }
    // An inclusion without a member of its own states no hidden flag.
    occurrence.visible = evidence.then_some(!hidden);
    occurrence.suppressed =
        configuration.map(|configuration| configuration.suppressed.contains(&inclusion.id));
    build.ir.model.occurrences.push(occurrence);
    if inclusion.anchored {
        build.grounded.insert(id.clone());
    }
    if inclusion.flexible {
        build.flexible.insert(id.clone());
    }
    Ok(id)
}

/// Whether a member is hidden, by its own flag or by the list of a
/// configuration.
fn hides(configuration: Option<&assembly::Configuration>, member: &assembly::Member) -> bool {
    member.hidden
        || configuration.is_some_and(|configuration| configuration.hidden.contains(&member.id))
}

/// The members of the assembly with the components that they name, for a
/// parent assembly. A nested member that no component of a decoded subassembly
/// answers, and a member past the occurrence limit, has no component.
fn reached(
    build: &Build,
    model: &Assembly,
    owned: &[OccurrenceId],
    prototypes: &[ProductDefinitionId],
) -> NamedMembers {
    let configuration = model.active_configuration();
    let mut members = model
        .inclusions
        .iter()
        .flat_map(|inclusion| &inclusion.members)
        .filter_map(|member| Some((member.guid.as_ref()?.to_ascii_uppercase(), None)))
        .collect::<NamedMembers>();
    for ((inclusion, occurrence), prototype) in model.inclusions.iter().zip(owned).zip(prototypes) {
        let direct = own(configuration, inclusion, occurrence, prototype);
        let known = build.nested.get(prototype);
        for member in &inclusion.members {
            let Some(guid) = &member.guid else {
                continue;
            };
            let named = if member.nested() {
                known
                    .and_then(|known| answered(known, member).component())
                    .map(|below| Reached {
                        hidden: below.hidden || direct.hidden || hides(configuration, member),
                        ..below.through(occurrence, direct.placement)
                    })
            } else {
                Some(direct.clone())
            };
            if named.is_some() {
                members.insert(guid.to_ascii_uppercase(), named);
            }
        }
    }
    members
}

/// The component that an inclusion places itself.
fn own(
    configuration: Option<&assembly::Configuration>,
    inclusion: &Inclusion,
    occurrence: &OccurrenceId,
    prototype: &ProductDefinitionId,
) -> Reached {
    Reached {
        path: vec![occurrence.clone()],
        placement: inclusion
            .placement
            .as_ref()
            .and_then(|placement| transform(placement).ok()),
        component: prototype.clone(),
        file: stem(&inclusion.path).to_owned(),
        hidden: inclusion
            .members
            .iter()
            .any(|member| !member.nested() && hides(configuration, member)),
    }
}

/// The path through the occurrences `steps`, outermost first.
fn occurrence_path(steps: &[OccurrenceId]) -> OccurrencePath {
    OccurrencePath(
        steps
            .iter()
            .map(|step| PathStep {
                occurrence: StepRef::Occurrence(step.clone()),
                configuration: None,
            })
            .collect(),
    )
}

/// The visible state of the occurrence that `steps` reach below an occurrence
/// of the subassembly.
fn nested_visibility(steps: &[OccurrenceId], visible: bool) -> NestedOverride {
    NestedOverride {
        path: occurrence_path(steps),
        transform: None,
        suppressed: None,
        visible: Some(visible),
        representation: None,
    }
}

/// One operand of a mate, resolved to a datum of its component.
struct Operand {
    connector: JointConnector,
    /// The origin and the z axis of the connector frame in the frame of the
    /// assembly, when the occurrence has a placement.
    world: Option<([f64; 3], [f64; 3])>,
}

fn norm(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

/// The frame of a datum: its origin, its direction as the z axis, and its
/// reference direction as the x axis, or, where it has none, the x axis of
/// [`ReferenceRule::ALIBRE_DATUM`].
fn datum_frame(datum: &Datum) -> Result<Transform, String> {
    let z = datum.direction;
    if !near(norm(z), 1.0) {
        return Err("its direction is not a unit vector".to_owned());
    }
    let x = match datum.reference {
        Some(x) => x,
        None => {
            let normal = UnitVector3::normalized(Vector3::new(z[0], z[1], z[2]))
                .ok_or("its direction is not a unit vector")?;
            (*ReferenceRule::ALIBRE_DATUM.direction(normal).as_raw()).into()
        }
    };
    transform(&Placement {
        origin: datum.origin,
        axes: [x, cross(z, x), z],
        scale: 1.0,
    })
    .map_err(|why| format!("its frame is not a rigid motion: {why}"))
}

/// The origin and the unit z axis of the connector frame `local` of an
/// occurrence that `placement` places.
fn world(placement: &Transform, local: &Transform) -> Option<([f64; 3], [f64; 3])> {
    let placed = placement.compose(*local).ok()?;
    let [_, _, z] = placed.linear_columns();
    let (origin, z) = (placed.translation().get(), z.unit_nonzero()?);
    Some(([origin.x, origin.y, origin.z], [z.x, z.y, z.z]))
}

/// The connector that an operand of a mate names: a datum of the component
/// of the member, of the `wanted` kind. The component is the one that the
/// inclusion of the member places, or a component below a subassembly.
fn operand(
    build: &Build,
    model: &Assembly,
    placed: &[(OccurrenceId, ProductDefinitionId)],
    owner: &BTreeMap<u32, (usize, &assembly::Member)>,
    target: &Target,
    wanted: DatumKind,
) -> Result<Operand, String> {
    let Some(&(index, member)) = owner.get(&target.member) else {
        return Err(format!(
            "the member #{} belongs to no inclusion",
            target.member
        ));
    };
    let inclusion = &model.inclusions[index];
    let Some((occurrence, prototype)) = placed.get(index) else {
        return Err(format!(
            "the inclusion of {} lies past the occurrence limit",
            stem(&inclusion.path)
        ));
    };
    let mut component = own(
        model.active_configuration(),
        inclusion,
        occurrence,
        prototype,
    );
    if member.nested() {
        let Some(below) = build
            .nested
            .get(prototype)
            .and_then(|known| answered(known, member).component())
        else {
            return Err(format!(
                "the member #{} names a component of {} that no occurrence of a decoded subassembly answers",
                target.member, component.file
            ));
        };
        component = below.through(occurrence, component.placement);
    }
    let file = component.file.as_str();
    let signature = &target.signature;
    let datum = operands::named(
        build.elements.get(&component.component),
        file,
        signature,
        wanted,
    )?;
    let frame = datum_frame(datum).map_err(|why| format!("{signature} of {file}: {why}"))?;
    let in_assembly = component
        .placement
        .and_then(|placement| world(&placement, &frame));
    Ok(Operand {
        connector: connector(
            &component.path,
            signature,
            datum,
            &frame,
            is_guid_hyphenated(signature),
        ),
        world: in_assembly,
    })
}

/// The connector of the datum `datum` of the occurrence that `steps` reach,
/// which the text `signature` names in the component, in the frame `frame` of the
/// component. A face of the part is the entity pick of its name; an origin
/// datum is an axis or a plane, built on a pick of its GUID, with the value
/// that its frame states.
fn connector(
    steps: &[OccurrenceId],
    signature: &str,
    datum: &Datum,
    frame: &Transform,
    origin_datum: bool,
) -> JointConnector {
    let path = occurrence_path(steps);
    let target = match &datum.name {
        Some(name) if !origin_datum => PickTarget::Entity(name.clone()),
        _ => PickTarget::Native { within: None },
    };
    let pick = Picked {
        target,
        context: Some(PickContext::Occurrence(path)),
        native: NonBlankString::new(signature).map(|text| NativeName {
            codec: cadmpeg_ir::codec_id!("alibre"),
            value: NativeNameValue::Text(text),
        }),
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    };
    let selection = Selection {
        at: Anchor::Current,
        picks: Members::new(vec![pick]).map_or(Picks::Unread, Picks::Named),
        native: None,
    };
    if !origin_datum {
        return JointConnector::Entity(selection);
    }
    let rows = frame.affine_rows();
    let column = |index: usize| {
        UnitVector3::new(Vector3::new(rows[0][index], rows[1][index], rows[2][index]))
    };
    let origin = FinitePoint3::new(Point3::new(rows[0][3], rows[1][3], rows[2][3]));
    let inputs = vec![ConstructionInput {
        role: None,
        reference: Some(InputReference::Picks(selection)),
        value: None,
        reversed: None,
    }];
    match datum.kind {
        DatumKind::Plane => JointConnector::Plane(Construction {
            inputs,
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: origin
                .zip(column(2))
                .zip(column(0))
                .map(|((origin, normal), x_axis)| PlaneValue {
                    origin,
                    normal,
                    x_axis,
                }),
            resolved_in: BTreeMap::new(),
        }),
        _ => JointConnector::Axis(Construction {
            inputs,
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: origin
                .zip(column(2))
                .map(|(origin, direction)| AxisValue { origin, direction }),
            resolved_in: BTreeMap::new(),
        }),
    }
}

/// The id of the joint that `constraint` states.
fn joint_id(constraint: &Constraint) -> FeatureId {
    FeatureId::compose(
        &cadmpeg_ir::identity_namespace!("alibre", "design", "feature"),
        constraint.id,
    )
}

/// The joint that a constraint states, or the reason it states none.
fn mate(
    build: &Build,
    model: &Assembly,
    placed: &[(OccurrenceId, ProductDefinitionId)],
    owner: &BTreeMap<u32, (usize, &assembly::Member)>,
    constraint: &Constraint,
) -> Result<Feature, String> {
    let wanted = match constraint.kind {
        MateKind::Concentric => DatumKind::Axis,
        MateKind::Coincident | MateKind::Distance | MateKind::Angle => DatumKind::Plane,
    };
    if let Some(code) = constraint.odd_code {
        return Err(format!(
            "attribute 7 states {code}, which is not the integer of a {} mate",
            constraint.kind.word()
        ));
    }
    let [second] = constraint.others.as_slice() else {
        return Err(format!(
            "the operation lists {} further operand(s), and a joint has two",
            constraint.others.len()
        ));
    };
    let mut reasons = Vec::new();
    let mut operands = Vec::new();
    for (position, target) in [&constraint.first, second].into_iter().enumerate() {
        match operand(build, model, placed, owner, target, wanted) {
            Ok(operand) => operands.push(operand),
            Err(reason) => reasons.push(format!("operand {}: {reason}", position + 1)),
        }
    }
    let Ok([first, second]) = <[Operand; 2]>::try_from(operands) else {
        return Err(reasons.join("; "));
    };
    let (kind, alignment) = match constraint.kind {
        MateKind::Concentric => {
            let (Some((origin0, z0)), Some((origin1, z1))) = (first.world, second.world) else {
                return Err("an occurrence has no placement to state the axes in".to_owned());
            };
            // The axes of a concentric mate coincide in the placements of
            // the file: parallel, and the second origin on the first axis.
            let apart = [
                origin1[0] - origin0[0],
                origin1[1] - origin0[1],
                origin1[2] - origin0[2],
            ];
            let along = dot(apart, z0);
            let off = norm([
                apart[0] - along * z0[0],
                apart[1] - along * z0[1],
                apart[2] - along * z0[2],
            ]);
            if !near(dot(z0, z1).abs(), 1.0) {
                return Err("the axes are not parallel in the placements of the file".to_owned());
            }
            if !near(off, 0.0) {
                return Err(format!(
                    "the placements of the file put the axes {off} mm apart, and a concentric mate holds them together"
                ));
            }
            (JointKind::Concentric, None)
        }
        kind => {
            let (Some((origin0, z0)), Some((origin1, z1))) = (first.world, second.world) else {
                return Err("an occurrence has no placement to state the planes in".to_owned());
            };
            let alignment = dot(z0, z1);
            if kind == MateKind::Angle {
                // The angle between the outward normals of the two planes.
                let stated = constraint.value.unwrap_or_default();
                let held = alignment.clamp(-1.0, 1.0).acos();
                if !near(held, stated) {
                    return Err(format!(
                        "the placements of the file put the plane normals {held} rad apart, and the mate states {stated} rad"
                    ));
                }
                let angle = Angle::new(stated)
                    .ok_or_else(|| "the angle of the mate is not finite".to_owned())?;
                let angle = parameters::driver(model, constraint)
                    .map_or(Dimension::Literal(angle), Dimension::Parameter);
                (
                    JointKind::Angle {
                        angle: Some(angle),
                        limits: None,
                    },
                    None,
                )
            } else {
                let sense = if near(alignment, 1.0) {
                    Alignment::Aligned
                } else if near(alignment, -1.0) {
                    Alignment::Opposed
                } else {
                    return Err(
                        "the planes are not parallel in the placements of the file".to_owned()
                    );
                };
                let separation = dot(
                    [
                        origin1[0] - origin0[0],
                        origin1[1] - origin0[1],
                        origin1[2] - origin0[2],
                    ],
                    z0,
                );
                let offset = match constraint.value {
                    Some(distance) if !near(separation.abs(), distance) => {
                        return Err(format!(
                            "the placements of the file put the planes {separation} mm apart, and the mate states {distance} mm"
                        ));
                    }
                    Some(distance) => {
                        let length = Length::new(separation).ok_or_else(|| {
                            "the separation of the planes is not finite".to_owned()
                        })?;
                        // The parameter holds the distance without its side.
                        Some(match parameters::driver(model, constraint) {
                            None => Dimension::Literal(length),
                            Some(driver) if near(separation, distance) => {
                                Dimension::Parameter(driver)
                            }
                            Some(driver) => Dimension::Negated(driver),
                        })
                    }
                    None if !near(separation, 0.0) => {
                        return Err(format!(
                            "the placements of the file put the planes {separation} mm apart, and a coincident mate holds them together"
                        ));
                    }
                    None => None,
                };
                (JointKind::Coincident { offset }, Some(sense))
            }
        }
    };
    Ok(Feature {
        unstated: None,
        id: joint_id(constraint),
        name: NonBlankString::new(constraint.name.clone()).map(|name| name.as_str().to_owned()),
        suppressed: None,
        definition: FeatureDefinition {
            operation: FeatureOperation::Joint(Box::new(Joint {
                connectors: [first.connector, second.connector],
                kind,
                alignment,
                native_options: NativeOptions::from([(
                    cadmpeg_ir::codec_name!("alibre:mate-logicals"),
                    NativeOption::List(
                        constraint
                            .flags
                            .iter()
                            .map(|flag| NativeOption::Bool(Dimension::Literal(*flag)))
                            .collect(),
                    ),
                )]),
                source_settings: NativeOptions::new(),
            })),
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        native_ref: None,
    })
}

/// The kind of a constraint with its stated value: millimetres for a distance,
/// radians for an angle.
fn describe(constraint: &Constraint) -> String {
    match (constraint.kind, constraint.value) {
        (MateKind::Distance, Some(value)) => format!("distance {value} mm"),
        (MateKind::Angle, Some(value)) => format!("angle {value} rad"),
        (kind, _) => kind.word().to_owned(),
    }
}

/// The loss for the constraints that state fields other than the values of
/// their class, which no joint carries.
fn field_loss(constraints: &[Constraint]) -> Option<LossNote> {
    let deviating = constraints
        .iter()
        .filter(|constraint| !constraint.deviations.is_empty())
        .collect::<Vec<_>>();
    if deviating.is_empty() {
        return None;
    }
    let shown = deviating
        .iter()
        .take(MAX_LOSS_EXAMPLES)
        .map(|constraint| {
            format!(
                "#{} {:?} states {}",
                constraint.id,
                constraint.name,
                constraint.deviations.join(", ")
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    Some(AlibreLossCode::AssemblyConstraintFieldUnmapped.note(format!(
        "{} of {} constraint(s) state fields that differ from the values of their class and that no joint carries: {shown}{}",
        deviating.len(),
        constraints.len(),
        more(deviating.len())
    )))
}

/// Places the joints of the constraints and reports the constraints that
/// state none.
fn constrain(
    build: &mut Build,
    model: &Assembly,
    owned: &[OccurrenceId],
    prototypes: &[ProductDefinitionId],
) {
    if model.constraints.is_empty() {
        return;
    }
    let placed = owned
        .iter()
        .cloned()
        .zip(prototypes.iter().cloned())
        .collect::<Vec<_>>();
    let mut owner = BTreeMap::new();
    for (index, inclusion) in model.inclusions.iter().enumerate() {
        for member in &inclusion.members {
            owner.insert(member.id, (index, member));
        }
    }
    let mut unresolved = Vec::new();
    let mut joints = Vec::new();
    for constraint in &model.constraints {
        match mate(build, model, &placed, &owner, constraint) {
            Ok(joint) => joints.push(joint),
            Err(reason) => unresolved.push(format!(
                "#{} {:?} ({}): {reason}",
                constraint.id,
                constraint.name,
                describe(constraint)
            )),
        }
    }
    if !joints.is_empty() {
        joints.sort_by(|a, b| a.id.cmp(&b.id));
        let group = ContainerId::from(Identity::compose(
            &cadmpeg_ir::identity_namespace!("alibre", "design", "container"),
            cadmpeg_ir::identity_key!("constraints"),
        ));
        build.ir.design.containers.push(Container::Unordered {
            name: None,
            id: group.clone(),
            kind: UnorderedKind::Group,
            members: joints
                .iter()
                .map(|joint| Member::Feature(joint.id.clone()))
                .collect(),
        });
        build.ir.design.features.extend(joints);
        build.joints = Some(group);
    }
    if !unresolved.is_empty() {
        let shown = unresolved
            .iter()
            .take(MAX_LOSS_EXAMPLES)
            .cloned()
            .collect::<Vec<_>>()
            .join("; ");
        build
            .losses
            .push(AlibreLossCode::AssemblyConstraintUnresolved.note(format!(
                "{} of {} constraint(s) state no joint: {shown}{}",
                unresolved.len(),
                model.constraints.len(),
                more(unresolved.len())
            )));
    }
}

/// The suppressed state of an inclusion in a configuration, and its
/// visibility: `None` for an inclusion with no member of its own.
fn state(configuration: &assembly::Configuration, inclusion: &Inclusion) -> (bool, Option<bool>) {
    let mut own = inclusion.members.iter().filter(|member| !member.nested());
    let hidden = own
        .clone()
        .any(|member| member.hidden || configuration.hidden.contains(&member.id));
    (
        configuration.suppressed.contains(&inclusion.id),
        own.next().map(|_| !hidden),
    )
}

/// States the configurations of an assembly that holds more than one as
/// design configurations of its root definition. The occurrences state the
/// active configuration, so each other configuration holds the occurrences
/// whose suppressed or visible state differs.
fn configure(
    build: &mut Build,
    model: &Assembly,
    owned: &[OccurrenceId],
    prototypes: &[ProductDefinitionId],
    root: &ProductDefinitionId,
) -> Option<ConfigurationId> {
    let active = model.active?;
    if model.configurations.len() < 2 {
        return None;
    }
    let namespace = cadmpeg_ir::identity_namespace!("alibre", "model", "configuration");
    let base = &model.configurations[active];
    let mut records = Vec::new();
    for (at, configuration) in model.configurations.iter().enumerate() {
        let mut overrides = Overrides::default();
        if at != active {
            for ((inclusion, occurrence), prototype) in
                model.inclusions.iter().zip(owned).zip(prototypes)
            {
                let (suppressed, visible) = state(configuration, inclusion);
                let (base_suppressed, base_visible) = state(base, inclusion);
                let suppressed = (suppressed != base_suppressed).then_some(suppressed);
                let visible = if visible == base_visible {
                    None
                } else {
                    visible
                };
                // The occurrence states the flag of the inclusion; a
                // configuration that lists another state overrides it.
                let flexible = configuration
                    .flexible
                    .as_ref()
                    .map(|listed| listed.contains(&inclusion.id))
                    .filter(|listed| *listed != inclusion.flexible);
                let known = build.nested.get(prototype);
                let mut nested = Vec::new();
                let mut unread = 0_usize;
                for member in inclusion.members.iter().filter(|member| member.nested()) {
                    let hidden = hides(Some(configuration), member);
                    if hidden == hides(Some(base), member) {
                        continue;
                    }
                    match known.and_then(|members| answered(members, member).component()) {
                        Some(target) => {
                            nested.push(nested_visibility(&target.path, !hidden));
                        }
                        None => unread += 1,
                    }
                }
                if unread > 0 {
                    let count = build.nested_unread.entry(inclusion.id).or_default();
                    *count = (*count).max(unread);
                }
                if suppressed.is_some()
                    || visible.is_some()
                    || flexible.is_some()
                    || !nested.is_empty()
                {
                    overrides.occurrences.insert(
                        occurrence.clone(),
                        OccurrenceOverride {
                            suppressed,
                            visible,
                            representation: None,
                            transform: None,
                            configuration: None,
                            prototype: None,
                            grounded: None,
                            flexible,
                            nested,
                        },
                    );
                }
            }
        }
        records.push(DesignConfiguration {
            id: ConfigurationId::compose(&namespace, configuration.id),
            scope: root.clone(),
            name: cadmpeg_core::text::NonBlankString::new(configuration.name.clone()),
            position: configuration.position,
            parent: None,
            comment: None,
            overrides,
            active_arrangements: BTreeSet::new(),
            materials: Vec::new(),
            unstated: None,
            native_ref: None,
        });
    }
    build.ir.design.configurations.extend(records);
    Some(ConfigurationId::compose(&namespace, base.id))
}

/// Whether two values agree within the axis tolerance; a value that is
/// not a number agrees with nothing.
fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= AXIS_TOLERANCE
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The placement of a component, in millimetres. The operator maps a point `p`
/// of the component to `origin + scale * (p.x * x + p.y * y + p.z * z)`, so the
/// scaled images of the local axes are the columns of the linear part. The
/// error names why the operator states no placement.
fn transform(placement: &Placement) -> Result<Transform, String> {
    let [x, y, z] = placement
        .axes
        .map(|axis| axis.map(|value| value * placement.scale));
    let [ox, oy, oz] = placement.origin;
    Transform::affine([
        [x[0], y[0], z[0], ox],
        [x[1], y[1], z[1], oy],
        [x[2], y[2], z[2], oz],
    ])
    .ok_or("a value is not finite")?
    .component_placement(AXIS_TOLERANCE)
    .ok_or_else(|| "the images of the axes are not orthogonal and equally long".to_owned())
}

#[cfg(test)]
mod tests {
    use super::{bare_stem, decode_assembly, informative, stem, transform, Expansion};
    use crate::assembly::Placement;
    use crate::container::AlibreContainer;
    use crate::integration_tests::assembly::{Files, ASM_REPEAT};
    use crate::loss::AlibreLossCode;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    #[test]
    fn the_expansion_stops_at_the_occurrence_limit_and_says_so() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(ASM_REPEAT, &arena, &policy).unwrap();
        let files = Files::corpus();
        let ctx = ctx.with_companions(&files);
        let container = AlibreContainer::open(&ctx, root).unwrap();
        let mut expansion = Expansion {
            limit: 3,
            ..Expansion::default()
        };
        let decoded = decode_assembly(
            &ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::AlibreCodec),
            root,
            &container,
            None,
            &mut expansion,
        )
        .unwrap();
        assert_eq!(decoded.ir.model.occurrences.len(), 3);
        let cut: Vec<_> = decoded
            .body
            .losses
            .iter()
            .filter(|loss| loss.code == AlibreLossCode::AssemblyExpansionTruncated.kind())
            .collect();
        assert_eq!(cut.len(), 1);
        assert!(
            cut[0]
                .message
                .starts_with("1 inclusion(s) lie past the limit of 3 occurrences"),
            "{}",
            cut[0].message
        );
    }

    #[test]
    fn a_stored_path_names_its_file_after_the_last_separator() {
        assert_eq!(stem("D:/a/b/asm_box"), "asm_box");
        assert_eq!(stem("C:\\parts\\bracket"), "bracket");
        assert_eq!(stem("plain"), "plain");
    }

    #[test]
    fn only_a_bare_name_is_looked_up() {
        assert_eq!(bare_stem("D:/a/b/asm_box"), Ok("asm_box"));
        assert_eq!(bare_stem("C:\\parts\\my part (2)"), Ok("my part (2)"));
        for hostile in [
            "",
            "a/",
            "a/.",
            "a/..",
            "..\\..",
            "x/%2e%2e%2fsecret%2fpart",
            "%2fhome%2fu%2fother",
            "a/b%",
            "C:evil",
            "a/b\0c",
            "a/b\tc",
            "a/b\u{85}c",
        ] {
            assert!(bare_stem(hostile).is_err(), "{hostile:?}");
        }
        assert!(bare_stem(&"x".repeat(256)).is_err());
        assert!(bare_stem(&"x".repeat(255)).is_ok());
    }

    #[test]
    fn the_most_informative_reason_is_reported() {
        let missing = vec!["a.AD_PRT: not found".to_owned(); 4];
        let text = informative(&missing);
        assert!(text.starts_with("a.AD_PRT: not found"), "{text}");
        assert!(text.contains("AD_PRT, AD_ASM, ad_prt, ad_asm"), "{text}");
        let mixed = vec![
            "x: No such file or directory (os error 2)".to_owned(),
            "x: exceeds the remaining input budget of 5 bytes".to_owned(),
        ];
        assert_eq!(
            informative(&mixed),
            "x: exceeds the remaining input budget of 5 bytes"
        );
    }

    fn placement(axes: [[f64; 3]; 3], scale: f64) -> Placement {
        Placement {
            origin: [10.0, 20.0, 30.0],
            axes,
            scale,
        }
    }

    #[test]
    fn a_rotated_operator_is_a_rigid_transform_with_axis_images_as_columns() {
        // +90 deg about +Z: local x -> +y, local y -> -x.
        let turned = transform(&placement(
            [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            1.0,
        ))
        .unwrap();
        assert_eq!(
            turned.affine_rows(),
            [
                [0.0, -1.0, 0.0, 10.0],
                [1.0, 0.0, 0.0, 20.0],
                [0.0, 0.0, 1.0, 30.0]
            ]
        );
        // A rounding error of the export is within the tolerance.
        assert!(transform(&placement(
            [
                [6.123_031_769_111_89e-17, 1.0, 0.0],
                [-1.0, 6.123_031_769_111_89e-17, 0.0],
                [0.0, 0.0, 1.0]
            ],
            1.0
        ))
        .is_ok());
    }

    #[test]
    fn a_mirrored_or_scaled_operator_is_kept_and_a_sheared_one_is_not() {
        let sheared = transform(&placement(
            [[1.0, 0.0, 0.0], [0.5, 1.0, 0.0], [0.0, 0.0, 1.0]],
            1.0,
        ));
        assert!(sheared.is_err());
        let mirrored = transform(&placement(
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]],
            1.0,
        ))
        .unwrap();
        assert_eq!(
            mirrored.affine_rows(),
            [
                [1.0, 0.0, 0.0, 10.0],
                [0.0, 1.0, 0.0, 20.0],
                [0.0, 0.0, -1.0, 30.0]
            ]
        );
        let scaled = transform(&placement(
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            2.0,
        ))
        .unwrap();
        assert_eq!(
            scaled.affine_rows(),
            [
                [2.0, 0.0, 0.0, 10.0],
                [0.0, 2.0, 0.0, 20.0],
                [0.0, 0.0, 2.0, 30.0]
            ]
        );
        let short = transform(&placement(
            [[0.5, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            1.0,
        ));
        assert!(short.is_err());
        let third = transform(&placement(
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, f64::NAN]],
            1.0,
        ));
        assert!(third.is_err());
    }

    #[test]
    fn the_largest_linear_and_angular_tolerance_of_the_components_apply() {
        let stated = |linear, angular| {
            (
                "part".to_owned(),
                cadmpeg_ir::units::Tolerances::new(linear, angular)
                    .expect("positive finite tolerances"),
            )
        };
        assert_eq!(super::largest_tolerances(&[]), None);
        assert_eq!(
            super::largest_tolerances(&[stated(1.0e-5, 1.0e-12), stated(1.0e-7, 1.0e-10)]),
            Some(stated(1.0e-5, 1.0e-10).1)
        );
    }
}

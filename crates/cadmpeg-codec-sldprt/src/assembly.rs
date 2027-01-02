// SPDX-License-Identifier: Apache-2.0
//! Assembly product structure from the `swXmlContents/COMPINSTANCETREE` section
//! (`docs/formats/sldprt.md` §11).
//!
//! The section is a `swSolidWorks` XML document. `swHeader/swFile` lists the
//! assembly document and every document it references. `swModelList/swModel`
//! holds one model for each (document, configuration) pair; the
//! `swReference` children of an assembly model are its placed component
//! instances, and each names its component model through `swModelRef`. The
//! models form a directed acyclic graph, so one sub-assembly model can be
//! placed more than once; the occurrence tree expands every path from the
//! model of the active configuration.
//!
//! `swTransform` is a 4x4 matrix for row vectors (`p' = p M`) in metres, and
//! it places the instance relative to the assembly model that contains it.
//!
//! A document without this section can list its components in its configuration
//! stream ([`listed`]).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::collections::insert_consistent;
use cadmpeg_core::decode::insert_unique;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, DecodeDepth, Product};
use cadmpeg_core::error::readable;
use cadmpeg_core::text::decimal_number;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Decoded;
use cadmpeg_ir::design::container::Folder;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::ids::{BodyId, IdentityKey, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::{Occurrence, ProductDefinition};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::unknown::part::{Cause, GivenUpPart};
use cadmpeg_ir::CadIr;
use cadmpeg_ir::ExternalDocument;

use cadmpeg_core::bytes::contains;

use crate::container::{
    active_configuration_index, component_body_section, is_embedded_document, section_payload,
    unwrapped_name, virtual_component_key, xml_text_checked, ContainerScan,
};
use crate::dialect::walk_version;
use crate::loss::{named, SldprtLossCode};
use crate::sole::{sole, unanimous};
use crate::stored::NATIVE_TO_IR;

use self::native::{
    NativeAssembly, NativeDefinition, NativePlacement, NativePrototype, TreeSection,
};
use self::solved::{Arrangement, DisplayPlacements};

mod component_bodies;
mod flexible_shape;
mod joints;
mod listed;
mod mates;
mod mirror;
pub(crate) mod native;
mod nested_visibility;
mod solved;

const TREE_SECTION: &str = "swXmlContents/COMPINSTANCETREE";
const MATES_PREFIX: &str = "contents/config-";
const MATES_SUFFIX: &str = "-mateslist";
const MATE_CLASS_TOKEN: &[u8] = b"moMate";
const KEYWORDS_SECTION: &str = "swXmlContents/KeyWords";
const CONFIG_PREFIX: &str = "Contents/Config-";
const RESOLVED_FEATURES_SUFFIX: &str = "-ResolvedFeatures";
const EPS_HOMOGENEOUS_COLUMN: f64 = 1e-9;
const EPS_PLACEMENT_SIMILARITY: f64 = 1e-6;
/// Two world placements agree when each translation is within this many
/// millimetres and each rotation coefficient within [`EPS_SAME_ROTATION`].
const EPS_SAME_TRANSLATION_MM: f64 = 1e-6;
const EPS_SAME_ROTATION: f64 = 1e-9;

fn same_placement(left: Transform, right: Transform) -> bool {
    left.agrees_with(right, EPS_SAME_TRANSLATION_MM, EPS_SAME_ROTATION)
}

#[derive(Debug)]
pub(crate) struct AssemblyProjection {
    definitions: Vec<ProductDefinition>,
    links: Vec<native::AssemblyLink>,
    occurrences: Vec<Occurrence>,
    losses: Vec<LossNote>,
    given_up: Vec<GivenUpPart>,
    mates: Vec<mates::MateRecord>,
    flexible_parts: Vec<flexible_shape::FlexiblePart>,
    joints: Vec<Feature>,
    carries_parasolid: bool,
    virtual_sites: Vec<(ProductDefinitionId, String, String)>,
    root_instances: Vec<mirror::RootInstance>,
    mirrors: Vec<mirror::ProjectedMirror>,
    keeps_design: bool,
    user_components: Vec<component_bodies::UserComponent>,
    changed_components: Vec<component_bodies::ChangedComponent>,
}

/// The sections whose bodies the components of an assembly own, by site key.
#[derive(Debug, Default)]
pub(crate) struct ComponentSites {
    /// The documents of the placed virtual components.
    pub(crate) documents: BTreeSet<String>,
    /// The changed bodies that a component shows. `None` where the document
    /// places no component, so that it joins none of these sections.
    pub(crate) changed: Option<BTreeSet<String>>,
}

impl ComponentSites {
    pub(crate) fn is_empty(&self) -> bool {
        self.documents.is_empty() && self.changed.as_ref().is_none_or(BTreeSet::is_empty)
    }
}

/// The bodies of `ir` that come from each of `sites`, by the qualifier that
/// ends their identities.
fn bodies_by_site<'s>(
    ir: &CadIr,
    sites: impl IntoIterator<Item = &'s str>,
) -> BTreeMap<&'s str, Vec<BodyId>> {
    let mut held = sites
        .into_iter()
        .map(|site| (site, Vec::new()))
        .collect::<BTreeMap<_, _>>();
    if held.is_empty() {
        return held;
    }
    for body in &ir.geometry.bodies {
        let id = body.id.as_str();
        for (at, _) in id.match_indices('@') {
            if let Some(bodies) = at
                .checked_add(1)
                .and_then(|start| id.get(start..))
                .and_then(|site| held.get_mut(site))
            {
                bodies.push(body.id.clone());
            }
        }
    }
    held
}

const PART_MODEL_ABSENT: [SldprtLossCode; 3] = [
    SldprtLossCode::GeometryParasolidNotTransferred,
    SldprtLossCode::TopologyGraphNotTransferred,
    SldprtLossCode::ContainerNoParasolidStream,
];

impl AssemblyProjection {
    pub(crate) fn apply(
        mut self,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        decoded: &mut Decoded,
    ) -> Result<(), CodecError> {
        let mut bodiless = Vec::new();
        if !self.virtual_sites.is_empty() {
            let sites = bodies_by_site(
                &decoded.ir,
                self.virtual_sites.iter().map(|(_, site, _)| site.as_str()),
            );
            let mut targets = BTreeMap::new();
            for target in &mut self.definitions {
                targets.entry(&target.id).or_insert(&mut target.bodies);
            }
            for (definition, site, name) in &self.virtual_sites {
                let bodies = &sites[site.as_str()];
                if bodies.is_empty() {
                    bodiless.push(name.clone());
                }
                if let Some(target) = targets.get_mut(definition) {
                    (**target).clone_from(bodies);
                }
            }
        }
        if !bodiless.is_empty() {
            self.losses.push(
                SldprtLossCode::AssemblyVirtualComponentsNotTransferred.note(format!(
                    "{} virtual component document(s) of this assembly give no decoded body: {}.",
                    bodiless.len(),
                    named(&bodiless)
                )),
            );
        }
        self.state_changed_components(ctx, &decoded.ir)?;
        if self.keeps_design {
            self.join_root(&mut decoded.ir);
        }
        decoded
            .ir
            .model
            .product_definitions
            .extend(self.definitions);
        if !self.carries_parasolid && !self.occurrences.is_empty() {
            let absent = PART_MODEL_ABSENT.map(SldprtLossCode::kind);
            decoded
                .body
                .losses
                .retain(|loss| !absent.contains(&loss.code));
        }
        decoded.ir.model.occurrences.extend(self.occurrences);
        if ctx.wants_native("sldprt") && !self.links.is_empty() {
            decoded
                .ir
                .native
                .own_mut(token)
                .set_arena(ctx, "assembly_links", &self.links)?;
        }
        if !ctx.wants_native("sldprt") {
            let referenced = self
                .joints
                .iter()
                .filter_map(|joint| joint.native_ref.as_ref())
                .map(cadmpeg_ir::ids::Identity::as_str)
                .collect::<BTreeSet<_>>();
            self.mates
                .retain(|mate| referenced.contains(mate.id.as_str()));
        }
        if !self.mates.is_empty() {
            decoded
                .ir
                .native
                .own_mut(token)
                .set_arena(ctx, mates::ARENA, &self.mates)?;
        }
        if !self.flexible_parts.is_empty() {
            decoded.ir.native.own_mut(token).set_arena(
                ctx,
                flexible_shape::ARENA,
                &self.flexible_parts,
            )?;
        }
        let root = decoded.ir.state_root_definition(
            ctx,
            root_definition_id(),
            ExternalDocument::default(),
        )?;
        if let Some(root) = root.map(|root| root.id.clone()) {
            let mirrors = if self.keeps_design {
                type_mirrors(&mut decoded.ir, self.mirrors, &mut self.losses)
            } else {
                self.mirrors
            };
            state_mirrors(ctx, &mut decoded.ir, &root, mirrors)?;
        }
        if ctx.depth() != DecodeDepth::Geometry && !self.joints.is_empty() {
            state_joints(decoded, std::mem::take(&mut self.joints))?;
        }
        decoded.body.losses.extend(self.losses);
        GivenUpPart::commit_all(
            self.given_up,
            ctx,
            &mut decoded.ir,
            &mut decoded.source_fidelity,
            &mut decoded.body.losses,
        )?;
        decoded.ir.finalize();
        Ok(())
    }

    /// Gives the components to the root definition that the design of the
    /// document has, so that the document has one root. A body of a virtual
    /// component stays with that component only.
    fn join_root(&mut self, ir: &mut CadIr) {
        let Some(root) = ir
            .model
            .product_definitions
            .iter_mut()
            .find(|definition| definition.is_root())
        else {
            return;
        };
        let Some(index) = self.definitions.iter().position(ProductDefinition::is_root) else {
            return;
        };
        let assembly = self.definitions.remove(index);
        root.occurrences.extend(assembly.occurrences);
        if root.source_name.is_none() {
            root.source_name = assembly.source_name;
        }
        let held = self
            .definitions
            .iter()
            .flat_map(|definition| &definition.bodies)
            .collect::<BTreeSet<_>>();
        root.bodies.retain(|body| !held.contains(body));
    }

    /// Whether the design of the document is transferred beside its components.
    pub(crate) fn keeps_design(&self) -> bool {
        self.keeps_design
    }

    pub(crate) fn virtual_site_keys(&self) -> BTreeSet<String> {
        self.virtual_sites
            .iter()
            .map(|(_, site, _)| site.clone())
            .collect()
    }

    /// The sections whose bodies the components own.
    pub(crate) fn component_sites(&self) -> ComponentSites {
        let changed = self.changed_components.iter();
        ComponentSites {
            documents: self.virtual_site_keys(),
            changed: (!self.occurrences.is_empty())
                .then(|| changed.map(|component| component.site.clone()).collect()),
        }
    }

    fn state_listed_mirrors(
        &mut self,
        listed: &[mirror::ListedMirror],
        streams: mirror::Streams<'_>,
    ) {
        self.mirrors = mirror::project(listed, streams, &self.root_instances);
        let untyped = self
            .mirrors
            .iter()
            .filter_map(|mirror| {
                let why = mirror.untyped?;
                let name = mirror.feature.name.as_deref().unwrap_or("unnamed");
                Some(format!("{name} ({why})"))
            })
            .collect::<Vec<_>>();
        if !untyped.is_empty() {
            self.losses
                .push(SldprtLossCode::AssemblyMirrorNotTyped.note(format!(
                    "{} component mirror feature(s) are stated without their operands: {}.",
                    untyped.len(),
                    named(&untyped)
                )));
        }
    }

    #[cfg(test)]
    pub(crate) fn occurrences(&self) -> &[Occurrence] {
        &self.occurrences
    }

    #[cfg(test)]
    pub(crate) fn definitions(&self) -> &[ProductDefinition] {
        &self.definitions
    }

    #[cfg(test)]
    pub(crate) fn losses(&self) -> &[LossNote] {
        &self.losses
    }

    #[cfg(test)]
    fn mates(&self) -> &[mates::MateRecord] {
        &self.mates
    }

    #[cfg(test)]
    fn joints(&self) -> &[Feature] {
        &self.joints
    }

    #[cfg(test)]
    pub(crate) fn given_up(&self) -> &[GivenUpPart] {
        &self.given_up
    }
}

/// Gives the operands of the component mirrors to the features of the design
/// that are these mirrors, and returns the mirrors without one. A mirror and
/// its feature have the same name, which no other mirror has. A feature whose
/// mirror has no operands keeps its native definition.
fn type_mirrors(
    ir: &mut CadIr,
    mirrors: Vec<mirror::ProjectedMirror>,
    losses: &mut Vec<LossNote>,
) -> Vec<mirror::ProjectedMirror> {
    let kind = format!("sldprt:{}", mirror::KEYWORD_TYPE);
    let mut features = BTreeMap::<String, Option<&mut Feature>>::new();
    for feature in &mut ir.design.features {
        let FeatureOperation::Native { kind: own, .. } = &feature.definition.operation else {
            continue;
        };
        if own.as_str() != kind {
            continue;
        }
        if let Some(name) = feature.name.clone() {
            insert_unique(&mut features, name, feature);
        }
    }
    let mut names = BTreeMap::<Option<String>, usize>::new();
    for mirror in &mirrors {
        let count = names.entry(mirror.feature.name.clone()).or_default();
        if let Some(next) = count.checked_add(1) {
            *count = next;
        }
    }
    let mut left = Vec::new();
    for mirror in mirrors {
        let name = mirror.feature.name.as_ref();
        let feature = name
            .filter(|_| names.get(&mirror.feature.name) == Some(&1))
            .and_then(|name| features.get_mut(name)?.as_mut());
        match feature {
            Some(feature) if mirror.untyped.is_none() => {
                let values = feature
                    .definition
                    .operation
                    .native_options_mut()
                    .map(|options| options.keys().map(ToString::to_string).collect::<Vec<_>>())
                    .unwrap_or_default();
                if !values.is_empty() {
                    losses.push(SldprtLossCode::DesignNativeValueOmitted.note(format!(
                        "feature {}: the component mirror does not state its native value(s) {}.",
                        feature.id,
                        named(&values)
                    )));
                }
                feature.definition = mirror.feature.definition;
                feature.unstated = mirror.feature.unstated;
            }
            Some(_) => {}
            None => left.push(mirror),
        }
    }
    left
}

fn state_mirrors(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    root: &ProductDefinitionId,
    mirrors: Vec<mirror::ProjectedMirror>,
) -> Result<(), CodecError> {
    if mirrors.is_empty() {
        return Ok(());
    }
    let mirror_charge = cadmpeg_core::decode::u64_from_index(mirrors.len())
        .checked_add(2)
        .ok_or_else(|| CodecError::malformed("mirror entity charge overflow"))?;
    ctx.charge_entities(mirror_charge, "project SolidWorks component mirrors")?;
    let container: ContainerId = "sldprt:assembly:container#mirrors"
        .to_string()
        .try_into()
        .map_err(|_| CodecError::malformed("the mirror container id is not an id"))?;
    let features = mirrors
        .into_iter()
        .map(|mirror| mirror.feature)
        .collect::<Vec<_>>();
    ir.add_scope_group(root, container, features);
    Ok(())
}

fn listed_mirrors(
    ctx: &DecodeContext<'_>,
    keywords: Option<&[u8]>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<mirror::ListedMirror>, CodecError> {
    let Some(decoded) = keywords.and_then(xml_text_checked) else {
        return Ok(Vec::new());
    };
    if decoded.utf16_damaged {
        losses.push(crate::container::utf16_damage_note(KEYWORDS_SECTION));
    }
    let Some(document) = readable(ctx.parse_xml(
        decoded.text.as_ref(),
        "parse SolidWorks mirror feature list",
    ))?
    else {
        return Ok(Vec::new());
    };
    let mut mirrors = BTreeMap::new();
    for node in document.root_element().descendants() {
        if node.attribute("Type") != Some(mirror::KEYWORD_TYPE) {
            continue;
        }
        let Some(id) = node.attribute("id").and_then(|id| id.parse::<u32>().ok()) else {
            continue;
        };
        mirrors.entry(id).or_insert_with(|| mirror::ListedMirror {
            id,
            name: node.attribute("Name").unwrap_or_default().to_owned(),
            suppressed: node
                .attribute("Suppressed")
                .is_some_and(|value| matches!(value, "1" | "true" | "True")),
        });
    }
    Ok(mirrors.into_values().collect())
}

type NamedPayloads<'a> = BTreeMap<String, Option<&'a [u8]>>;

fn keep_payload<'a>(payloads: &mut NamedPayloads<'a>, name: &str, payload: &'a [u8]) {
    insert_consistent(payloads, name.to_string(), payload);
}

fn mirror_streams<'a>(payloads: &NamedPayloads<'a>, index: Option<usize>) -> mirror::Streams<'a> {
    let index = index.or_else(|| {
        sole(payloads.keys().filter_map(|name| {
            name.strip_prefix(CONFIG_PREFIX)?
                .strip_suffix(RESOLVED_FEATURES_SUFFIX)?
                .parse::<usize>()
                .ok()
        }))
    });
    let Some(index) = index else {
        return mirror::Streams::default();
    };
    let get = |name: String| payloads.get(&name).copied().flatten();
    mirror::Streams {
        resolved_features: get(format!("{CONFIG_PREFIX}{index}{RESOLVED_FEATURES_SUFFIX}")),
        configuration: get(format!("{CONFIG_PREFIX}{index}")),
    }
}

pub(crate) fn read(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
) -> Result<Option<AssemblyProjection>, CodecError> {
    if ctx.container_only() {
        return Ok(None);
    }
    let mut tree = None;
    let mut trees = Vec::new();
    let mut mate_lists = Vec::new();
    let mut mate_sections = Vec::new();
    let mut is_assembly = false;
    let mut carries_parasolid = false;
    let mut embedded = Vec::new();
    let mut virtual_sections = BTreeMap::new();
    let mut shared_virtual_names = Vec::new();
    let mut trees_differ = false;
    let mut display = None;
    let mut displays_differ = false;
    let mut keywords = None;
    let mut keywords_differ = false;
    let mut flexible_sections = flexible_shape::Sections::default();
    let mut configuration_payloads = NamedPayloads::new();
    let mut changed_sections = component_bodies::Sections::default();
    for section in scan.sections() {
        let parasolid = !section.ps_streams().is_empty() || section.ps_probe_capped();
        let Some(name) = section.name() else {
            carries_parasolid |= parasolid;
            continue;
        };
        if is_embedded_document(name) {
            embedded.push(name.to_string());
            continue;
        }
        if let Some(key) = virtual_component_key(name) {
            match virtual_sections.entry(key) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(Some(section.site_key()));
                }
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    entry.insert(None);
                    shared_virtual_names.push(name.to_string());
                }
            }
            continue;
        }
        if let Some(key) = component_body_section(name) {
            changed_sections.push(key, section);
            continue;
        }
        carries_parasolid |= parasolid;
        let unwrapped = unwrapped_name(name);
        if unwrapped.starts_with(CONFIG_PREFIX) {
            keep_payload(&mut configuration_payloads, unwrapped, section.payload());
        }
        if unwrapped == TREE_SECTION {
            is_assembly = true;
            match tree {
                None => tree = Some(section.payload()),
                Some(first) if first != section.payload() => trees_differ = true,
                Some(_) => {}
            }
            trees.push(TreeSection {
                stream: section.source_stream().clone(),
                stored: section.stored_payload(),
            });
        } else if unwrapped == solved::DISPLAY_SECTION {
            match display {
                None => display = Some(section.payload()),
                Some(first) if first != section.payload() => displays_differ = true,
                Some(_) => {}
            }
        } else if let Some(name) = unwrapped.strip_prefix(flexible_shape::MESH_PREFIX) {
            flexible_sections.push_mesh(name, section.payload());
        } else if unwrapped == KEYWORDS_SECTION {
            match keywords {
                None => keywords = Some(section.payload()),
                Some(first) if first != section.payload() => keywords_differ = true,
                Some(_) => {}
            }
        } else if unwrapped == listed::MANAGER_SECTION {
            flexible_sections.push_manager(section.payload());
            keep_payload(&mut configuration_payloads, unwrapped, section.payload());
        } else if let Some(index) = mate_list_index(unwrapped) {
            is_assembly = true;
            if contains(section.payload(), MATE_CLASS_TOKEN) {
                mate_lists.push(name.to_string());
                mate_sections.push((index, section.payload()));
            }
        }
    }
    if displays_differ {
        display = None;
    }
    // Only its configuration stream tells that the document is an assembly. The
    // features of its own are read as those of a part.
    let keeps_design = !is_assembly;
    is_assembly |= configuration_payloads.iter().any(|(name, payload)| {
        name.strip_prefix(CONFIG_PREFIX)
            .and_then(decimal_number::<u32>)
            .is_some()
            && payload.is_some_and(listed::is_assembly_stream)
    });
    if !is_assembly {
        return Ok(None);
    }
    let listed = tree
        .is_none()
        .then(|| sole_assembly_stream(scan, &configuration_payloads))
        .flatten();
    let unreadable = format!(
        "The assembly document has no readable `{TREE_SECTION}` section. No occurrence, \
         placement, or component reference is transferred."
    );
    let mut native = match tree.map(xml_text_checked) {
        Some(Some(_)) if trees_differ => NativeAssembly::structure_given_up(
            ctx,
            &trees,
            Cause::Undecoded,
            &format!(
                "The document holds different `{TREE_SECTION}` sections. No occurrence is \
                 transferred."
            ),
        )?,
        Some(Some(decoded)) => {
            let mut native = native_project(
                ctx,
                decoded.text.as_ref(),
                &trees,
                &virtual_sections,
                display,
            )?;
            if decoded.utf16_damaged {
                native.push_loss(crate::container::utf16_damage_note(TREE_SECTION));
            }
            native
        }
        Some(None) => {
            NativeAssembly::structure_given_up(ctx, &trees, Cause::Unreadable, &unreadable)?
        }
        None => match listed {
            Some((index, configuration)) => read_listed(
                ctx,
                scan,
                index,
                configuration,
                &configuration_payloads,
                &virtual_sections,
            )?,
            None => None,
        }
        .unwrap_or_else(|| NativeAssembly::structure_lost(unreadable)),
    };
    native.retain_flexible_parts(&flexible_sections.shaped_instances(ctx)?);
    let flexible_parts = flexible_sections.read(ctx, &native.root_flexible_parts())?;
    native.report_flexible_parts(flexible_sections.hold_references());
    if keywords_differ {
        native.push_loss(SldprtLossCode::AssemblyMirrorNotTyped.note(format!(
            "The document holds different `{KEYWORDS_SECTION}` sections. The first one is used."
        )));
    }
    if !embedded.is_empty() {
        native.push_loss(
            SldprtLossCode::AssemblyEmbeddedDocumentsNotTransferred.note(format!(
                "{} embedded component document(s) are not decoded: {}.",
                embedded.len(),
                named(&embedded)
            )),
        );
    }
    if !shared_virtual_names.is_empty() {
        native.push_loss(
            SldprtLossCode::AssemblyVirtualComponentsNotTransferred.note(format!(
                "{} virtual component section(s) share a name with another and are not \
                 transferred: {}.",
                shared_virtual_names.len(),
                named(&shared_virtual_names)
            )),
        );
    }
    let active = crate::container::active_configuration_index(scan)
        .and_then(|index| u32::try_from(index).ok())
        .or_else(|| sole_index(&mate_sections));
    let walked = match active.and_then(|index| {
        mate_sections
            .iter()
            .find(|(listed, _)| *listed == index)
            .map(|(_, payload)| (index, *payload))
    }) {
        Some((index, payload)) if ctx.depth() != DecodeDepth::Geometry => {
            walk_mate_list(ctx, scan, index, payload)?
        }
        _ => None,
    };
    let mates = read_mates(ctx, mate_sections, &native.root_instance_names())?;
    let unwalked = mate_lists
        .iter()
        .filter(|name| {
            walked.as_ref().is_none_or(|walk| {
                mate_list_index(name) != active || walk.status != crate::carchive::Status::End
            })
        })
        .cloned()
        .collect::<Vec<_>>();
    if !unwalked.is_empty() {
        native.push_loss(SldprtLossCode::AssemblyMatesNotTransferred.note(format!(
            "{} configuration mate list(s) hold mate objects that are not walked to their end: \
             {}. Their reference geometry is not transferred; the mates of the active \
             configuration are joint features with what their mate records state, and the \
             {} record(s) read are kept as native records with the component, face and feature \
             strings of their sides, without a link from those strings to the geometry they \
             name.",
            unwalked.len(),
            named(&unwalked),
            mates.records.len()
        )));
    }
    if !mates.flips_assumed.is_empty() {
        native.push_loss(SldprtLossCode::AssemblyMateFlipAssumed.note(format!(
            "The dimension flip of {} mate(s) is read on the assumption that a flip word of `1` \
             near the end of the record states a dimension that is not flipped: {}.",
            mates.flips_assumed.len(),
            named(&mates.flips_assumed)
        )));
    }
    if !mates.classes_assumed.is_empty() {
        native.push_loss(SldprtLossCode::AssemblyMateReadingAssumed.note(format!(
            "{} mate class reference(s) above the first class tag are assigned to the one \
             later declared class that the order of the declarations leaves, without \
             checking the archive class map: {}.",
            mates.classes_assumed.len(),
            named(&mates.classes_assumed)
        )));
    }
    if !mates.unread.is_empty() {
        native.push_loss(SldprtLossCode::AssemblyMateUnread.note(format!(
            "{} fact(s) of the mate lists are not read: {}.",
            mates.unread.len(),
            named(&mates.unread)
        )));
    }
    let mut projection = native.into_projection();
    nested_visibility::NestedVisibility::read(ctx, flexible_sections.managers())?
        .apply(&mut projection);
    if ctx.depth() != DecodeDepth::Geometry {
        if let Some(active) = active {
            project_joints(
                ctx,
                &mut projection,
                &mates.records,
                active,
                walked.as_ref(),
            )?;
        }
    }
    projection.mates = mates.records;
    projection.flexible_parts = flexible_parts;
    projection.carries_parasolid = carries_parasolid;
    projection.keeps_design = keeps_design;
    changed_sections.resolve(active_configuration_index(scan), &mut projection);
    if ctx.wants(Product::ModelingHistory) {
        let listed = listed_mirrors(ctx, keywords, &mut projection.losses)?;
        projection.state_listed_mirrors(
            &listed,
            mirror_streams(&configuration_payloads, active_configuration_index(scan)),
        );
    }
    Ok(Some(projection))
}

/// The configuration stream of an assembly document that has one, with its
/// index. The stream of a document that states another active configuration is
/// not the one to read.
fn sole_assembly_stream<'a>(
    scan: &ContainerScan<'_>,
    payloads: &NamedPayloads<'a>,
) -> Option<(usize, &'a [u8])> {
    let (index, payload) = sole(payloads.iter().filter_map(|(name, payload)| {
        let index = decimal_number::<usize>(name.strip_prefix(CONFIG_PREFIX)?)?;
        Some((index, *payload))
    }))?;
    let active = match crate::container::active_configuration_index(scan) {
        Some(active) => active == index,
        None => !crate::container::has_manifest_configuration_rows(scan),
    };
    let payload = payload.filter(|payload| active && listed::is_assembly_stream(payload))?;
    Some((index, payload))
}

/// The components of the document from its only configuration stream.
fn read_listed(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    index: usize,
    configuration: &[u8],
    payloads: &NamedPayloads<'_>,
    virtual_sections: &BTreeMap<String, Option<String>>,
) -> Result<Option<NativeAssembly>, CodecError> {
    let Some(version) = walk_version(scan, configuration) else {
        return Ok(None);
    };
    let sections = listed::Sections {
        configuration,
        manager: payloads.get(listed::MANAGER_SECTION).copied().flatten(),
        version,
        virtual_components: virtual_sections,
    };
    let Some(mut native) = listed::read(ctx, sections)? else {
        return Ok(None);
    };
    let others = crate::container::other_configuration_names(scan, index);
    if !others.beside.is_empty() {
        native.push_loss(
            SldprtLossCode::AssemblyConfigurationsNotTransferred.note(format!(
                "The components of {} other configuration(s) are not transferred: {}.",
                others.beside.len(),
                named(&others.beside)
            )),
        );
    }
    if !others.unresolved.is_empty() {
        native.push_loss(
            SldprtLossCode::AssemblyConfigurationsNotTransferred.note(format!(
                "The document names {} configuration(s) without a readable index, and the \
                 components of only one configuration are transferred: {}. It is not known which \
                 one it is.",
                others.unresolved.len(),
                named(&others.unresolved)
            )),
        );
    }
    Ok(Some(native))
}

fn sole_index(sections: &[(u32, &[u8])]) -> Option<u32> {
    unanimous(sections.iter().map(|(index, _)| *index))
}

fn project_joints(
    ctx: &DecodeContext<'_>,
    projection: &mut AssemblyProjection,
    records: &[mates::MateRecord],
    active: u32,
    walked: Option<&crate::carchive::MateWalk>,
) -> Result<(), CodecError> {
    let listed = records
        .iter()
        .filter(|record| record.configuration == active)
        .collect::<Vec<_>>();
    let Some(root) = projection
        .definitions
        .iter()
        .find(|definition| definition.is_root())
        .map(|definition| definition.id.clone())
    else {
        return Ok(());
    };
    if listed.is_empty() {
        return Ok(());
    }
    let tree = joints::Tree::new(ctx, &root, &projection.definitions, &projection.occurrences)?;
    let projected = joints::project(&listed, walked.map(|walk| walk.mates.as_slice()), &tree);
    if !projected.unresolved.is_empty() {
        projection.losses.push(
            SldprtLossCode::AssemblyMateConnectorUnresolved.note(format!(
                "{} joint feature(s) of the active configuration's mates have a connector \
                 that picks no resolved entity of an occurrence, and keep the stored names: \
                 {}.",
                projected.unresolved.len(),
                named(&projected.unresolved)
            )),
        );
    }
    if !projected.faces_by_string.is_empty() {
        projection
            .losses
            .push(SldprtLossCode::AssemblyJointFacesUnresolved.note(format!(
                "{} joint(s) pick each face by the surface string that its mate stores, in the \
                 occurrence of its component. No face of a decoded body is resolved.",
                projected.faces_by_string.len()
            )));
    }
    if !projected.assumed.is_empty() {
        projection
            .losses
            .push(SldprtLossCode::AssemblyMateReadingAssumed.note(format!(
                "{} joint feature(s) apply an assumed reading of their mate: {}.",
                projected.assumed.len(),
                named(&projected.assumed)
            )));
    }
    if !projected.limits_unread.is_empty() {
        projection
            .losses
            .push(SldprtLossCode::AssemblyMateLimitsUnread.note(format!(
                "{} limit mate joint feature(s) state no bounds: the record fields that hold \
                 the bounds are not read: {}.",
                projected.limits_unread.len(),
                named(&projected.limits_unread)
            )));
    }
    if !projected.values_unread.is_empty() {
        projection
            .losses
            .push(SldprtLossCode::AssemblyMateValueUnread.note(format!(
                "{} joint feature(s) state no value for a stored mate value that is not read: \
                 {}.",
                projected.values_unread.len(),
                named(&projected.values_unread)
            )));
    }
    projection.joints = projected.features;
    Ok(())
}

fn state_joints(decoded: &mut Decoded, joints: Vec<Feature>) -> Result<(), CodecError> {
    let Some(root) = decoded
        .ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .map(|definition| definition.id.clone())
    else {
        return Ok(());
    };
    let Some(last) = joints.len().checked_sub(1) else {
        return Ok(());
    };
    let last = u32::try_from(last)
        .map_err(|_| CodecError::malformed("SolidWorks mate count exceeds u32"))?;
    let id = ContainerId::from(cadmpeg_ir::ids::Identity::compose(
        &cadmpeg_ir::identity_namespace!("sldprt", "model", "container"),
        cadmpeg_ir::identity_key!("timeline"),
    ));
    let ir = &mut decoded.ir;
    ir.add_scope_timeline(&root, id, joints, vec![Folder::new(0, last)], None);
    ir.scope_entry(&root).unstated = Some(cadmpeg_ir::topology::Unstated::Members);
    Ok(())
}

fn walk_mate_list(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    index: u32,
    payload: &[u8],
) -> Result<Option<crate::carchive::MateWalk>, CodecError> {
    let stem = format!("Contents/Config-{index}");
    let (Some(config), Some(resolved)) = (
        section_payload(scan, &stem),
        section_payload(scan, &format!("{stem}-ResolvedFeatures")),
    ) else {
        return Ok(None);
    };
    let Some(version) = walk_version(scan, config) else {
        return Ok(None);
    };
    let read = crate::carchive::configuration_map(ctx, config, resolved, Some(version))?;
    let Some(Ok((map, _))) = read.map(|read| read.map) else {
        return Ok(None);
    };
    crate::carchive::walk_mates(ctx, &map.classes, resolved, payload, Some(version))
}

fn mate_list_index(name: &str) -> Option<u32> {
    let name = unwrapped_name(name).replace('\\', "/").to_ascii_lowercase();
    name.strip_prefix(MATES_PREFIX)
        .and_then(|rest| rest.strip_suffix(MATES_SUFFIX))
        .and_then(decimal_number)
}

fn read_mates(
    ctx: &DecodeContext<'_>,
    mut sections: Vec<(u32, &[u8])>,
    instances: &mates::InstanceNames,
) -> Result<mates::Mates, CodecError> {
    sections.sort_by_key(|(index, _)| *index);
    let mut mates = mates::Mates::default();
    let mut read = None;
    for (index, payload) in sections {
        match read {
            Some((last, first)) if last == index => {
                if first != payload {
                    mates.unread.push(format!(
                        "mate list {index}: a further section of this configuration differs"
                    ));
                }
            }
            _ => {
                mates::read_list(ctx, index, payload, instances, &mut mates)?;
                read = Some((index, payload));
            }
        }
    }
    Ok(mates)
}

struct Model<'a> {
    file: Option<&'a str>,
    configuration: Option<&'a str>,
    configuration_id: Option<&'a str>,
    references: Vec<roxmltree::Node<'a, 'a>>,
}

struct File<'a> {
    path: Option<&'a str>,
    doc_type: Option<&'a str>,
}

#[cfg(test)]
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    text: &str,
) -> Result<AssemblyProjection, CodecError> {
    Ok(native_project(ctx, text, &[test_tree(text)], &BTreeMap::new(), None)?.into_projection())
}

#[cfg(test)]
pub(crate) fn project_with_display(
    ctx: &DecodeContext<'_>,
    text: &str,
    display: &[u8],
) -> Result<AssemblyProjection, CodecError> {
    let trees = [test_tree(text)];
    Ok(native_project(ctx, text, &trees, &BTreeMap::new(), Some(display))?.into_projection())
}

#[cfg(test)]
pub(crate) fn test_tree(text: &str) -> TreeSection<'_> {
    TreeSection {
        stream: cadmpeg_ir::stream_name!("swXmlContents/COMPINSTANCETREE"),
        stored: text.as_bytes(),
    }
}

fn native_project(
    ctx: &DecodeContext<'_>,
    text: &str,
    trees: &[TreeSection<'_>],
    virtual_sections: &BTreeMap<String, Option<String>>,
    display: Option<&[u8]>,
) -> Result<NativeAssembly, CodecError> {
    let document = match ctx.parse_xml(text, "parse SolidWorks component instance tree") {
        Ok(document) => document,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(CodecError::NotImplemented(detail)) => {
            return NativeAssembly::structure_given_up(
                ctx,
                trees,
                Cause::Undecoded,
                &format!(
                    "The `{TREE_SECTION}` section passes a bound of the XML reader: {detail}. \
                     No occurrence is transferred."
                ),
            );
        }
        Err(_) => {
            return NativeAssembly::structure_given_up(
                ctx,
                trees,
                Cause::Unreadable,
                &format!(
                    "The `{TREE_SECTION}` section is not well-formed XML. No occurrence is \
                     transferred."
                ),
            );
        }
    };
    let root = document.root_element();
    if root.tag_name().name() != "swSolidWorks" {
        return NativeAssembly::structure_given_up(
            ctx,
            trees,
            Cause::Undecoded,
            &format!(
                "The `{TREE_SECTION}` section root is `{}`. No occurrence is transferred.",
                root.tag_name().name()
            ),
        );
    }
    let mut files = BTreeMap::new();
    let mut models = BTreeMap::new();
    let mut repeated = None;
    let mut configurations = Vec::new();
    for node in root.descendants().filter(roxmltree::Node::is_element) {
        match node.tag_name().name() {
            "swFile" => {
                if let Some(id) = node.attribute("id") {
                    let file = File {
                        path: node.attribute("swPath"),
                        doc_type: node.attribute("swDocType"),
                    };
                    if files.insert(id, file).is_some() {
                        repeated.get_or_insert(("swFile", id));
                    }
                }
            }
            "swModel" => {
                if let Some(id) = node.attribute("id") {
                    let references = node
                        .children()
                        .filter(|child| child.tag_name().name() == "swReference")
                        .collect();
                    let model = Model {
                        file: node.attribute("swFileRef"),
                        configuration: node.attribute("swConfigurationName"),
                        configuration_id: node.attribute("swConfigurationId"),
                        references,
                    };
                    if models.insert(id, model).is_some() {
                        repeated.get_or_insert(("swModel", id));
                    }
                }
            }
            "swConfiguration" => configurations.push(node),
            _ => {}
        }
    }
    let model_charge = cadmpeg_core::decode::u64_from_index(files.len())
        .checked_add(cadmpeg_core::decode::u64_from_index(models.len()))
        .ok_or_else(|| CodecError::malformed("SolidWorks component tree model count overflows"))?;
    ctx.charge_entities(model_charge, "admit SolidWorks component tree models")?;
    if let Some((element, id)) = repeated {
        return NativeAssembly::structure_given_up(
            ctx,
            trees,
            Cause::Unreadable,
            &format!(
                "The component tree repeats the `{element}` id `{id}`. No occurrence is \
                 transferred."
            ),
        );
    }

    let active = configurations
        .iter()
        .filter(|node| node.attribute("swMostRecentConfiguration") == Some("YES"))
        .filter_map(|node| node.attribute("swModelRef"))
        .collect::<Vec<_>>();
    let [root_model] = active.as_slice() else {
        return NativeAssembly::structure_given_up(
            ctx,
            trees,
            Cause::Undecoded,
            &format!(
                "The component tree names {} active configurations. No occurrence is \
                 transferred.",
                active.len()
            ),
        );
    };
    let root_model = *root_model;
    if !models.contains_key(root_model) {
        return NativeAssembly::structure_given_up(
            ctx,
            trees,
            Cause::Unreadable,
            &format!(
                "The active configuration names model `{root_model}`, which the component \
                 tree does not define. No occurrence is transferred."
            ),
        );
    }

    let mut native = NativeAssembly::default();
    let mut tally = Tally::default();
    let other_configurations = configurations
        .iter()
        .filter(|node| node.attribute("swModelRef") != Some(root_model))
        .filter_map(|node| node.attribute("swName"))
        .collect::<Vec<_>>();
    if !other_configurations.is_empty() {
        native.push_loss(
            SldprtLossCode::AssemblyConfigurationsNotTransferred.note(format!(
                "The component trees of {} other configuration(s) are not transferred: {}.",
                other_configurations.len(),
                named(&other_configurations)
            )),
        );
    }

    let mut walk = Walk {
        ctx,
        files: &files,
        models: &models,
        virtual_sections,
        holder_stem: None,
        definitions: BTreeSet::new(),
        expanded: BTreeSet::new(),
        occurrences: BTreeSet::new(),
        claimed: BTreeSet::new(),
        given_up: Vec::new(),
        subassemblies: Vec::new(),
        virtual_models: BTreeSet::new(),
        native: &mut native,
        tally: &mut tally,
    };
    walk.holder_stem = walk.model_name(root_model);
    let Some((root_definition, _)) = walk.admit_definition(
        NativeDefinition::tree_model(root_model, walk.model_name(root_model))
            .map(NativeDefinition::into_root),
        Some(root_model),
        "project SolidWorks assembly model",
    )?
    else {
        return NativeAssembly::structure_given_up(
            ctx,
            trees,
            Cause::Unreadable,
            &format!(
                "The active configuration's model `{root_model}` has no valid identity. No \
                 occurrence is transferred."
            ),
        );
    };
    let flexible = models.values().any(|model| {
        model
            .references
            .iter()
            .any(|reference| reference.attribute("swFlexible") == Some("YES"))
    });
    let solution = if flexible {
        let display = match display {
            Some(payload) => DisplayPlacements::read(ctx, payload)?,
            None => DisplayPlacements::default(),
        };
        solved::solve(&walk, root_model, &display)?
    } else {
        solved::Solution::default()
    };
    walk.tally.flexible = solution.unsolved.into_iter().collect();
    let mut path = BTreeSet::from([root_model]);
    walk.expanded.insert(root_model);
    walk.children(
        root_model,
        &root_definition,
        &mut path,
        &solution.root,
        None,
    )?;
    walk.report_links();
    walk.report_given_up()?;
    let own_shape = models.values().any(|model| {
        model.references.iter().any(|reference| {
            let part = reference
                .attribute("swModelRef")
                .and_then(|id| models.get(id))
                .filter(|part| !walk.is_assembly_model(part));
            part.is_some_and(|part| has_own_shape(*reference, part.configuration_id))
        })
    });
    tally.report(&mut native);
    native.set_instance_names(root_model_names(&models, root_model, &configurations));
    if own_shape {
        native.state_own_shape();
    }
    if let Some(model) = root.descendants().find(|node| {
        node.tag_name().name() == "swModel" && node.attribute("id") == Some(root_model)
    }) {
        native.set_user_components(component_bodies::user_components(ctx, model)?);
    }
    Ok(native)
}

struct GivenUpInstance {
    occurrence: OccurrenceId,
    name: String,
    cause: Cause,
    why: String,
    below: Vec<OccurrenceId>,
}

#[derive(Default)]
struct Tally {
    linked: Vec<String>,
    unlinked: Vec<String>,
    external: usize,
    external_documents: BTreeSet<String>,
    virtual_components: Vec<String>,
    unnamed: Vec<String>,
    repeated: Vec<String>,
    flexible: Vec<String>,
}

impl Tally {
    fn report(self, native: &mut NativeAssembly) {
        if !self.linked.is_empty() {
            native.push_loss(SldprtLossCode::AssemblyDocumentLinkNative.note(format!(
                "{} sub-assembly definition(s) keep their document path and configuration only \
                 in native.sldprt/assembly_links; neutral storage holds each as an embedded \
                 definition: {}.",
                self.linked.len(),
                named(&self.linked)
            )));
        }
        if !self.unlinked.is_empty() {
            native.push_loss(SldprtLossCode::AssemblyDocumentLinkUnread.note(format!(
                "{} component or sub-assembly definition(s) name no readable document path; their document \
                 identity is not transferred: {}.",
                self.unlinked.len(),
                named(&self.unlinked)
            )));
        }
        if self.external > 0 {
            native.push_loss(SldprtLossCode::AssemblyComponentsExternal.note(format!(
                "{} component occurrence(s) reference {} external document(s). The referenced \
                 documents are not opened.",
                self.external,
                self.external_documents.len()
            )));
        }
        if !self.virtual_components.is_empty() {
            native.push_loss(
                SldprtLossCode::AssemblyVirtualComponentsNotTransferred.note(format!(
                    "{} occurrence(s) of virtual components have an unresolved prototype: {}.",
                    self.virtual_components.len(),
                    named(&self.virtual_components)
                )),
            );
        }
        if !self.unnamed.is_empty() {
            native.push_loss(SldprtLossCode::AssemblyPlacementUnresolved.note(format!(
                "{} component instance(s) have no valid identity and are omitted: {}.",
                self.unnamed.len(),
                named(&self.unnamed)
            )));
        }
        if !self.repeated.is_empty() {
            native.push_loss(SldprtLossCode::AssemblyPlacementUnresolved.note(format!(
                "{} component instance(s) repeat the identity of an earlier instance and are \
                 omitted: {}.",
                self.repeated.len(),
                named(&self.repeated)
            )));
        }
        if !self.flexible.is_empty() {
            native.push_loss(
                SldprtLossCode::AssemblyFlexiblePlacementsNotTransferred.note(format!(
                    "{} occurrence(s) are flexible or hold a flexible occurrence. The display data \
                     does not give each component placement that the assembly solves for them; \
                     such a component keeps the placement of the sub-assembly model: {}.",
                    self.flexible.len(),
                    named(&self.flexible)
                )),
            );
        }
    }
}

struct Walk<'w, 'a> {
    ctx: &'w DecodeContext<'w>,
    files: &'w BTreeMap<&'a str, File<'a>>,
    models: &'w BTreeMap<&'a str, Model<'a>>,
    virtual_sections: &'w BTreeMap<String, Option<String>>,
    holder_stem: Option<String>,
    definitions: BTreeSet<&'a str>,
    expanded: BTreeSet<&'a str>,
    occurrences: BTreeSet<OccurrenceId>,
    claimed: BTreeSet<OccurrenceId>,
    given_up: Vec<GivenUpInstance>,
    subassemblies: Vec<(&'a str, ProductDefinitionId)>,
    virtual_models: BTreeSet<&'a str>,
    native: &'w mut NativeAssembly,
    tally: &'w mut Tally,
}

impl<'a> Walk<'_, 'a> {
    fn file_path(&self, model: &str) -> Option<&'a str> {
        let file = self.models.get(model)?.file?;
        self.files.get(file)?.path
    }

    fn model_name(&self, model: &str) -> Option<String> {
        let path = self.file_path(model)?;
        self::native::document_stem(path)
    }

    fn is_assembly_model(&self, data: &Model<'_>) -> bool {
        let doc_type = data
            .file
            .and_then(|file| self.files.get(file))
            .and_then(|file| file.doc_type);
        match doc_type {
            Some(doc_type) => doc_type.eq_ignore_ascii_case("ASSEMBLY"),
            None => !data.references.is_empty(),
        }
    }

    /// Whether a model's document stem is `<name>^<assembly>` with
    /// `<assembly>` the stem of the document being decoded (`sldprt.md`
    /// §11.5).
    fn is_virtual_document(&self, model: &str) -> bool {
        let (Some(holder), Some(stem)) = (self.holder_stem.as_deref(), self.model_name(model))
        else {
            return false;
        };
        stem.match_indices('^').any(|(at, _)| {
            at > 0
                && at
                    .checked_add(1)
                    .and_then(|start| stem.get(start..))
                    .is_some_and(|assembly| assembly.eq_ignore_ascii_case(holder))
        })
    }

    fn note_virtual(&mut self, reference: roxmltree::Node<'_, '_>) {
        if reference.attribute("swIsVirtualComponent") != Some("YES") {
            return;
        }
        if let Some((model, _)) = reference
            .attribute("swModelRef")
            .and_then(|child| self.models.get_key_value(child))
        {
            self.virtual_models.insert(*model);
        }
    }

    fn report_links(&mut self) {
        for (model, definition) in std::mem::take(&mut self.subassemblies) {
            if self.virtual_models.contains(model) || self.is_virtual_document(model) {
                continue;
            }
            let Some(path) = self.file_path(model).filter(|path| !path.trim().is_empty()) else {
                self.tally.unlinked.push(definition.to_string());
                continue;
            };
            let configuration = self.models.get(model).and_then(|data| data.configuration);
            let document = cadmpeg_ir::ExternalDocument::path(path)
                .with_object(configuration.unwrap_or_default());
            self.tally.linked.push(definition.to_string());
            self.native.push_link(native::AssemblyLink {
                id: format!("sldprt:assembly:link#{model}"),
                definition,
                document,
            });
        }
    }

    /// The site key of the section that holds a virtual component model's
    /// document (`sldprt.md` §11.5). The document stem is
    /// `<name>^<assembly>`: `<assembly>` must be the stem of the document
    /// being decoded, and the section key is `<name>` in ASCII lower case
    /// followed by `-sldprt`. Each `^` of the stem is tried.
    fn virtual_site(&self, model: &str, reference: roxmltree::Node<'_, '_>) -> Option<String> {
        let holder = self.holder_stem.as_deref()?;
        let stem = self
            .model_name(model)
            .or_else(|| reference.attribute("swName").map(str::to_string))?;
        stem.match_indices('^').find_map(|(at, _)| {
            let name = stem.get(..at).filter(|name| !name.is_empty())?;
            let assembly = at.checked_add(1).and_then(|start| stem.get(start..))?;
            if !assembly.eq_ignore_ascii_case(holder) {
                return None;
            }
            self.virtual_sections
                .get(&format!("{}-sldprt", name.to_ascii_lowercase()))?
                .clone()
        })
    }

    fn admit_definition(
        &mut self,
        definition: Option<NativeDefinition>,
        cache_model: Option<&'a str>,
        reason: &'static str,
    ) -> Result<Option<(ProductDefinitionId, bool)>, CodecError> {
        let Some(definition) = definition else {
            return Ok(None);
        };
        let id = definition.id().clone();
        let inserted = cache_model.is_none_or(|model| self.definitions.insert(model));
        if inserted {
            self.ctx.charge_entities(1, reason)?;
            self.native.push_definition(definition);
        }
        Ok(Some((id, inserted)))
    }

    fn subassembly_definition(
        &mut self,
        model: &'a str,
    ) -> Result<Option<ProductDefinitionId>, CodecError> {
        let Some((id, inserted)) = self.admit_definition(
            NativeDefinition::tree_model(model, self.model_name(model)),
            Some(model),
            "project SolidWorks assembly model",
        )?
        else {
            return Ok(None);
        };
        if inserted {
            self.subassemblies.push((model, id.clone()));
        }
        Ok(Some(id))
    }

    fn give_up(&mut self, occurrence: OccurrenceId, name: String, cause: Cause, why: String) {
        self.given_up.push(GivenUpInstance {
            occurrence,
            name,
            cause,
            why,
            below: Vec::new(),
        });
    }

    fn adopt(
        &mut self,
        child: Option<&'a str>,
        path: &mut BTreeSet<&'a str>,
    ) -> Result<(), CodecError> {
        let Some(child) = child else {
            return Ok(());
        };
        if !self
            .models
            .get(child)
            .is_some_and(|model| self.is_assembly_model(model))
            || path.contains(child)
            || self.expanded.contains(child)
        {
            return Ok(());
        }
        let Some(definition) = self.subassembly_definition(child)? else {
            return Ok(());
        };
        self.expanded.insert(child);
        path.insert(child);
        self.children(child, &definition, path, &Arrangement::default(), None)?;
        path.remove(child);
        Ok(())
    }

    fn orphan(
        &mut self,
        model: &'a str,
        path: &mut BTreeSet<&'a str>,
        below: &mut Vec<OccurrenceId>,
    ) -> Result<(), CodecError> {
        if !self.expanded.insert(model) {
            return Ok(());
        }
        let _depth = self.ctx.enter_nested("project SolidWorks component tree")?;
        let references = self
            .models
            .get(model)
            .map(|model| model.references.clone())
            .unwrap_or_default();
        path.insert(model);
        for reference in references {
            self.ctx
                .charge_entities(1, "visit SolidWorks component instance")?;
            self.note_virtual(reference);
            if let Some((_, occurrence)) = reference
                .attribute("id")
                .and_then(NativePlacement::tree_occurrence_id)
            {
                below.push(occurrence);
            }
            let child = reference.attribute("swModelRef");
            match child.and_then(|child| self.models.get(child).map(|data| (child, data))) {
                Some((child, data)) if self.is_assembly_model(data) && !path.contains(child) => {
                    if NativeDefinition::tree_model(child, None).is_some() {
                        self.adopt(Some(child), path)?;
                    } else {
                        self.orphan(child, path, below)?;
                    }
                }
                _ => {}
            }
        }
        path.remove(model);
        Ok(())
    }

    fn report_given_up(&mut self) -> Result<(), CodecError> {
        for instance in std::mem::take(&mut self.given_up) {
            let below = instance
                .below
                .into_iter()
                .filter(|occurrence| !self.claimed.contains(occurrence))
                .collect::<BTreeSet<_>>();
            let given_up = cadmpeg_ir::unknown::part::GivenUpRecord::new(
                &instance.occurrence,
                instance.cause,
                format!("component instance `{}` {}", instance.name, instance.why),
            )
            .dropping(&below)
            .loss();
            self.ctx
                .charge_entities(1, "report SolidWorks component instance")?;
            self.native.push_loss(given_up);
        }
        Ok(())
    }

    fn children(
        &mut self,
        model: &'a str,
        owner: &ProductDefinitionId,
        path: &mut BTreeSet<&'a str>,
        solved: &Arrangement,
        solved_in: Option<&IdentityKey>,
    ) -> Result<(), CodecError> {
        let _depth = self.ctx.enter_nested("project SolidWorks component tree")?;
        let references = self
            .models
            .get(model)
            .map(|model| model.references.clone())
            .unwrap_or_default();
        for (ordinal, reference) in references.into_iter().enumerate() {
            self.ctx
                .charge_entities(1, "visit SolidWorks component instance")?;
            let name = instance_name(reference);
            self.note_virtual(reference);
            let child = reference.attribute("swModelRef");
            let Some(instance) = reference.attribute("id").and_then(|id| match solved_in {
                Some(owner) => NativePlacement::solved_occurrence_id(id, owner),
                None => NativePlacement::tree_occurrence_id(id),
            }) else {
                self.tally.unnamed.push(name);
                self.adopt(child, path)?;
                continue;
            };
            if !self.claimed.insert(instance.1.clone()) {
                self.tally.repeated.push(name);
                self.adopt(child, path)?;
                continue;
            }
            let Some(child) = child else {
                self.give_up(
                    instance.1,
                    name,
                    Cause::Undecoded,
                    "names no component model".into(),
                );
                continue;
            };
            let Some(child_model) = self.models.get(child) else {
                self.give_up(
                    instance.1,
                    name,
                    Cause::Unreadable,
                    format!("names model `{child}`, which the component tree does not define"),
                );
                continue;
            };
            let Some(transform) = reference.attribute("swTransform").and_then(placement) else {
                self.give_up(
                    instance.1,
                    name,
                    Cause::Undecoded,
                    "has no readable placement".into(),
                );
                self.adopt(Some(child), path)?;
                continue;
            };
            if path.contains(child) {
                self.give_up(
                    instance.1,
                    name,
                    Cause::Unreadable,
                    format!("places model `{child}`, which contains the instance"),
                );
                continue;
            }
            let solved = solved.instance(ordinal);
            let transform = solved
                .and_then(|solved| solved.placement)
                .unwrap_or(transform);
            let below = solved.map(|solved| &solved.below);
            let expands = self.is_assembly_model(child_model);
            let own = match below {
                Some(below) if expands && !below.is_empty() => self
                    .admit_definition(
                        NativeDefinition::solved_model(child, &instance.0, self.model_name(child)),
                        None,
                        "project SolidWorks solved assembly model",
                    )?
                    .map(|(id, _)| id),
                _ => None,
            };
            let own_key = own.as_ref().map(|_| instance.0.clone());
            let prototype = if let Some(definition) = own {
                NativePrototype::Local(definition)
            } else if expands {
                let Some(definition) = self.subassembly_definition(child)? else {
                    let mut below = Vec::new();
                    self.orphan(child, path, &mut below)?;
                    self.given_up.push(GivenUpInstance {
                        occurrence: instance.1,
                        name,
                        cause: Cause::Unreadable,
                        why: format!("places model `{child}`, which has no valid identity"),
                        below,
                    });
                    continue;
                };
                NativePrototype::Local(definition)
            } else if reference.attribute("swIsVirtualComponent") == Some("YES") {
                let definition = match self.virtual_site(child, reference) {
                    Some(site) => self
                        .admit_definition(
                            NativeDefinition::tree_model(child, self.model_name(child))
                                .map(|definition| definition.with_bodies_from(site)),
                            Some(child),
                            "project SolidWorks virtual component",
                        )?
                        .map(|(id, _)| id),
                    None => None,
                };
                match definition {
                    Some(definition) => NativePrototype::Local(definition),
                    None => {
                        self.tally.virtual_components.push(name.clone());
                        NativePrototype::Unresolved
                    }
                }
            } else if let Some(path) = self.file_path(child).filter(|path| !path.trim().is_empty())
            {
                self.tally.external = self.tally.external.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("SolidWorks external component count overflows")
                })?;
                self.tally.external_documents.insert(path.to_string());
                NativePrototype::external(path, child_model.configuration)
            } else {
                let Some((definition, inserted)) = self.admit_definition(
                    Some(NativeDefinition::unlinked_model(child)),
                    Some(child),
                    "project SolidWorks unlinked component",
                )?
                else {
                    return Err(CodecError::malformed(
                        "SolidWorks unlinked component has no definition",
                    ));
                };
                if inserted {
                    self.tally.unlinked.push(definition.to_string());
                }
                NativePrototype::Local(definition)
            };
            self.ctx
                .charge_entities(1, "project SolidWorks component occurrence")?;
            let ordinal = u32::try_from(ordinal)
                .map_err(|_| CodecError::malformed("SolidWorks component ordinal exceeds u32"))?;
            let excluded_from_bom = flag(reference, "swExcludeFromBOM");
            let visible = flag(reference, "swHidden").map(|hidden| !hidden);
            let suppressed = flag(reference, "swSuppressed");
            self.occurrences.insert(instance.1.clone());
            let root = path.len() == 1;
            let own_shape = has_own_shape(reference, child_model.configuration_id);
            if !expands && suppressed != Some(true) && (root || own_shape) {
                self.native.push_part_instance(native::FlexibleInstance {
                    occurrence: instance.1.clone(),
                    name: name.clone(),
                    root,
                    own_shape,
                });
            }
            let child_definition = match &prototype {
                NativePrototype::Local(definition) => Some(definition.clone()),
                NativePrototype::External { .. } | NativePrototype::Unresolved => None,
            };
            if path.len() == 1 {
                self.native.push_root_instance(mirror::RootInstance {
                    component: number(reference, "swID"),
                    stamp: number(reference, "swTransformStamp"),
                    occurrence: instance.1.clone(),
                    model: child.to_string(),
                    transform,
                });
            }
            self.native.push_placement(
                NativePlacement::tree_child(instance, prototype, owner.clone())
                    .placed(ordinal, transform, name, visible)
                    .with_bom_exclusion(excluded_from_bom)
                    .with_suppression(suppressed),
            );
            if let (true, Some(child_definition)) = (expands, child_definition) {
                let unchanged = Arrangement::default();
                let (below, solved_in) = match (&own_key, below) {
                    (Some(key), Some(below)) => (below, Some(key)),
                    _ if self.expanded.insert(child) => (&unchanged, None),
                    _ => continue,
                };
                path.insert(child);
                self.children(child, &child_definition, path, below, solved_in)?;
                path.remove(child);
            }
        }
        Ok(())
    }
}

fn flag(reference: roxmltree::Node<'_, '_>, attribute: &str) -> Option<bool> {
    match reference.attribute(attribute) {
        Some("YES") => Some(true),
        Some("NO") => Some(false),
        _ => None,
    }
}

/// The names of the instances that the document's own models place: those of
/// the active configuration, and those of the other configurations that no
/// sub-assembly has too.
fn root_model_names(
    models: &BTreeMap<&str, Model<'_>>,
    active: &str,
    configurations: &[roxmltree::Node<'_, '_>],
) -> BTreeSet<String> {
    let names = |model: &Model<'_>| -> BTreeSet<String> {
        model
            .references
            .iter()
            .copied()
            .map(instance_name)
            .collect()
    };
    let roots = configurations
        .iter()
        .filter_map(|node| node.attribute("swModelRef"))
        .collect::<BTreeSet<_>>();
    let mut other = BTreeSet::new();
    let mut nested = BTreeSet::new();
    for (id, model) in models {
        if roots.contains(id) {
            other.extend(names(model));
        } else {
            nested.extend(names(model));
        }
    }
    let mut found = models.get(active).map(names).unwrap_or_default();
    found.extend(other.difference(&nested).cloned());
    found
}

/// Whether a part instance has a shape of its own in the assembly.
///
/// The assembly keeps the shape of a flexible part as a configuration that the
/// part document does not have, and the instance names it by its id. An
/// instance of the shape in the part document has the id of its model. So has
/// the first instance of a model when that one is flexible: the model then
/// takes the id of the shape. The configuration manager names that shape
/// ([`flexible_shape::Sections::shaped_instances`]).
fn has_own_shape(reference: roxmltree::Node<'_, '_>, model: Option<&str>) -> bool {
    match (reference.attribute("swConfigurationId"), model) {
        (Some(instance), Some(model)) => instance != model,
        _ => false,
    }
}

fn number(reference: roxmltree::Node<'_, '_>, attribute: &str) -> Option<u32> {
    reference.attribute(attribute)?.parse().ok()
}

fn instance_name(reference: roxmltree::Node<'_, '_>) -> String {
    let name = reference.attribute("swName").unwrap_or_default();
    match reference.attribute("swReferenceNumber") {
        Some(number) => format!("{name}-{number}"),
        None => name.to_string(),
    }
}

pub(crate) fn placement(text: &str) -> Option<Transform> {
    let mut values = [0.0_f64; 16];
    let mut count = 0_usize;
    for token in text.split_ascii_whitespace() {
        *values.get_mut(count)? = token
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())?;
        count = count.checked_add(1)?;
    }
    if count != 16 {
        return None;
    }
    let homogeneous = [values[3], values[7], values[11], values[15] - 1.0];
    if homogeneous
        .iter()
        .any(|value| value.abs() > EPS_HOMOGENEOUS_COLUMN)
    {
        return None;
    }
    let mut rows = [[0.0_f64; 4]; 3];
    for (i, row) in rows.iter_mut().enumerate() {
        for (j, cell) in row.iter_mut().take(3).enumerate() {
            let index = j.checked_mul(4)?.checked_add(i)?;
            *cell = *values.get(index)?;
        }
        let translation = 12_usize.checked_add(i)?;
        row[3] = *values.get(translation)? * NATIVE_TO_IR;
    }
    Transform::affine(rows)?.component_placement(EPS_PLACEMENT_SIMILARITY)
}

/// The path and name strings of the document list of the configuration stream `payload`, by index in
/// the object map. Empty where the stream has no list.
pub(crate) fn listed_strings(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
) -> Result<std::collections::BTreeMap<u32, String>, CodecError> {
    listed::documents::strings(ctx, payload)
}

pub(crate) fn root_definition_id() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("sldprt", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    )
}

#[cfg(test)]
mod tests;

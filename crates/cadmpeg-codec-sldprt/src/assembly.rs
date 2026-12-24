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

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, DecodeDepth, Product};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Decoded;
use cadmpeg_ir::design::container::{Container, Folder, OrderedKind, UnorderedKind};
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::ids::{IdentityKey, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::{Occurrence, ProductDefinition};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::unknown::part::{Cause, GivenUpPart};
use cadmpeg_ir::CadIr;

use cadmpeg_core::bytes::contains;

use crate::container::{
    active_configuration_index, is_embedded_document, unwrapped_name, virtual_component_key,
    xml_text, ContainerScan,
};
use crate::loss::{named, SldprtLossCode};

use self::native::{
    NativeAssembly, NativeDefinition, NativePlacement, NativePrototype, TreeSection,
};
use self::solved::{Arrangement, DisplayPlacements};

mod joints;
mod mates;
mod mirror;
pub(crate) mod native;
mod solved;

/// Section that holds the component instance tree.
const TREE_SECTION: &str = "swXmlContents/COMPINSTANCETREE";
/// Prefix and suffix of a configuration mate-list section, compared without
/// case and with `/` for the path separator.
const MATES_PREFIX: &str = "contents/config-";
const MATES_SUFFIX: &str = "-mateslist";
/// Class-name prefix of a mate record inside a mate-list section.
const MATE_CLASS_TOKEN: &[u8] = b"moMate";
/// The feature tree index section of a block-envelope or compound-file
/// document.
const KEYWORDS_SECTION: &str = "swXmlContents/KeyWords";
/// Prefix of a configuration section name, and the suffix of its feature
/// stream.
const CONFIG_PREFIX: &str = "Contents/Config-";
const RESOLVED_FEATURES_SUFFIX: &str = "-ResolvedFeatures";
/// `SolidWorks` stores assembly lengths in metres.
const METRES_TO_MILLIMETRES: f64 = 1000.0;
/// Largest admitted deviation of the matrix column that must be `(0, 0, 0, 1)`.
const EPS_HOMOGENEOUS_COLUMN: f64 = 1e-9;

/// Product definitions, occurrences, and losses projected from one assembly.
#[derive(Debug)]
pub(crate) struct AssemblyProjection {
    definitions: Vec<ProductDefinition>,
    links: Vec<native::AssemblyLink>,
    occurrences: Vec<Occurrence>,
    losses: Vec<LossNote>,
    /// The component tree sections the decode gives up.
    given_up: Vec<GivenUpPart>,
    /// The mate records, which the native namespace keeps.
    mates: Vec<mates::MateRecord>,
    /// The joint features of the active configuration's mates, in list
    /// order.
    joints: Vec<Feature>,
    /// Whether a section outside the embedded documents carries a Parasolid
    /// stream, or a capped probe left that open.
    carries_parasolid: bool,
    /// Each virtual component definition, the site key of its section, and
    /// its name.
    virtual_sites: Vec<(ProductDefinitionId, String, String)>,
    /// The component instances that the root model places.
    root_instances: Vec<mirror::RootInstance>,
    /// The component mirror features of the assembly.
    mirrors: Vec<mirror::ProjectedMirror>,
}

/// Part losses that `apply` removes from an assembly without its own
/// Parasolid stream.
const PART_MODEL_ABSENT: [SldprtLossCode; 3] = [
    SldprtLossCode::GeometryParasolidNotTransferred,
    SldprtLossCode::TopologyGraphNotTransferred,
    SldprtLossCode::ContainerNoParasolidStream,
];

impl AssemblyProjection {
    /// Add the projection to a decoded document.
    ///
    /// # Errors
    ///
    /// A given-up tree section whose stub the document already holds, or a
    /// resource refusal for the stub.
    pub(crate) fn apply(
        mut self,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        decoded: &mut Decoded,
    ) -> Result<(), CodecError> {
        let mut bodiless = Vec::new();
        if !self.virtual_sites.is_empty() {
            let mut sites = BTreeMap::new();
            for (_, site, _) in &self.virtual_sites {
                sites.entry(site.as_str()).or_insert_with(Vec::new);
            }
            for body in &decoded.ir.geometry.bodies {
                let id = body.id.as_str();
                for (at, _) in id.match_indices('@') {
                    if let Some(bodies) = sites.get_mut(&id[at + 1..]) {
                        bodies.push(body.id.clone());
                    }
                }
            }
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
        let root = self
            .definitions
            .iter()
            .find(|definition| definition.is_root())
            .map(|definition| definition.id.clone());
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
        if let Some(root) = root {
            state_mirrors(ctx, &mut decoded.ir, root, self.mirrors)?;
        }
        if ctx.depth() != DecodeDepth::Geometry && !self.joints.is_empty() {
            state_joints(decoded, std::mem::take(&mut self.joints))?;
        }
        decoded.body.losses.extend(self.losses);
        for part in self.given_up {
            decoded.body.losses.push(part.commit(
                ctx,
                &mut decoded.ir,
                &mut decoded.source_fidelity,
            )?);
        }
        decoded.ir.finalize();
        Ok(())
    }

    /// The site keys of the virtual component sections that the assembly
    /// places.
    pub(crate) fn virtual_site_keys(&self) -> BTreeSet<String> {
        self.virtual_sites
            .iter()
            .map(|(_, site, _)| site.clone())
            .collect()
    }

    /// Add the features of the `listed` mirrors, with one loss for those
    /// that state no operands.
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

/// State the mirror features of the assembly in a design scope of its root
/// definition. The features are independent members: the decoder states no
/// other part of the feature tree, so it states no order and no history.
fn state_mirrors(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    root: ProductDefinitionId,
    mirrors: Vec<mirror::ProjectedMirror>,
) -> Result<(), CodecError> {
    if mirrors.is_empty() {
        return Ok(());
    }
    ctx.charge_entities(
        cadmpeg_core::decode::u64_from_index(mirrors.len()) + 2,
        "project SolidWorks component mirrors",
    )?;
    let container: ContainerId = "sldprt:assembly:container#mirrors"
        .to_string()
        .try_into()
        .map_err(|_| CodecError::malformed("the mirror container id is not an id"))?;
    let features = mirrors
        .into_iter()
        .map(|mirror| mirror.feature)
        .collect::<Vec<_>>();
    ir.design.containers.push(Container::Unordered {
        name: None,
        id: container.clone(),
        kind: UnorderedKind::Group,
        members: features
            .iter()
            .map(|feature| Member::Feature(feature.id.clone()))
            .collect(),
    });
    ir.design.features.extend(features);
    // The scope lists each body that no definition outside it owns, the
    // bodies the root takes later among them.
    let spanned = ir.spanned_definitions(&root);
    let outside = ir
        .model
        .product_definitions
        .iter()
        .filter(|definition| !spanned.contains(definition.id.as_str()))
        .flat_map(|definition| &definition.bodies)
        .collect::<BTreeSet<_>>();
    let unproduced = ir
        .geometry
        .bodies
        .iter()
        .filter(|body| !outside.contains(&body.id))
        .map(|body| body.id.clone())
        .collect();
    ir.design.scopes.push(DesignScope {
        definition: root,
        roots: vec![container],
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: Vec::new(),
        unproduced,
        unstated: None,
    });
    Ok(())
}

/// The mirror features that the first `KeyWords` section lists, by
/// identifier. A section that does not parse lists none; the history reading
/// reports it.
fn listed_mirrors(
    ctx: &DecodeContext<'_>,
    keywords: Option<&[u8]>,
) -> Result<Vec<mirror::ListedMirror>, CodecError> {
    let Some(text) = keywords.and_then(xml_text) else {
        return Ok(Vec::new());
    };
    let document = match ctx.parse_xml(&text, "parse SolidWorks mirror feature list") {
        Ok(document) => document,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(_) => return Ok(Vec::new()),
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

/// The payload of each section of one name, or `None` where the copies of a
/// name differ.
type NamedPayloads<'a> = BTreeMap<String, Option<&'a [u8]>>;

fn keep_payload<'a>(payloads: &mut NamedPayloads<'a>, name: &str, payload: &'a [u8]) {
    payloads
        .entry(name.to_string())
        .and_modify(|kept| {
            if *kept != Some(payload) {
                *kept = None;
            }
        })
        .or_insert(Some(payload));
}

/// The mirror streams of configuration `index`, or of the only configuration
/// that stores features where `index` is not known.
fn mirror_streams<'a>(payloads: &NamedPayloads<'a>, index: Option<usize>) -> mirror::Streams<'a> {
    let index = index.or_else(|| {
        let mut stored = payloads.keys().filter_map(|name| {
            name.strip_prefix(CONFIG_PREFIX)?
                .strip_suffix(RESOLVED_FEATURES_SUFFIX)?
                .parse::<usize>()
                .ok()
        });
        let first = stored.next()?;
        stored.next().is_none().then_some(first)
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

/// Read the assembly structure of a scanned document.
///
/// Returns `None` for a part document and for a container-only decode. A
/// document with a mate-list section or a component tree is an assembly. An
/// assembly with no readable component tree gives a projection that holds only
/// a blocking loss.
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
    let mut configuration_payloads = NamedPayloads::new();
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
        } else if unwrapped == KEYWORDS_SECTION {
            keywords.get_or_insert(section.payload());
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
    if !is_assembly {
        return Ok(None);
    }
    let unreadable = format!(
        "The assembly document has no readable `{TREE_SECTION}` section. No occurrence, \
         placement, or component reference is transferred."
    );
    let mut native = match tree.map(xml_text) {
        Some(Some(_)) if trees_differ => NativeAssembly::structure_given_up(
            ctx,
            &trees,
            Cause::Undecoded,
            &format!(
                "The document holds different `{TREE_SECTION}` sections. No occurrence is \
                 transferred."
            ),
        )?,
        Some(Some(text)) => native_project(ctx, &text, &trees, &virtual_sections, display)?,
        Some(None) => {
            NativeAssembly::structure_given_up(ctx, &trees, Cause::Unreadable, &unreadable)?
        }
        None => NativeAssembly::structure_lost(unreadable),
    };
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
    if !mates.unread.is_empty() {
        native.push_loss(SldprtLossCode::AssemblyMateUnread.note(format!(
            "{} fact(s) of the mate lists are not read: {}.",
            mates.unread.len(),
            named(&mates.unread)
        )));
    }
    let mut projection = native.into_projection();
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
    projection.carries_parasolid = carries_parasolid;
    if ctx.wants(Product::ModelingHistory) {
        projection.state_listed_mirrors(
            &listed_mirrors(ctx, keywords)?,
            mirror_streams(&configuration_payloads, active_configuration_index(scan)),
        );
    }
    Ok(Some(projection))
}

/// The index of the one configuration whose mate lists `sections` hold.
fn sole_index(sections: &[(u32, &[u8])]) -> Option<u32> {
    let mut indices = sections.iter().map(|(index, _)| *index);
    let first = indices.next()?;
    indices.all(|index| index == first).then_some(first)
}

/// State the joint features of the mate records of configuration `active`,
/// and charge what their mapping leaves open.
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

/// Add the scope of the root definition that holds `joints`: one ordered
/// timeline whose members are the joints, in one mates folder. The scope
/// states no other member of the assembly's history, so it is marked
/// `unstated`, and every body of the root definition is unproduced. A scope
/// of the root that already exists takes the timeline as one more root.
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
    let held = decoded
        .ir
        .model
        .product_definitions
        .iter()
        .filter(|definition| definition.id != root)
        .flat_map(|definition| &definition.bodies)
        .collect::<BTreeSet<_>>();
    let unproduced = decoded
        .ir
        .geometry
        .bodies
        .iter()
        .map(|body| &body.id)
        .filter(|body| !held.contains(body))
        .cloned()
        .collect();
    let Some(last) = joints.len().checked_sub(1) else {
        return Ok(());
    };
    let last = u32::try_from(last)
        .map_err(|_| CodecError::malformed("SolidWorks mate count exceeds u32"))?;
    let id = ContainerId::from(cadmpeg_ir::ids::Identity::compose(
        &cadmpeg_ir::identity_namespace!("sldprt", "model", "container"),
        cadmpeg_ir::identity_key!("timeline"),
    ));
    let container = Container::Ordered {
        id: id.clone(),
        name: None,
        kind: OrderedKind::Timeline,
        members: joints
            .iter()
            .map(|feature| Member::Feature(feature.id.clone()))
            .collect(),
        folders: vec![Folder {
            name: None,
            first: 0,
            last,
        }],
        rollback: None,
        placement: None,
    };
    let design = &mut decoded.ir.design;
    // A scope that the component mirrors of the root already state takes this
    // timeline as one more root; a definition holds at most one scope.
    if let Some(scope) = design
        .scopes
        .iter_mut()
        .find(|scope| scope.definition == root)
    {
        scope.roots.push(id);
        scope.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
        design.containers.push(container);
        design.features.extend(joints);
        return Ok(());
    }
    design.scopes.push(DesignScope {
        definition: root,
        roots: vec![id],
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: Vec::new(),
        unproduced,
        unstated: Some(cadmpeg_ir::topology::Unstated::Members),
    });
    design.containers.push(container);
    design.features.extend(joints);
    Ok(())
}

/// The walk of the mate objects of configuration `index`'s mate list
/// `payload`, where the configuration's `Config-N` and `ResolvedFeatures`
/// streams give the class map that the list continues.
fn walk_mate_list(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    index: u32,
    payload: &[u8],
) -> Result<Option<crate::carchive::MateWalk>, CodecError> {
    let section = |wanted: &str| {
        scan.sections().find_map(|other| {
            other
                .name()
                .filter(|name| {
                    unwrapped_name(name)
                        .replace('\\', "/")
                        .eq_ignore_ascii_case(wanted)
                })
                .map(|_| other.payload())
        })
    };
    let stem = format!("Contents/Config-{index}");
    let (Some(config), Some(resolved)) =
        (section(&stem), section(&format!("{stem}-ResolvedFeatures")))
    else {
        return Ok(None);
    };
    let Some(version) = crate::carchive::walk_version(
        crate::container::declared_sw_version(scan),
        config,
        crate::container::storage_sw_version(scan),
    ) else {
        return Ok(None);
    };
    let Some(Ok((map, _))) =
        crate::carchive::configuration_map(ctx, config, resolved, Some(version))?
    else {
        return Ok(None);
    };
    crate::carchive::walk_mates(ctx, &map.classes, resolved, payload, Some(version))
}

/// `N` of a `Contents/Config-N-MatesList` section name, or `None` for another
/// name.
fn mate_list_index(name: &str) -> Option<u32> {
    let name = unwrapped_name(name).replace('\\', "/").to_ascii_lowercase();
    name.strip_prefix(MATES_PREFIX)
        .and_then(|rest| rest.strip_suffix(MATES_SUFFIX))
        .filter(|index| index.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|index| index.parse().ok())
}

/// Read the mate records of the mate-list sections, in configuration order.
/// Sections of one configuration hold one list.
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
    references: Vec<roxmltree::Node<'a, 'a>>,
}

struct File<'a> {
    path: Option<&'a str>,
    doc_type: Option<&'a str>,
}

/// Project the component tree text into product definitions and occurrences.
#[cfg(test)]
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    text: &str,
) -> Result<AssemblyProjection, CodecError> {
    Ok(native_project(ctx, text, &[test_tree(text)], &BTreeMap::new(), None)?.into_projection())
}

/// Project the component tree text with the display data section `display`.
#[cfg(test)]
pub(crate) fn project_with_display(
    ctx: &DecodeContext<'_>,
    text: &str,
    display: &[u8],
) -> Result<AssemblyProjection, CodecError> {
    let trees = [test_tree(text)];
    Ok(native_project(ctx, text, &trees, &BTreeMap::new(), Some(display))?.into_projection())
}

/// The section a test projection reads the component tree `text` from.
#[cfg(test)]
pub(crate) fn test_tree(text: &str) -> TreeSection<'_> {
    TreeSection {
        stream: cadmpeg_ir::stream_name!("swXmlContents/COMPINSTANCETREE"),
        stored: text.as_bytes(),
    }
}

/// Build the native structure of the component tree text, which the
/// sections `trees` hold. `virtual_sections` maps the key of each virtual
/// component section to its site key, or to `None` when sections share the
/// key. `display` is the display data section of the document.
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
    ctx.charge_entities(
        cadmpeg_core::decode::u64_from_index(files.len() + models.len()),
        "admit SolidWorks component tree models",
    )?;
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
    let Some(root_definition) = walk.root_definition(root_model)? else {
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
    tally.report(&mut native);
    Ok(native)
}

/// A component instance the walk gives up: its occurrence, its name, the
/// cause and why, and the occurrences below it that have no owner without it.
struct GivenUpInstance {
    occurrence: OccurrenceId,
    name: String,
    cause: Cause,
    why: String,
    below: Vec<OccurrenceId>,
}

/// Counts and names for the occurrence-level losses.
#[derive(Default)]
struct Tally {
    /// Sub-assembly definitions whose document link the native records keep.
    linked: Vec<String>,
    /// Sub-assembly definitions without a readable document path.
    unlinked: Vec<String>,
    external: usize,
    external_documents: BTreeSet<String>,
    virtual_components: Vec<String>,
    /// Instances without an identity that names an occurrence.
    unnamed: Vec<String>,
    /// Instances whose identity an earlier instance holds.
    repeated: Vec<String>,
    mirrored: Vec<String>,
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
                "{} sub-assembly definition(s) name no readable document path; their document \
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
        if !self.mirrored.is_empty() {
            native.push_loss(SldprtLossCode::AssemblyPlacementUnresolved.note(format!(
                "{} component instance(s) have a mirrored placement and are omitted: {}.",
                self.mirrored.len(),
                named(&self.mirrored)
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
    /// The stem of the document being decoded, which holds the
    /// `VirtualComp` sections.
    holder_stem: Option<String>,
    definitions: BTreeSet<&'a str>,
    /// Models whose component instances are already projected.
    expanded: BTreeSet<&'a str>,
    /// Occurrence identities already placed.
    occurrences: BTreeSet<OccurrenceId>,
    /// Occurrence identities placed or given up: a later instance with one
    /// of them repeats it.
    claimed: BTreeSet<OccurrenceId>,
    /// The instances given up, in walk order.
    given_up: Vec<GivenUpInstance>,
    /// Each sub-assembly model with a definition, and that definition, in
    /// walk order.
    subassemblies: Vec<(&'a str, ProductDefinitionId)>,
    /// Models that an instance marks as virtual components.
    virtual_models: BTreeSet<&'a str>,
    native: &'w mut NativeAssembly,
    tally: &'w mut Tally,
}

impl<'a> Walk<'_, 'a> {
    fn file_path(&self, model: &str) -> Option<&'a str> {
        let file = self.models.get(model)?.file?;
        self.files.get(file)?.path
    }

    /// The document stem of a model's file.
    fn model_name(&self, model: &str) -> Option<String> {
        let path = self.file_path(model)?;
        self::native::document_stem(path)
    }

    /// Whether a model is an assembly model: its document is an assembly, or,
    /// without a document type, it places instances.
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
                && stem
                    .get(at + 1..)
                    .is_some_and(|assembly| assembly.eq_ignore_ascii_case(holder))
        })
    }

    /// Record an instance's mark of its model as a virtual component.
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

    /// Record the document link of each sub-assembly definition. A virtual
    /// component lives in the document being decoded and has no link; a
    /// sub-assembly without a readable document path is reported unread.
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
            let document = cadmpeg_ir::products::ExternalDocument::path(path)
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
            let assembly = stem.get(at + 1..)?;
            if !assembly.eq_ignore_ascii_case(holder) {
                return None;
            }
            self.virtual_sections
                .get(&format!("{}-sldprt", name.to_ascii_lowercase()))?
                .clone()
        })
    }

    /// The product definition of a virtual component model whose document
    /// section has site key `site`, added once.
    fn virtual_definition(
        &mut self,
        model: &'a str,
        site: &str,
    ) -> Result<Option<ProductDefinitionId>, CodecError> {
        let Some(definition) = NativeDefinition::tree_model(model, self.model_name(model))
            .map(|definition| definition.with_bodies_from(site.to_string()))
        else {
            return Ok(None);
        };
        let id = definition.id().clone();
        if self.definitions.insert(model) {
            self.ctx
                .charge_entities(1, "project SolidWorks virtual component")?;
            self.native.push_definition(definition);
        }
        Ok(Some(id))
    }

    /// The root definition: the model of the active configuration, added
    /// first, or `None` for a model identity that is not a valid identity key.
    /// The root is the document being decoded, so it records no document link.
    fn root_definition(
        &mut self,
        model: &'a str,
    ) -> Result<Option<ProductDefinitionId>, CodecError> {
        let Some(definition) = NativeDefinition::tree_model(model, self.model_name(model))
            .map(NativeDefinition::into_root)
        else {
            return Ok(None);
        };
        let id = definition.id().clone();
        self.definitions.insert(model);
        self.ctx
            .charge_entities(1, "project SolidWorks assembly model")?;
        self.native.push_definition(definition);
        Ok(Some(id))
    }

    /// The product definition of an assembly model, added once, or `None` for
    /// a model identity that is not a valid identity key.
    fn definition(&mut self, model: &'a str) -> Result<Option<ProductDefinitionId>, CodecError> {
        let Some(definition) = NativeDefinition::tree_model(model, self.model_name(model)) else {
            return Ok(None);
        };
        let id = definition.id().clone();
        if self.definitions.insert(model) {
            self.ctx
                .charge_entities(1, "project SolidWorks assembly model")?;
            self.subassemblies.push((model, id.clone()));
            self.native.push_definition(definition);
        }
        Ok(Some(id))
    }

    /// The definition of the assembly model `model` that only the occurrence
    /// `occurrence` places, with the placements solved for it, or `None` for
    /// a model identity that is not a valid identity key.
    fn solved_definition(
        &mut self,
        model: &str,
        occurrence: &IdentityKey,
    ) -> Result<Option<ProductDefinitionId>, CodecError> {
        let Some(definition) =
            NativeDefinition::solved_model(model, occurrence, self.model_name(model))
        else {
            return Ok(None);
        };
        let id = definition.id().clone();
        self.ctx
            .charge_entities(1, "project SolidWorks solved assembly model")?;
        self.native.push_definition(definition);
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

    /// Project the instances of the assembly model `child`, which an omitted
    /// instance places, into its definition, which no instance then places.
    /// The instances of a model without a valid identity have no owner; they
    /// are added to the list `below` of the omitted instance.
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
        let Some(definition) = self.definition(child)? else {
            return Ok(());
        };
        self.expanded.insert(child);
        path.insert(child);
        self.children(child, &definition, path, &Arrangement::default(), None)?;
        path.remove(child);
        Ok(())
    }

    /// Collect in `below` the occurrences of the assembly model `model`,
    /// which has no valid identity and so no definition to own them, and
    /// project the assembly models they place as unplaced definitions.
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

    /// Charge each instance the walk gave up. An occurrence listed below a
    /// given-up instance that the walk placed or gave up itself is not
    /// dropped with it.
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

    /// Project the component instances of `model`, which its definition
    /// `owner` places, and those of each assembly model they place, once.
    /// `solved` holds the placements that differ from the model. `solved_in`
    /// is the key of the occurrence whose own definition `owner` is; an
    /// assembly instance with solved placements below it has such a
    /// definition.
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
            let text = reference.attribute("swTransform");
            let Some(transform) = text.and_then(placement) else {
                if text.is_some_and(is_mirrored) {
                    self.tally.mirrored.push(name);
                } else {
                    self.give_up(
                        instance.1,
                        name,
                        Cause::Undecoded,
                        "has no proper rigid placement".into(),
                    );
                }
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
                Some(below) if expands && !below.is_empty() => {
                    self.solved_definition(child, &instance.0)?
                }
                _ => None,
            };
            let own_key = own.as_ref().map(|_| instance.0.clone());
            let prototype = if let Some(definition) = own {
                NativePrototype::Local(definition)
            } else if expands {
                let Some(definition) = self.definition(child)? else {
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
                    Some(site) => self.virtual_definition(child, &site)?,
                    None => None,
                };
                match definition {
                    Some(definition) => NativePrototype::Local(definition),
                    None => {
                        self.tally.virtual_components.push(name.clone());
                        NativePrototype::Unresolved
                    }
                }
            } else {
                let path = self.file_path(child).unwrap_or_default();
                self.tally.external += 1;
                self.tally.external_documents.insert(path.to_string());
                NativePrototype::external(path, child_model.configuration)
            };
            self.ctx
                .charge_entities(1, "project SolidWorks component occurrence")?;
            let ordinal = u32::try_from(ordinal)
                .map_err(|_| CodecError::malformed("SolidWorks component ordinal exceeds u32"))?;
            let excluded_from_bom = flag(reference, "swExcludeFromBOM");
            let visible = flag(reference, "swHidden").map(|hidden| !hidden);
            let suppressed = flag(reference, "swSuppressed");
            self.occurrences.insert(instance.1.clone());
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

/// A `YES` or `NO` instance flag, or `None` where the attribute states
/// neither.
fn flag(reference: roxmltree::Node<'_, '_>, attribute: &str) -> Option<bool> {
    match reference.attribute(attribute) {
        Some("YES") => Some(true),
        Some("NO") => Some(false),
        _ => None,
    }
}

/// The integer value of an attribute.
fn number(reference: roxmltree::Node<'_, '_>, attribute: &str) -> Option<u32> {
    reference.attribute(attribute)?.parse().ok()
}

/// The instance name `SolidWorks` shows: `<swName>-<swReferenceNumber>`.
fn instance_name(reference: roxmltree::Node<'_, '_>) -> String {
    let name = reference.attribute("swName").unwrap_or_default();
    match reference.attribute("swReferenceNumber") {
        Some(number) => format!("{name}-{number}"),
        None => name.to_string(),
    }
}

/// Convert an `swTransform` value to a placement in millimetres.
///
/// The value is a row-vector 4x4 matrix: rows 0-2 hold the rotation rows of
/// `M` with a zero fourth column, and row 3 holds the translation and `1`. The
/// neutral transform is the column-vector form, so the rotation is transposed.
pub(crate) fn placement(text: &str) -> Option<Transform> {
    Transform::affine(placement_rows(text)?).filter(Transform::is_proper_rigid)
}

/// Whether an `swTransform` value is a rigid motion with a reflection: one
/// rotation row negated gives a proper rigid motion.
fn is_mirrored(text: &str) -> bool {
    placement_rows(text).is_some_and(|mut rows| {
        for cell in rows[0].iter_mut().take(3) {
            *cell = -*cell;
        }
        Transform::affine(rows).is_some_and(|transform| transform.is_proper_rigid())
    })
}

/// The affine rows of an `swTransform` value, in millimetres.
fn placement_rows(text: &str) -> Option<[[f64; 4]; 3]> {
    let mut values = [0.0_f64; 16];
    let mut count = 0;
    for token in text.split_ascii_whitespace() {
        *values.get_mut(count)? = token
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())?;
        count += 1;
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
            *cell = values[j * 4 + i];
        }
        row[3] = values[12 + i] * METRES_TO_MILLIMETRES;
    }
    Some(rows)
}

#[cfg(test)]
mod tests;

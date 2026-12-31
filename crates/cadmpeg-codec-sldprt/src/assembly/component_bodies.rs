// SPDX-License-Identifier: Apache-2.0
//! The bodies that an assembly changed in its components
//! (`docs/formats/sldprt.md` §11.12).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::products::{InstanceBodies, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::CadIr;

use crate::container::{component_body_key, ComponentBodyKey, Section};
use crate::loss::{named, SldprtLossCode};
use crate::sole::unanimous;

use super::nested_visibility::Instances;
use super::solved::{instance_path, InstancePath};
use super::{bodies_by_site, AssemblyProjection};

/// A component that the features of the assembly reach.
#[derive(Debug)]
pub(super) struct UserComponent {
    /// The instance names from the outermost component, or `None` where the
    /// path does not read.
    path: Option<InstancePath>,
    sections: BTreeSet<ComponentBodyKey>,
    /// Whether the component names a section in a form that is not read.
    names_unread: bool,
}

/// A placed part that shows the bodies of one section.
#[derive(Debug)]
pub(super) struct ChangedComponent {
    path: Vec<OccurrenceId>,
    name: String,
    pub(super) site: String,
}

/// The components that the root model `model` lists, each with the sections
/// that it names.
pub(super) fn user_components(
    ctx: &DecodeContext<'_>,
    model: roxmltree::Node<'_, '_>,
) -> Result<Vec<UserComponent>, CodecError> {
    let elements = model
        .children()
        .filter(|child| child.tag_name().name() == "swUserComponentList")
        .flat_map(|list| list.children())
        .filter(|child| child.tag_name().name() == "swUserComponent");
    let mut components = Vec::new();
    for element in elements {
        ctx.charge_entities(1, "read SolidWorks component body reference")?;
        let names = bracketed(element.attribute("swBodyStreamNames").unwrap_or_default());
        let mut names_unread = names.is_none();
        let mut sections = BTreeSet::new();
        for name in names.unwrap_or_default() {
            match component_body_key(name) {
                Some(key) => {
                    sections.insert(key);
                }
                None => names_unread = true,
            }
        }
        if names_unread || !sections.is_empty() {
            components.push(UserComponent {
                path: element.attribute("swReference").and_then(instance_path),
                sections,
                names_unread,
            });
        }
    }
    Ok(components)
}

/// The names of a list `[<name>][<name>]…`, or `None` for another form.
fn bracketed(text: &str) -> Option<Vec<&str>> {
    let mut names = Vec::new();
    let mut rest = text.trim();
    while !rest.is_empty() {
        let (name, after) = rest.strip_prefix('[')?.split_once(']')?;
        names.push(name.trim());
        rest = after.trim_start();
    }
    Some(names)
}

/// The sections of one name. Copies with the same contents are one section.
struct Stored<'a> {
    payload: &'a [u8],
    site: String,
    copies: usize,
    differing: bool,
}

impl Stored<'_> {
    fn sections(&self) -> usize {
        if self.differing {
            self.copies
        } else {
            1
        }
    }
}

/// The sections of changed component bodies, by name.
#[derive(Default)]
pub(super) struct Sections<'a> {
    stored: BTreeMap<ComponentBodyKey, Stored<'a>>,
}

/// Why sections are not joined to a component.
#[derive(Default)]
struct Unjoined {
    differing: usize,
    unnamed: usize,
    undecided: usize,
    unresolved: usize,
    shared: usize,
}

fn count(slot: &mut usize, more: usize) {
    if let Some(next) = slot.checked_add(more) {
        *slot = next;
    }
}

impl Unjoined {
    fn reasons(&self) -> Vec<String> {
        [
            (
                self.differing,
                "share a name with a section of other contents",
            ),
            (self.unnamed, "are named by no component"),
            (
                self.undecided,
                "are named for more than one configuration, and the document does not state the \
                 active one",
            ),
            (
                self.unresolved,
                "name a component that is not one placed part",
            ),
            (
                self.shared,
                "are not the only section that their component names, or are named more than once",
            ),
        ]
        .into_iter()
        .filter(|(sections, _)| *sections != 0)
        .map(|(sections, reason)| format!("{sections} {reason}"))
        .collect()
    }

    fn total(&self) -> usize {
        [
            self.differing,
            self.unnamed,
            self.undecided,
            self.unresolved,
            self.shared,
        ]
        .into_iter()
        .fold(0, |mut total, sections| {
            count(&mut total, sections);
            total
        })
    }
}

impl<'a> Sections<'a> {
    pub(super) fn push(&mut self, key: ComponentBodyKey, section: Section<'a>) {
        let payload = section.payload();
        self.stored
            .entry(key)
            .and_modify(|held| {
                count(&mut held.copies, 1);
                held.differing |= held.payload != payload;
            })
            .or_insert_with(|| Stored {
                payload,
                site: section.site_key(),
                copies: 1,
                differing: false,
            });
    }

    /// Joins the sections of the active configuration to the placed parts of
    /// `projection`, and reports each section that is not joined. A document
    /// that places no component keeps the sections as its own.
    pub(super) fn resolve(self, active: Option<usize>, projection: &mut AssemblyProjection) {
        let components = std::mem::take(&mut projection.user_components);
        if self.stored.is_empty() || projection.occurrences.is_empty() {
            return;
        }
        // The list belongs to the active configuration, and so does a section
        // that it names.
        let active = active.or_else(|| {
            unanimous(
                components
                    .iter()
                    .flat_map(|component| &component.sections)
                    .filter(|key| self.stored.contains_key(*key))
                    .map(|key| key.configuration),
            )
        });
        let instances = Instances::of(projection);
        let mut claims = BTreeMap::<ComponentBodyKey, Vec<Option<Vec<usize>>>>::new();
        let mut held = BTreeMap::<Vec<usize>, BTreeSet<ComponentBodyKey>>::new();
        let mut unread = BTreeSet::<Vec<usize>>::new();
        for component in &components {
            let steps = component
                .path
                .as_deref()
                .and_then(|path| instances.resolve(path))
                .filter(|steps| places_part(projection, steps));
            if component.names_unread {
                unread.extend(steps.clone());
            }
            for key in &component.sections {
                if active != Some(key.configuration) {
                    continue;
                }
                // A component that no feature changes names a section that the document does
                // not hold. Beside a stored one, such a name leaves the solids incomplete.
                if let Some(steps) = &steps {
                    held.entry(steps.clone()).or_default().insert(*key);
                }
                if self.stored.contains_key(key) {
                    claims.entry(*key).or_default().push(steps.clone());
                }
            }
        }
        let listed = components
            .iter()
            .flat_map(|component| &component.sections)
            .collect::<BTreeSet<_>>();
        let mut unjoined = Unjoined::default();
        let mut others = 0_usize;
        let mut joined = BTreeMap::<Vec<usize>, String>::new();
        for (key, stored) in self.stored {
            let sections = stored.sections();
            if active.is_some_and(|active| active != key.configuration) {
                count(&mut others, sections);
                continue;
            }
            if stored.differing {
                count(&mut unjoined.differing, sections);
                continue;
            }
            if !listed.contains(&key) {
                count(&mut unjoined.unnamed, sections);
                continue;
            }
            match claims.remove(&key).as_deref() {
                None | Some([]) => count(&mut unjoined.undecided, sections),
                Some([None]) => count(&mut unjoined.unresolved, sections),
                Some([Some(steps)])
                    if !unread.contains(steps)
                        && held.get(steps).is_some_and(|keys| keys.len() == 1) =>
                {
                    joined.insert(steps.clone(), stored.site);
                }
                Some(_) => count(&mut unjoined.shared, sections),
            }
        }
        let mut changed = Vec::new();
        for (steps, site) in joined {
            let placed = steps
                .iter()
                .filter_map(|step| projection.occurrences.get(*step));
            changed.push(ChangedComponent {
                path: placed
                    .clone()
                    .map(|occurrence| occurrence.id.clone())
                    .collect(),
                name: placed
                    .map(|occurrence| occurrence.name.as_deref().unwrap_or("unnamed"))
                    .collect::<Vec<_>>()
                    .join("/"),
                site,
            });
        }
        projection.changed_components = changed;
        let reasons = unjoined.reasons();
        if !reasons.is_empty() {
            let loss = SldprtLossCode::AssemblyComponentBodiesNotTransferred.note(format!(
                "{} section(s) of component bodies that the assembly changed are not \
                 transferred: {}. Their components keep the bodies of the part document.",
                unjoined.total(),
                reasons.join("; ")
            ));
            projection.losses.push(loss);
        }
        if others != 0 {
            let loss = SldprtLossCode::AssemblyConfigurationsNotTransferred.note(format!(
                "{others} section(s) of component bodies that the assembly changed belong to \
                 other configurations and are not transferred."
            ));
            projection.losses.push(loss);
        }
    }
}

/// Whether the last of `steps` places a part. A sub-assembly shows the bodies
/// of its own components, which the bodies of a section do not replace.
fn places_part(projection: &AssemblyProjection, steps: &[usize]) -> bool {
    let prototype = steps
        .last()
        .and_then(|last| projection.occurrences.get(*last))
        .map(|occurrence| &occurrence.prototype);
    projection
        .definitions
        .iter()
        .find(|definition| Some(&definition.id) == prototype)
        .is_some_and(|definition| {
            definition.kind != Some(ProductDefinitionKind::Assembly)
                && definition.occurrences.is_empty()
                && !is_assembly_file(definition)
        })
}

/// Whether `definition` is an assembly document that the component tree does
/// not expand.
fn is_assembly_file(definition: &ProductDefinition) -> bool {
    let Storage::External(document) = &definition.storage else {
        return false;
    };
    document
        .path
        .as_ref()
        .is_some_and(|path| path.as_str().to_ascii_lowercase().ends_with(".sldasm"))
}

impl AssemblyProjection {
    /// States the changed bodies of each component on the root definition.
    pub(super) fn state_changed_components(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &CadIr,
    ) -> Result<(), CodecError> {
        let components = std::mem::take(&mut self.changed_components);
        let mut held = bodies_by_site(ir, components.iter().map(|changed| changed.site.as_str()));
        let Some(root) = self
            .definitions
            .iter_mut()
            .find(|definition| definition.is_root())
        else {
            return Ok(());
        };
        let mut stated = Vec::new();
        let mut bodiless = Vec::new();
        for component in &components {
            let bodies = held.remove(component.site.as_str()).unwrap_or_default();
            if bodies.is_empty() {
                bodiless.push(component.name.as_str());
                continue;
            }
            ctx.charge_entities(1, "project SolidWorks changed component bodies")?;
            let steps = component.path.iter().map(|occurrence| PathStep {
                occurrence: StepRef::Occurrence(occurrence.clone()),
                configuration: None,
            });
            root.instance_bodies.push(InstanceBodies {
                occurrence: OccurrencePath(steps.collect()),
                bodies,
            });
            stated.push(component.name.as_str());
        }
        if !bodiless.is_empty() {
            self.losses.push(
                SldprtLossCode::AssemblyComponentBodiesNotTransferred.note(format!(
                    "{} section(s) of component bodies that the assembly changed give no decoded \
                     body. Their components keep the bodies of the part document: {}.",
                    bodiless.len(),
                    named(&bodiless)
                )),
            );
        }
        if !stated.is_empty() {
            self.losses.push(
                SldprtLossCode::AssemblyComponentSurfaceBodiesUnstated.note(format!(
                    "{} component(s) show the solids that the assembly changed in place of the \
                     bodies of the part. The assembly does not store a solid that it leaves as it \
                     is, or a surface body, and the component does not state one: {}.",
                    stated.len(),
                    named(&stated)
                )),
            );
        }
        Ok(())
    }
}

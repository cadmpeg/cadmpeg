// SPDX-License-Identifier: Apache-2.0
//! Component instances of an assembly document without a component instance
//! tree, read from its configuration stream (`docs/formats/sldprt.md` §11.9).
//!
//! The `moAssembly_c` stream lists the documents that the assembly uses and
//! states how many entries its root has. Each component is one entry, with the
//! instance name, the placement, a reference to its document and the
//! configuration name. The configuration manager `Contents/CMgr` names each
//! component again and holds its state.

mod components;
mod documents;
mod states;
mod text;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::ProductDefinitionId;

use crate::carchive::declaration::declaration_at;
use crate::loss::{named, SldprtLossCode};
use components::{Entry, Placed};

use super::mirror::RootInstance;
use super::native::{
    document_stem, NativeAssembly, NativeDefinition, NativePlacement, NativePrototype,
};

pub(super) const MANAGER_SECTION: &str = "Contents/CMgr";
const ASSEMBLY_CLASS: &str = "moAssembly_c";
const ROOT_MODEL: &str = "root";
/// The folder that holds the documents of virtual components while the
/// assembly is open. Each assembly has a folder of its own in it.
const VIRTUAL_FOLDER: &str = "VC~~";
/// How often a definition of an external document holds the document path: in
/// the document, in the source name, and in the identity, which writes a byte
/// as up to three.
const PATH_COPIES: usize = 5;

/// Whether a configuration stream is the stream of an assembly document.
pub(super) fn is_assembly_stream(payload: &[u8]) -> bool {
    declaration_at(payload, 0).is_some_and(|declaration| declaration.name == ASSEMBLY_CLASS)
}

/// The sections that an assembly document without an instance tree is read
/// from.
#[derive(Clone, Copy)]
pub(super) struct Sections<'a> {
    /// The only configuration stream.
    pub(super) configuration: &'a [u8],
    /// The configuration manager, when the document has a single one.
    pub(super) manager: Option<&'a [u8]>,
    pub(super) version: u32,
    /// The sections of the virtual components (§11.5).
    pub(super) virtual_components: &'a BTreeMap<String, Option<String>>,
}

/// Reads the components of the document. `None` when the configuration stream
/// does not have the layout.
pub(super) fn read(
    ctx: &DecodeContext<'_>,
    sections: Sections<'_>,
) -> Result<Option<NativeAssembly>, CodecError> {
    let payload = sections.configuration;
    let Some(root) = components::root(ctx, payload, sections.version)? else {
        return Ok(None);
    };
    let name = Some(root.name.clone()).filter(|name| !name.trim().is_empty());
    let Some(definition) = NativeDefinition::tree_model(ROOT_MODEL, name) else {
        return Ok(None);
    };
    let owner = definition.id().clone();
    let mut native = NativeAssembly::default();
    native.push_definition(definition.into_root());
    if root.stated == 0 {
        return Ok(Some(native));
    }
    let entries = components::entries(ctx, payload, &root, sections.version)?;
    if entries.is_empty() {
        return Ok(None);
    }
    let missing = root.stated - entries.len();
    let documents = documents::read(ctx, payload)?;
    let states = match sections.manager {
        Some(manager) => states::read(ctx, manager, sections.version)?,
        None => states::States::new(),
    };
    let mut project = Project {
        ctx,
        native,
        owner,
        assembly: root.name,
        documents: documents.unwrap_or_default(),
        states,
        virtual_sections: sections.virtual_components,
        external: BTreeMap::new(),
        local: BTreeMap::new(),
        claimed: BTreeSet::new(),
        tally: Tally::default(),
    };
    for (ordinal, entry) in entries.into_iter().enumerate() {
        project.entry(ordinal, entry)?;
    }
    Ok(Some(project.finish(missing)))
}

#[derive(Default)]
struct Tally {
    external: usize,
    placed: usize,
    unplaced: Vec<String>,
    undocumented: Vec<String>,
    virtual_components: Vec<String>,
    stateless: Vec<String>,
}

struct Project<'a> {
    ctx: &'a DecodeContext<'a>,
    native: NativeAssembly,
    owner: ProductDefinitionId,
    assembly: String,
    documents: documents::Documents,
    states: states::States,
    virtual_sections: &'a BTreeMap<String, Option<String>>,
    /// The external documents by their case-folded path, with the
    /// configurations that are charged.
    external: BTreeMap<String, (Arc<str>, BTreeSet<String>)>,
    /// The definitions of the virtual components by document number.
    local: BTreeMap<u32, ProductDefinitionId>,
    claimed: BTreeSet<u32>,
    tally: Tally,
}

impl Project<'_> {
    fn entry(&mut self, ordinal: usize, entry: Entry) -> Result<(), CodecError> {
        // The other entries are folders, which have no placement.
        if !entry.component && !is_instance_name(&entry.name) {
            return Ok(());
        }
        self.ctx
            .charge_entities(1, "project SolidWorks listed component")?;
        let instance = NativePlacement::tree_occurrence_id(&entry.id.to_string())
            .filter(|_| self.claimed.insert(entry.id));
        let (Some(placed), Some(instance)) = (entry.placed, instance) else {
            self.tally.unplaced.push(entry.name);
            return Ok(());
        };
        let (prototype, model) = self.prototype(&entry.name, entry.id, &placed)?;
        let state = self.states.get(&(entry.id, entry.name.clone())).copied();
        let visible = state.and_then(|state| state.visible);
        let suppressed = state.and_then(|state| state.suppressed);
        if visible.is_none() || suppressed.is_none() {
            self.tally.stateless.push(entry.name.clone());
        }
        let ordinal = u32::try_from(ordinal)
            .map_err(|_| CodecError::malformed("SolidWorks component ordinal exceeds u32"))?;
        self.tally.placed += 1;
        self.native.push_root_instance(RootInstance {
            component: Some(entry.id),
            stamp: placed.stamp,
            occurrence: instance.1.clone(),
            model,
            transform: placed.transform,
        });
        self.native.push_placement(
            NativePlacement::tree_child(instance, prototype, self.owner.clone())
                .placed(ordinal, placed.transform, entry.name, visible)
                .with_suppression(suppressed),
        );
        Ok(())
    }

    /// The prototype of a component, and a text that is the same for the
    /// components of one model.
    fn prototype(
        &mut self,
        name: &str,
        id: u32,
        placed: &Placed,
    ) -> Result<(NativePrototype, String), CodecError> {
        let stated = placed.document.and_then(|number| {
            let path = self.documents.get(&number)?;
            (!path.trim().is_empty()).then_some((number, path))
        });
        let Some((number, path)) = stated else {
            self.tally.undocumented.push(name.to_owned());
            return Ok((NativePrototype::Unresolved, format!("component {id}")));
        };
        let model = |document: &str| format!("{document}\n{}", placed.configuration);
        let own = virtual_component(path, &self.assembly, self.virtual_sections);
        if let Some(own) = own {
            let model = model(&format!("document {number}"));
            let definition = match (self.local.get(&number), own) {
                (Some(known), _) => Some(known.clone()),
                (None, VirtualDocument::Held(site)) => {
                    let definition = NativeDefinition::tree_model(
                        &format!("document-{number}"),
                        document_stem(path),
                    )
                    .map(|definition| definition.with_bodies_from(site));
                    self.ctx
                        .charge_entities(1, "define SolidWorks virtual component")?;
                    definition.map(|definition| {
                        let id = definition.id().clone();
                        self.native.push_definition(definition);
                        self.local.insert(number, id.clone());
                        id
                    })
                }
                (None, VirtualDocument::Missing) => None,
            };
            return Ok((
                definition.map_or_else(
                    || {
                        self.tally.virtual_components.push(name.to_owned());
                        NativePrototype::Unresolved
                    },
                    NativePrototype::Local,
                ),
                model,
            ));
        }
        let folded = folded(path);
        let model = model(&folded);
        let (document, configurations) = self
            .external
            .entry(folded)
            .or_insert_with(|| (path.as_str().into(), BTreeSet::new()));
        if !configurations.contains(&placed.configuration) {
            self.ctx
                .charge_entities(1, "define SolidWorks listed document")?;
            self.ctx.retain_bytes(
                u64_from_index(document.len() * PATH_COPIES + placed.configuration.len()),
                "define SolidWorks listed document",
            )?;
            configurations.insert(placed.configuration.clone());
        }
        self.tally.external += 1;
        Ok((
            NativePrototype::external(document.clone(), Some(&placed.configuration)),
            model,
        ))
    }

    fn finish(self, missing: usize) -> NativeAssembly {
        let Self {
            mut native, tally, ..
        } = self;
        if tally.external > 0 {
            native.push_loss(SldprtLossCode::AssemblyComponentsExternal.note(format!(
                "{} component occurrence(s) reference {} external document(s). The \
                 referenced documents are not opened.",
                tally.external,
                self.external.len()
            )));
        }
        if !tally.virtual_components.is_empty() {
            native.push_loss(
                SldprtLossCode::AssemblyVirtualComponentsNotTransferred.note(format!(
                    "{} virtual component occurrence(s) have no body source and are not \
                     transferred: {}.",
                    tally.virtual_components.len(),
                    named(&tally.virtual_components)
                )),
            );
        }
        if !tally.undocumented.is_empty() {
            native.push_loss(
                SldprtLossCode::AssemblyComponentDocumentUnread.note(format!(
                "{} component(s) are placed without their document, because the reference to it \
                 or the document list is not read: {}.",
                tally.undocumented.len(),
                named(&tally.undocumented)
            )),
            );
        }
        if !tally.unplaced.is_empty() {
            native.push_loss(SldprtLossCode::AssemblyPlacementUnresolved.note(format!(
                "{} listed component(s) have no readable placement or no identity of their own \
                 and are omitted: {}.",
                tally.unplaced.len(),
                named(&tally.unplaced)
            )));
        }
        if missing > 0 {
            native.push_loss(SldprtLossCode::AssemblyPlacementUnresolved.note(format!(
                "The assembly lists {missing} more component(s) or folder(s) than are read. They \
                 are omitted."
            )));
        }
        if !tally.stateless.is_empty() {
            native.push_loss(SldprtLossCode::AssemblyComponentStateUnread.note(format!(
                "The configuration manager does not give a readable visibility or suppression of \
                 {} component(s): {}.",
                tally.stateless.len(),
                named(&tally.stateless)
            )));
        }
        if tally.placed > 0 {
            native.push_loss(SldprtLossCode::AssemblyComponentBomUnread.note(format!(
                "It is not read whether {} component(s) are excluded from the bill of materials.",
                tally.placed
            )));
        }
        native
    }
}

/// Paths that differ only in case are one document.
fn folded(path: &str) -> String {
    path.to_lowercase()
}

/// Whether `name` is `<document stem>-<instance number>`.
fn is_instance_name(name: &str) -> bool {
    name.rsplit_once('-').is_some_and(|(stem, number)| {
        !stem.is_empty() && !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
    })
}

/// Where the assembly document holds the document of a virtual component.
enum VirtualDocument {
    /// In the section with this name.
    Held(String),
    /// In no section, or in more than one.
    Missing,
}

/// The virtual component with the document `path`. `None` for a document that
/// is not one of a virtual component.
///
/// The document of a virtual component is `<name>^<assembly>`. It stands in
/// the folder of the assembly of that name below the folder of all virtual
/// components, or the assembly document holds a section of that name.
fn virtual_component(
    path: &str,
    assembly: &str,
    sections: &BTreeMap<String, Option<String>>,
) -> Option<VirtualDocument> {
    let stem = document_stem(path)?;
    let mut folders = path.rsplit(['\\', '/']).skip(1);
    let holder = folders.next();
    let stands = folders
        .next()
        .is_some_and(|folder| folder.eq_ignore_ascii_case(VIRTUAL_FOLDER));
    let of = |holder: &str| {
        stem.match_indices('^').find_map(|(at, _)| {
            let name = stem.get(..at).filter(|name| !name.is_empty())?;
            let rest = stem.get(at + 1..)?;
            rest.eq_ignore_ascii_case(holder)
                .then(|| sections.get(&format!("{}-sldprt", name.to_ascii_lowercase())))
        })
    };
    let held = |section: Option<&Option<String>>| {
        section
            .cloned()
            .flatten()
            .map_or(VirtualDocument::Missing, VirtualDocument::Held)
    };
    if stands && stem.contains('^') {
        return Some(held(holder.and_then(of).flatten()));
    }
    of(assembly).flatten().map(|section| held(Some(section)))
}

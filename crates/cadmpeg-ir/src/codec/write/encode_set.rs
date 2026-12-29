// SPDX-License-Identifier: Apache-2.0
//! The part of a document that one output of an encode set holds (§3.4,
//! Encode sets).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use super::{NamedOutside, OutputNames};
use crate::arenas::{Arena, Seed};
use crate::design::ids::{ContainerId, FeatureId};
use crate::document::{CadIr, Design};
use crate::give_up::Released;
use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use crate::products::{ProductDefinition, Storage};
use crate::provenance::ExternalDocument;
use crate::queries::history::{visit_owned_by_features, MemberOwner};
use crate::queries::timeline::Timelines;
use crate::report::loss::LossNote;
use crate::tessellation::Meshed;

/// The document that the output of `definition` holds, where `root` is the
/// root definition of `ir` and `names` holds the caller's output names.
///
/// The output holds `definition`, each `Embedded` definition that an
/// occurrence it holds places, and their bodies. The root output also holds
/// each `Embedded` definition that no occurrence places, and the bodies that
/// no definition lists. Each other definition that an occurrence of the
/// output places stays as a link: a `File` definition becomes an `External`
/// one named by its output's name. Each output holds its definition as its
/// root, and takes the definition's own source where it records one; where
/// it records none, the root output keeps the document's source and any
/// other output has none (§3.4, `Inherit`).
///
/// The records of each definition the output does not hold belong to that
/// definition's own output, so this one drops them: the definition's
/// meshes and point clouds, its design scope with every record of the scope,
/// and each record that needs a record left out, such as the tessellation of
/// a body or an annotation on a face (§3.3). The factory of a table-driven member, which
/// no target stores, leaves with its own loss, so that it drops nothing.
/// A native record belongs to the output of
/// the definition whose key qualifies its scope, and to the root output
/// where its scope is unqualified (§2.2). A record that no definition owns belongs to
/// the root output; the output of another definition holds it only where a
/// record that output holds names it. Returns the document with what the
/// removal of the records it leaves out released. Each output of one encode
/// set passes the same `outside` ([`super::without_faces_and_bodies`]).
///
/// # Errors
///
/// Returns a malformed error where the geometry does not serialize, and a
/// resource refusal of `ctx` for the removal of the records.
pub(super) fn output_document(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    definition: Option<&ProductDefinitionId>,
    root: Option<&ProductDefinitionId>,
    names: &OutputNames,
    outside: &mut Option<NamedOutside>,
) -> Result<(CadIr, Released), CodecError> {
    let model = &ir.model;
    let definitions: BTreeMap<&ProductDefinitionId, &ProductDefinition> = model
        .product_definitions
        .iter()
        .map(|definition| (&definition.id, definition))
        .collect();
    let prototypes: BTreeMap<&OccurrenceId, &ProductDefinitionId> = model
        .occurrences
        .iter()
        .map(|occurrence| (&occurrence.id, &occurrence.prototype))
        .collect();
    let is_root = definition == root;
    let mut held: BTreeSet<&ProductDefinitionId> = definition.into_iter().collect();
    if is_root {
        held.extend(
            crate::queries::placed::unplaced_definitions(model)
                .filter(|definition| matches!(definition.storage, Storage::Embedded))
                .map(|definition| &definition.id),
        );
    }
    let mut pending: Vec<&ProductDefinitionId> = held.iter().copied().collect();
    let mut linked = BTreeSet::new();
    let mut occurrences = BTreeSet::new();
    while let Some(id) = pending.pop() {
        let Some(holder) = definitions.get(id) else {
            continue;
        };
        for occurrence in &holder.occurrences {
            occurrences.insert(occurrence.clone());
            let Some(prototype) = prototypes
                .get(occurrence)
                .and_then(|prototype| definitions.get(prototype))
            else {
                continue;
            };
            if !matches!(prototype.storage, Storage::Embedded) {
                linked.insert(&prototype.id);
            } else if held.insert(&prototype.id) {
                pending.push(&prototype.id);
            }
        }
    }
    let kept: BTreeSet<&BodyId> = held
        .iter()
        .filter_map(|id| definitions.get(id))
        .flat_map(|definition| definition.listed_bodies())
        .collect();
    let owned: BTreeSet<&BodyId> = (model.product_definitions.iter())
        .flat_map(ProductDefinition::listed_bodies)
        .collect();
    let removed: BTreeSet<&BodyId> = ir
        .geometry
        .bodies
        .iter()
        .map(|body| &body.id)
        .filter(|body| !kept.contains(*body) && (!is_root || owned.contains(*body)))
        .collect();
    let mut out = if removed.is_empty() {
        ir.clone()
    } else {
        super::without_faces_and_bodies(
            ctx,
            ir,
            &BTreeSet::new(),
            &removed.iter().map(|body| body.as_str()).collect(),
            outside,
        )?
    };
    super::cages::forget_bodies(&mut out, &removed);
    let held: BTreeSet<ProductDefinitionId> = held.into_iter().cloned().collect();
    let linked: BTreeSet<ProductDefinitionId> = linked
        .into_iter()
        .filter(|id| !held.contains(*id))
        .cloned()
        .collect();
    out.model
        .product_definitions
        .retain(|definition| held.contains(&definition.id) || linked.contains(&definition.id));
    for definition in &mut out.model.product_definitions {
        if !linked.contains(&definition.id) || !matches!(definition.storage, Storage::File { .. }) {
            continue;
        }
        let Some(name) = names.get(&definition.id) else {
            continue;
        };
        definition.storage = Storage::External(ExternalDocument::path(name.as_str()));
        definition.bodies.clear();
        definition.occurrences.clear();
        definition.instance_bodies.clear();
    }
    for definition in &mut out.model.product_definitions {
        definition.generated_from = None;
    }
    out.model
        .occurrences
        .retain(|occurrence| occurrences.contains(&occurrence.id));
    let gone: BTreeSet<String> = {
        let kept = identities(&out);
        identities(ir)
            .difference(&kept)
            .map(|id| (*id).to_owned())
            .collect()
    };
    let (others, mut unowned) = unheld_records(ir, &definitions, root, &held);
    if is_root {
        unowned.clear();
    }
    let own = definition.and_then(|definition| {
        out.model
            .product_definitions
            .iter_mut()
            .find(|stated| &stated.id == definition)
    });
    if let Some(Storage::File { source, .. }) = own.map(|own| &mut own.storage) {
        match source.take() {
            Some(source) => out.source = Some(source),
            None if !is_root => out.source = None,
            None => {}
        }
    }
    if gone.is_empty() && others.is_empty() && unowned.is_empty() {
        return Ok((out, Released::default()));
    }
    let released = crate::give_up::drop_records_needing(ctx, &mut out, gone, others, unowned)?;
    Ok((out, released))
}

#[derive(Default)]
pub(super) struct Holdings {
    held: BTreeMap<String, usize>,
    outputs: BTreeMap<usize, Output>,
}

struct Output {
    needs: BTreeMap<String, BTreeSet<String>>,
    partial: BTreeSet<String>,
}

#[derive(Clone, Copy)]
enum Unheld {
    Dropped,
    Partial,
}

impl Holdings {
    pub(super) fn add(&mut self, output: usize, document: &CadIr, released: Released) {
        let holds = record_ids(document);
        let partial = released
            .marked
            .into_iter()
            .chain(released.states.into_keys().map(|(_, state)| state))
            .filter(|record| holds.contains(record))
            .collect();
        for id in holds {
            self.held.entry(id).or_insert(output);
        }
        self.outputs.insert(
            output,
            Output {
                needs: released.needs,
                partial,
            },
        );
    }

    /// The `export:record.unheld` losses of the outputs added so far, the
    /// output at each position named by `names`: each record of `ir` that
    /// no output holds, other than those of `named`, which another loss
    /// names, and each record that an output holds in a partial form, each
    /// with the records of other outputs that it needs in each output that
    /// left it out or holds it in part (§3.4, Encode sets).
    pub(super) fn losses(
        &self,
        format: &str,
        ir: &CadIr,
        names: &[String],
        named: &BTreeSet<&str>,
    ) -> Vec<LossNote> {
        let lost = record_ids(ir)
            .into_iter()
            .filter(|id| !self.held.contains_key(id) && !named.contains(id.as_str()))
            .flat_map(|id| {
                let entries: Vec<String> = self
                    .outputs
                    .iter()
                    .filter(|(_, left)| left.needs.contains_key(&id))
                    .map(|(output, left)| self.entry(&id, *output, left, Unheld::Dropped, names))
                    .collect();
                if entries.is_empty() {
                    vec![id]
                } else {
                    entries
                }
            });
        let partial = self.outputs.iter().flat_map(|(output, left)| {
            left.partial
                .iter()
                .map(|id| self.entry(id, *output, left, Unheld::Partial, names))
        });
        super::loss::listed(
            super::loss::ExportLossCode::RecordUnheld,
            format,
            "holds these records in no output of the encode set",
            lost,
        )
        .into_iter()
        .chain(super::loss::listed(
            super::loss::ExportLossCode::RecordUnheld,
            format,
            "holds these records without the records of other outputs they name",
            partial,
        ))
        .collect()
    }

    fn entry(
        &self,
        record: &str,
        output: usize,
        left: &Output,
        form: Unheld,
        names: &[String],
    ) -> String {
        let name = |output: usize| format!("{:?}", names.get(output).map_or("", String::as_str));
        let mut entry = match form {
            Unheld::Dropped => format!("{record} from {}", name(output)),
            Unheld::Partial => format!("{record} in {}", name(output)),
        };
        let needs = &left.needs;
        let mut causes = BTreeSet::new();
        let mut seen = BTreeSet::from([record]);
        let mut pending: Vec<&str> = vec![record];
        while let Some(id) = pending.pop() {
            for named in needs.get(id).into_iter().flatten() {
                if !seen.insert(named.as_str()) {
                    continue;
                }
                match self.held.get(named) {
                    Some(holder) => {
                        causes.insert(format!("{named} of {}", name(*holder)));
                    }
                    None if needs.contains_key(named) => pending.push(named),
                    None => {
                        causes.insert(named.clone());
                    }
                }
            }
        }
        if !causes.is_empty() {
            entry.push_str(" needs ");
            entry.push_str(&causes.into_iter().collect::<Vec<_>>().join(" and "));
        }
        entry
    }
}

fn record_ids(ir: &CadIr) -> BTreeSet<String> {
    ir.arenas()
        .record_ids()
        .into_values()
        .flat_map(|(_, ids)| ids)
        .chain(
            ir.native
                .0
                .values()
                .flat_map(|namespace| namespace.arenas().values().flatten())
                .map(crate::native::NativeRecord::id),
        )
        .map(str::to_owned)
        .collect()
}

fn identities(ir: &CadIr) -> BTreeSet<&str> {
    ir.geometry
        .identities()
        .into_iter()
        .chain(
            ir.model
                .product_definitions
                .iter()
                .map(|stated| stated.id.as_str()),
        )
        .chain(
            ir.model
                .occurrences
                .iter()
                .map(|occurrence| occurrence.id.as_str()),
        )
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Reach {
    Held,
    Other,
    Unowned,
}

type ScopedRecords<'a> = Vec<(&'a str, Option<&'a ProductDefinitionId>)>;

fn design_records(design: &Design) -> [(&'static str, ScopedRecords<'_>); 23] {
    let Design {
        scopes,
        containers,
        features,
        sketches: _,
        sketch_entities: _,
        sketch_constraints: _,
        spatial_sketches: _,
        spatial_sketch_entities: _,
        spatial_sketch_constraints: _,
        sheet_metal_rules,
        parameters,
        spreadsheets: _,
        programs,
        configurations,
        arrangements,
        publications,
        evaluations,
        welds,
        cable_routes,
        motion_studies,
        motion_traces,
        contact_sets,
        configuration_rules,
        names: _,
    } = design;
    let timelines = Timelines::new(design);
    let mut feature_scopes: BTreeMap<&FeatureId, &ProductDefinitionId> = BTreeMap::new();
    let mut container_scopes: BTreeMap<&ContainerId, &ProductDefinitionId> = BTreeMap::new();
    for scope in scopes {
        let timeline = timelines.of(scope);
        for held in &timeline.containers {
            container_scopes
                .entry(held.container.id())
                .or_insert(&scope.definition);
        }
        for entry in &timeline.features {
            feature_scopes
                .entry(entry.feature)
                .or_insert(&scope.definition);
        }
    }
    let feature = |id: &FeatureId| feature_scopes.get(id).copied();
    let mut sketches = Vec::new();
    let mut sketch_entities = Vec::new();
    let mut sketch_constraints = Vec::new();
    let mut spatial_sketches = Vec::new();
    let mut spatial_sketch_entities = Vec::new();
    let mut spatial_sketch_constraints = Vec::new();
    let mut spreadsheets = Vec::new();
    visit_owned_by_features(design, |arena, id, owner| {
        let scope = match owner {
            Some(MemberOwner::Feature(f)) => feature(f),
            Some(MemberOwner::Container(c)) => container_scopes.get(c).copied(),
            None => None,
        };
        let target = match arena {
            "sketches" => &mut sketches,
            "sketch_entities" => &mut sketch_entities,
            "sketch_constraints" => &mut sketch_constraints,
            "spatial_sketches" => &mut spatial_sketches,
            "spatial_sketch_entities" => &mut spatial_sketch_entities,
            "spatial_sketch_constraints" => &mut spatial_sketch_constraints,
            "spreadsheets" => &mut spreadsheets,
            _ => return,
        };
        target.push((id, scope));
    });
    macro_rules! rows {
        ($arena:ident, $record:ident => $scope:expr) => {
            (
                stringify!($arena),
                $arena
                    .iter()
                    .map(|$record| ($record.id.as_str(), $scope))
                    .collect(),
            )
        };
    }
    [
        (
            "scopes",
            scopes
                .iter()
                .map(|scope| (scope.definition.as_str(), Some(&scope.definition)))
                .collect(),
        ),
        (
            "containers",
            containers
                .iter()
                .map(|container| {
                    let id = container.id();
                    (id.as_str(), container_scopes.get(id).copied())
                })
                .collect(),
        ),
        rows!(features, stated => feature(&stated.id)),
        ("sketches", sketches),
        ("sketch_entities", sketch_entities),
        ("sketch_constraints", sketch_constraints),
        ("spatial_sketches", spatial_sketches),
        ("spatial_sketch_entities", spatial_sketch_entities),
        ("spatial_sketch_constraints", spatial_sketch_constraints),
        rows!(sheet_metal_rules, rule => Some(&rule.scope)),
        rows!(parameters, parameter => Some(&parameter.scope)),
        ("spreadsheets", spreadsheets),
        rows!(programs, program => Some(&program.scope)),
        rows!(configurations, configuration => Some(&configuration.scope)),
        rows!(arrangements, arrangement => Some(&arrangement.scope)),
        rows!(publications, publication => Some(&publication.scope)),
        rows!(evaluations, evaluation => Some(&evaluation.scope)),
        rows!(welds, record => Some(&record.scope)),
        rows!(cable_routes, record => Some(&record.scope)),
        rows!(motion_studies, record => Some(&record.scope)),
        rows!(motion_traces, record => Some(&record.scope)),
        rows!(contact_sets, record => Some(&record.scope)),
        rows!(configuration_rules, record => Some(&record.scope)),
    ]
}

/// The records of `ir` that the output of the definitions `held` leaves
/// out: those another definition of `definitions` owns, then those no
/// definition owns. A design record is owned by the definition of its scope
/// ([`design_records`]); a mesh of a definition and a point cloud by their
/// definition; a native record by the `File` definition whose key qualifies
/// its scope, and by the root definition where its scope is unqualified
/// (§2.2).
fn unheld_records(
    ir: &CadIr,
    definitions: &BTreeMap<&ProductDefinitionId, &ProductDefinition>,
    root: Option<&ProductDefinitionId>,
    held: &BTreeSet<ProductDefinitionId>,
) -> (Vec<Seed>, Vec<Seed>) {
    let of = |definition: Option<&ProductDefinitionId>| match definition {
        Some(definition) if held.contains(definition) => Reach::Held,
        Some(definition) if definitions.contains_key(definition) => Reach::Other,
        Some(_) | None => Reach::Unowned,
    };
    let model = &ir.model;
    let tessellations = model.tessellations.iter().filter_map(|tessellation| {
        let reach = match &tessellation.of {
            Meshed::Display { definition } | Meshed::Definition { definition, .. } => {
                of(Some(definition))
            }
            Meshed::Unresolved => Reach::Unowned,
            Meshed::Body { .. } | Meshed::Presentation { .. } => return None,
        };
        Some((tessellation.id.as_str(), reach))
    });
    let point_clouds = model
        .point_clouds
        .iter()
        .map(|cloud| (cloud.id.as_str(), of(Some(&cloud.definition))));
    let files: BTreeMap<&str, &ProductDefinitionId> = definitions
        .iter()
        .filter(|(_, definition)| matches!(definition.storage, Storage::File { .. }))
        .filter_map(|(id, _)| Some((id.as_str().split_once('#')?.1, *id)))
        .collect();
    let scoped = |id: &str| crate::ids::component::key(id).map(|key| of(files.get(key).copied()));
    let mut others = Vec::new();
    let mut unowned = Vec::new();
    let mut sort = |home: &'static str,
                    field: &'static str,
                    records: &mut dyn Iterator<Item = (&str, Reach)>| {
        let Some(arena) = Arena::home(home, field) else {
            return;
        };
        for (id, reach) in records {
            let seed = Seed {
                arena: arena.clone(),
                id: id.to_owned(),
            };
            match reach {
                Reach::Held => {}
                Reach::Other => others.push(seed),
                Reach::Unowned => unowned.push(seed),
            }
        }
    };
    sort("model", "tessellations", &mut { tessellations });
    sort("model", "point_clouds", &mut { point_clouds });
    for (field, records) in design_records(&ir.design) {
        sort(
            "design",
            field,
            &mut records.into_iter().map(|(id, scope)| (id, of(scope))),
        );
    }
    for (codec, namespace) in &ir.native.0 {
        for (arena, records) in namespace.arenas() {
            for record in records {
                let id = record.id();
                let reach = scoped(id).unwrap_or_else(|| of(root));
                let seed = Seed {
                    arena: Arena::Native {
                        codec: codec.as_str().to_owned(),
                        arena: arena.as_str().to_owned(),
                    },
                    id: id.to_owned(),
                };
                match reach {
                    Reach::Held => {}
                    Reach::Other => others.push(seed),
                    Reach::Unowned => unowned.push(seed),
                }
            }
        }
    }
    (others, unowned)
}

// SPDX-License-Identifier: Apache-2.0
//! The part of a document that one output of an encode set holds (§3.4,
//! Encode sets).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use super::OutputNames;
use crate::design::edit::history::History;
use crate::design::feature::FeatureOperation;
use crate::design::refs::Member;
use crate::document::{CadIr, Design};
use crate::features::FeatureId;
use crate::give_up::{Arena, Released, Seed};
use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use crate::products::{ExternalDocument, ProductDefinition, Storage};
use crate::report::loss::LossNote;
use crate::sketches::{SketchId, SpatialSketchId};
use crate::spreadsheets::SpreadsheetId;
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
/// removal of the records it leaves out released.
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
            crate::products::unplaced_definitions(model)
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
    let listed = |definition: &'_ ProductDefinition| -> Vec<BodyId> {
        definition
            .bodies
            .iter()
            .chain(
                definition
                    .instance_bodies
                    .iter()
                    .flat_map(|instance| &instance.bodies),
            )
            .cloned()
            .collect()
    };
    let kept: BTreeSet<BodyId> = held
        .iter()
        .filter_map(|id| definitions.get(id))
        .flat_map(|definition| listed(definition))
        .collect();
    let owned: BTreeSet<BodyId> = model.product_definitions.iter().flat_map(listed).collect();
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
            ir,
            &BTreeSet::new(),
            &removed.iter().map(|body| body.as_str()).collect(),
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
        definition.sketches.clear();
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

/// What the outputs of an encode set hold of its document: the first output
/// that holds each record, by its position, and what each written output
/// left out, by its position.
#[derive(Default)]
pub(super) struct Holdings {
    held: BTreeMap<String, usize>,
    outputs: BTreeMap<usize, Output>,
}

/// What the removals that planned one output left out of it.
struct Output {
    /// The records each record named that the output left out.
    needs: BTreeMap<String, BTreeSet<String>>,
    /// The records the output holds in a partial form.
    partial: BTreeSet<String>,
}

/// How an entry of `export:record.unheld` stands to the output it names.
#[derive(Clone, Copy)]
enum Unheld {
    /// The output left the record out.
    Dropped,
    /// The output holds the record in a partial form.
    Partial,
}

impl Holdings {
    /// Adds `document`, the document of the written output at `output`, and
    /// what planning it `released`. A record that the removals marked, or
    /// whose delta they changed, is a partial copy where `document` still
    /// holds it: a seed removed after another removal marked it is gone.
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
        super::loss::record_unheld(
            format,
            "holds these records in no output of the encode set",
            lost,
        )
        .into_iter()
        .chain(super::loss::record_unheld(
            format,
            "holds these records without the records of other outputs they name",
            partial,
        ))
        .collect()
    }

    /// The entry of `record` at the output at `output`, whose removals
    /// `left` states and which left it out or holds it in part: its id,
    /// that output's name, and each record of another output that it needs
    /// there, with that output's name. A record it needs that no output
    /// holds stands for the records that one needs in the same output.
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

/// The id of each record of `ir`, native records included.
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

/// The ids of the geometry, product definitions, and occurrences of `ir`.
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

/// Which output holds a record.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reach {
    /// The output whose definitions a stated owner names.
    Held,
    /// The output of another definition.
    Other,
    /// No definition owns the record.
    Unowned,
}

/// The id of each record of an arena with the definition of its scope.
type ScopedRecords<'a> = Vec<(&'a str, Option<&'a ProductDefinitionId>)>;

/// The id of each record of a design with the definition of its scope, by
/// arena. A container and a feature belong to the scope whose root holds
/// them, at any depth; a sketch to the scope of its owner, and its entities
/// and constraints with it; a spreadsheet to the scope of the feature that
/// is it. A feature that no container holds has no scope.
fn design_records(design: &Design) -> [(&'static str, ScopedRecords<'_>); 17] {
    let Design {
        scopes,
        containers,
        features,
        sketches,
        sketch_entities,
        sketch_constraints,
        spatial_sketches,
        spatial_sketch_entities,
        spatial_sketch_constraints,
        sheet_metal_rules,
        parameters,
        spreadsheets,
        programs,
        configurations,
        arrangements,
        publications,
        evaluations,
        names: _,
    } = design;
    let history = History::new(design);
    let mut placed: BTreeMap<Member, &ProductDefinitionId> = BTreeMap::new();
    for scope in scopes {
        for root in &scope.roots {
            for member in history.members_under(&Member::Container(root.clone())) {
                placed.entry(member).or_insert(&scope.definition);
            }
        }
    }
    let member = |member: Member| placed.get(&member).copied();
    let feature = |id: &FeatureId| member(Member::Feature(id.clone()));
    let planar: BTreeMap<&SketchId, _> = sketches
        .iter()
        .map(|sketch| (&sketch.id, feature(&sketch.owner)))
        .collect();
    let spatial: BTreeMap<&SpatialSketchId, _> = spatial_sketches
        .iter()
        .map(|sketch| (&sketch.id, feature(&sketch.owner)))
        .collect();
    let sheets: BTreeMap<&SpreadsheetId, _> = features
        .iter()
        .filter_map(|stated| match &stated.definition.operation {
            FeatureOperation::Spreadsheet(sheet) => Some((sheet, feature(&stated.id))),
            _ => None,
        })
        .collect();
    let of_planar = |id: &SketchId| planar.get(id).copied().flatten();
    let of_spatial = |id: &SpatialSketchId| spatial.get(id).copied().flatten();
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
                    (id.as_str(), member(Member::Container(id.clone())))
                })
                .collect(),
        ),
        rows!(features, stated => feature(&stated.id)),
        rows!(sketches, sketch => feature(&sketch.owner)),
        rows!(sketch_entities, entity => of_planar(&entity.sketch)),
        rows!(sketch_constraints, constraint => of_planar(&constraint.sketch)),
        rows!(spatial_sketches, sketch => feature(&sketch.owner)),
        rows!(spatial_sketch_entities, entity => of_spatial(&entity.sketch)),
        rows!(spatial_sketch_constraints, constraint => of_spatial(&constraint.sketch)),
        rows!(sheet_metal_rules, rule => Some(&rule.scope)),
        rows!(parameters, parameter => Some(&parameter.scope)),
        rows!(spreadsheets, sheet => sheets.get(&sheet.id).copied().flatten()),
        rows!(programs, program => Some(&program.scope)),
        rows!(configurations, configuration => Some(&configuration.scope)),
        rows!(arrangements, arrangement => Some(&arrangement.scope)),
        rows!(publications, publication => Some(&publication.scope)),
        rows!(evaluations, evaluation => Some(&evaluation.scope)),
    ]
}

/// The records of `ir` that the output of the definitions `held` leaves
/// out: those another definition of `definitions` owns, then those no
/// definition owns. A design record is owned by the definition of its scope
/// ([`design_records`]); a mesh of a definition and a point cloud by their
/// definition; a native record by the `File` definition whose key qualifies
/// its scope, and by the root definition where its scope is unqualified
/// (§2.2). Of the earlier design model, a feature is owned by its product
/// definition, a parameter by its product definition and by its owner
/// feature, and a sketch by each definition that lists it.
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
    let features: BTreeMap<&str, Reach> = model
        .features
        .iter()
        .map(|feature| (feature.id.as_str(), of(feature.product_definition.as_ref())))
        .collect();
    let feature = |id: Option<&str>| {
        id.and_then(|id| features.get(id).copied())
            .unwrap_or(Reach::Unowned)
    };
    let parameters = model.parameters.iter().map(|parameter| {
        let owner = feature(parameter.owner.as_ref().map(FeatureId::as_str));
        let reach = match of(parameter.product_definition.as_ref()) {
            Reach::Other => Reach::Other,
            Reach::Held if owner == Reach::Other => Reach::Other,
            Reach::Held => Reach::Held,
            Reach::Unowned => owner,
        };
        (parameter.id.as_str(), reach)
    });
    let listing: BTreeMap<&str, Reach> = model
        .product_definitions
        .iter()
        .flat_map(|definition| {
            let reach = of(Some(&definition.id));
            definition
                .sketches
                .iter()
                .map(move |sketch| (sketch.as_str(), reach))
        })
        .fold(BTreeMap::new(), |mut listing, (sketch, reach)| {
            let entry = listing.entry(sketch).or_insert(reach);
            if reach == Reach::Held {
                *entry = Reach::Held;
            }
            listing
        });
    let sketches = model.sketches.iter().map(|sketch| {
        let id = sketch.id.as_str();
        (id, listing.get(id).copied().unwrap_or(Reach::Unowned))
    });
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
    let scoped = |id: &str| {
        let scope = id.split(':').nth(1).unwrap_or_default();
        scope
            .split_once('@')
            .map(|(key, _)| of(files.get(key).copied()))
    };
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
    sort(
        "model",
        "features",
        &mut features.iter().map(|(id, reach)| (*id, *reach)),
    );
    sort("model", "parameters", &mut { parameters });
    sort("model", "sketches", &mut { sketches });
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

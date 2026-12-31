// SPDX-License-Identifier: Apache-2.0
//! The document that a writer without configurations writes: its stored
//! values are those of the current state.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, ResourceLimits};
use cadmpeg_core::CodecError;

use super::ListedExportLoss;
use crate::appearance::AppearanceTarget;
use crate::design::selection::{OccurrencePath, StepRef};
use crate::ids::{AppearanceBindingId, BodyId, OccurrenceId, ProductDefinitionId};
use crate::products::{Occurrence, ProductDefinition, Storage};
use crate::queries::{CurrentProducts, Placement, Shows};
use crate::references::InstanceTarget;
use crate::report::export::ExportReport;
use crate::CadIr;

/// A document in its current state, and what each identity made for it stands
/// for in the caller's document.
pub(super) struct CurrentDocument<'ir> {
    pub(super) ir: Cow<'ir, CadIr>,
    origins: BTreeMap<String, String>,
    split: Vec<String>,
    unresolved: Vec<String>,
    elsewhere: Vec<String>,
    left_out: Vec<String>,
}

/// What the identity of a split record adds to that of the caller's record,
/// before a number.
const SPLIT: &str = "-instance";

impl CurrentDocument<'_> {
    /// `message`, which is prose, with the caller's identities in it.
    fn told(&self, message: &str) -> String {
        let mut told = String::with_capacity(message.len());
        let mut rest = message;
        while let Some(at) = rest.find(SPLIT) {
            let digits = (rest[at + SPLIT.len()..].bytes())
                .take_while(u8::is_ascii_digit)
                .count();
            let end = at + SPLIT.len() + digits;
            // An identity can hold a character that also separates two.
            let made = std::iter::once(0)
                .chain(
                    rest[..at]
                        .match_indices([' ', '\'', '"', '(', '/'])
                        .map(|(at, _)| at + 1),
                )
                .rev()
                .find_map(|start| Some((start, self.origins.get(&rest[start..end])?)));
            match made {
                Some((start, origin)) => {
                    told.push_str(&rest[..start]);
                    told.push_str(origin);
                }
                None => told.push_str(&rest[..end]),
            }
            rest = &rest[end..];
        }
        told.push_str(rest);
        told
    }

    /// Names the caller's records in `report`, and adds what the current state
    /// leaves out.
    pub(super) fn restate<E: super::EncoderBackend>(
        &self,
        caller: &CadIr,
        report: &mut ExportReport,
    ) {
        let format = E::NAME;
        for loss in &mut report.losses {
            if let Some(origin) = (loss.entity.as_ref()).and_then(|id| self.origins.get(id)) {
                loss.entity = Some(origin.clone());
            }
            if loss.message.contains(SPLIT) {
                loss.message = self.told(&loss.message);
            }
        }
        let told = [
            (
                ListedExportLoss::ValueUnwritable,
                "writes a definition of its own for each of these instances, whose state differs \
                 from the one its definition stores",
                &self.split,
            ),
            (
                ListedExportLoss::EvaluationMissing,
                "writes the base values of these instances, whose state is not stated",
                &self.unresolved,
            ),
            (
                ListedExportLoss::ValueUnwritable,
                "holds one state, and these definitions are in another",
                &self.elsewhere,
            ),
            (
                ListedExportLoss::ValueUnwritable,
                "leaves out these bodies, which no instance shows in the current state",
                &self.left_out,
            ),
        ];
        for (code, what, ids) in told {
            report
                .losses
                .extend(code.note(format, what, ids.iter().cloned()));
        }
        // What the target does not hold is asked of the caller's document: the
        // one that the writer gets no longer states it.
        for loss in super::unhomed_members::<E>(caller).into_iter().chain(
            super::stale_current_geometry(caller, format)
                .filter(|_| E::EDIT_SUPPORT == super::EditSupport::EvaluatedOnly),
        ) {
            if !report.losses.contains(&loss) {
                report.losses.push(loss);
            }
        }
    }
}

struct Entries {
    kept: HashMap<usize, String>,
    order: Vec<usize>,
}

/// Which entry keeps the identity of its definition: the one that states what
/// the document stores, else the first. Each other takes a tail.
fn entries(ir: &CadIr, products: &CurrentProducts<'_>) -> (Entries, bool) {
    let mut stored: Vec<bool> = Vec::with_capacity(products.definitions.len());
    let mut own = HashMap::<&ProductDefinitionId, usize>::new();
    for (at, entry) in products.definitions.iter().enumerate() {
        let same = entry.bodies == entry.record.bodies
            && (entry.occurrences.iter().map(|held| &held.record.id)).eq(&entry.record.occurrences)
            && entry.occurrences.iter().all(|held| {
                held.prototype == &held.record.prototype
                    && held.visible == held.record.visible
                    && held.placement
                        == (held.record.transform).map_or(Placement::Unstated, Placement::At)
                    && match held.shows {
                        Shows::Definition(child) => stored[child],
                        Shows::Nothing(_) => held.record.suppressed == Some(true),
                        Shows::Unheld | Shows::Cyclic => true,
                    }
            });
        stored.push(same);
        let kept = own.entry(&entry.record.id).or_insert(at);
        if same {
            *kept = at;
        }
    }
    let unchanged = stored.iter().all(|same| *same);
    let mut order: Vec<_> = (ir.model.product_definitions.iter())
        .filter_map(|definition| own.get(&definition.id).copied())
        .collect();
    let bases = order.len();
    order.extend(
        (0..products.definitions.len())
            .filter(|at| own[&products.definitions[*at].record.id] != *at),
    );
    let kept = order
        .iter()
        .enumerate()
        .map(|(position, &at)| match position.checked_sub(bases) {
            None => (at, String::new()),
            Some(split) => (at, format!("{SPLIT}{}", split + 1)),
        })
        .collect();
    (Entries { kept, order }, unchanged)
}

fn listed(path: &[&OccurrenceId]) -> String {
    path.iter()
        .map(|id| id.as_str())
        .collect::<Vec<_>>()
        .join("/")
}

/// The document that the writer `E` writes in place of `ir`; `None` for a
/// writer that keeps the configurations.
pub(super) fn for_writer<E: super::EncoderBackend>(
    ir: &CadIr,
    limits: ResourceLimits,
) -> Result<Option<CurrentDocument<'_>>, CodecError> {
    if E::KEEPS_CONFIGURATIONS {
        return Ok(None);
    }
    let arena = DecodeArena::new();
    let policy = DecodePolicy { limits };
    let session = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    current_document(&session, ir).map(Some)
}

/// `ir` with the values of its current state as its stored values, and
/// nothing left that states them a second time.
///
/// # Errors
///
/// A resource refusal of `ctx`, and a malformed error for an identity that
/// cannot be made.
pub(super) fn current_document<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
) -> Result<CurrentDocument<'ir>, CodecError> {
    let products = ir.current_products();
    let (entries, unchanged) = entries(ir, &products);
    let mut current = CurrentDocument {
        ir: Cow::Borrowed(ir),
        origins: BTreeMap::new(),
        split: Vec::new(),
        unresolved: (products.unresolved.iter())
            .map(|(at, error)| format!("{} ({error})", listed(at)))
            .collect(),
        elsewhere: Vec::new(),
        left_out: Vec::new(),
    };
    // A definition that an absent occurrence places stays, for the writer to
    // tell of the occurrence.
    let stored: HashMap<_, _> = (ir.model.product_definitions.iter())
        .map(|definition| (&definition.id, definition))
        .collect();
    let prototypes: HashMap<_, _> = (ir.model.occurrences.iter())
        .map(|occurrence| (&occurrence.id, &occurrence.prototype))
        .collect();
    let absent = products
        .definitions
        .iter()
        .flat_map(|entry| &entry.occurrences)
        .filter(|held| matches!(held.shows, Shows::Nothing(_)))
        .map(|held| held.prototype);
    let below_absent = cadmpeg_core::graph::reached(absent, |id| {
        (stored.get(id).into_iter())
            .flat_map(|definition| &definition.occurrences)
            .filter_map(|id| prototypes.get(id).copied())
    });
    let shown: HashSet<_> = (products.definitions.iter())
        .map(|entry| &entry.record.id)
        .collect();
    let dropped: Vec<_> = (products.elsewhere.iter())
        .filter(|definition| !below_absent.contains(&definition.id))
        .collect();
    if unchanged && dropped.is_empty() {
        return Ok(current);
    }
    current.elsewhere = dropped.iter().map(|held| held.id.to_string()).collect();
    let mint = |id: &str, tail: &str| format!("{id}{tail}");
    let bad = |id: &str| CodecError::malformed(format!("the identity {id:?} cannot be made"));

    let mut definitions: Vec<ProductDefinition> = Vec::with_capacity(entries.order.len());
    let mut occurrences: Vec<Occurrence> = Vec::new();
    for &at in &entries.order {
        let entry = &products.definitions[at];
        let tail = &entries.kept[&at];
        let mut definition = ProductDefinition {
            bodies: entry.bodies.to_vec(),
            occurrences: Vec::with_capacity(entry.occurrences.len()),
            instance_bodies: Vec::new(),
            representations: None,
            default_representation: None,
            ..entry.record.clone()
        };
        if !tail.is_empty() {
            let id = mint(entry.record.id.as_str(), tail);
            definition.id = ProductDefinitionId::mint(id.clone()).map_err(|_| bad(&id))?;
            definition.storage = Storage::Embedded;
            current
                .origins
                .insert(id, entry.record.id.as_str().to_owned());
            current.split.push(listed(&entry.at));
        }
        for held in &entry.occurrences {
            let id = mint(held.record.id.as_str(), tail);
            let prototype = match held.shows {
                Shows::Definition(child) => {
                    let id = mint(held.prototype.as_str(), &entries.kept[&child]);
                    ProductDefinitionId::mint(id.clone()).map_err(|_| bad(&id))?
                }
                Shows::Nothing(_) | Shows::Unheld | Shows::Cyclic => held.prototype.clone(),
            };
            let suppressed = matches!(held.shows, Shows::Nothing(_)).then_some(true);
            if !tail.is_empty() {
                current
                    .origins
                    .insert(id.clone(), held.record.id.as_str().to_owned());
            }
            let id = OccurrenceId::mint(id.clone()).map_err(|_| bad(&id))?;
            definition.occurrences.push(id.clone());
            occurrences.push(Occurrence {
                id,
                prototype,
                transform: match held.placement {
                    Placement::At(at) => Some(at),
                    Placement::Unstated => None,
                },
                visible: held.visible,
                suppressed,
                representation: None,
                overrides: Vec::new(),
                ..held.record.clone()
            });
        }
        definitions.push(definition);
    }
    let kept_absent = (ir.model.product_definitions.iter())
        .filter(|definition| !shown.contains(&definition.id))
        .filter(|definition| below_absent.contains(&definition.id));
    let records: HashMap<_, _> = (ir.model.occurrences.iter())
        .map(|record| (&record.id, record))
        .collect();
    let mut held: HashSet<OccurrenceId> = occurrences.iter().map(|held| held.id.clone()).collect();
    for definition in kept_absent {
        definitions.push(definition.clone());
        for id in &definition.occurrences {
            let record = records.get(id).copied();
            if let Some(record) = record.filter(|record| held.insert(record.id.clone())) {
                occurrences.push(record.clone());
            }
        }
    }

    // A definition that is split follows those of the caller, which stay in order.
    let places: HashMap<_, _> = (ir.model.product_definitions.iter().enumerate())
        .map(|(place, definition)| (&definition.id, place))
        .collect();
    definitions.sort_by_key(|held| places.get(&held.id).copied().unwrap_or(usize::MAX));

    let kept: HashSet<&BodyId> = definitions.iter().flat_map(|held| &held.bodies).collect();
    let removed: BTreeSet<&str> = (ir.model.product_definitions.iter())
        .flat_map(ProductDefinition::listed_bodies)
        .filter(|body| !kept.contains(body))
        .map(BodyId::as_str)
        .collect();
    current.left_out = removed.iter().map(|&id| id.to_owned()).collect();
    let mut out = if removed.is_empty() {
        ir.clone()
    } else {
        super::without_faces_and_bodies(ctx, ir, &BTreeSet::new(), &removed, &mut None)?
    };
    let gone: BTreeSet<_> = (ir.geometry.bodies.iter())
        .map(|body| &body.id)
        .filter(|id| removed.contains(id.as_str()))
        .collect();
    super::cages::forget_bodies(&mut out, &gone);
    out.model.product_definitions = definitions;
    out.model.occurrences = occurrences;

    // Nothing states a value of an instance a second time.
    for configuration in &mut out.design.configurations {
        configuration.overrides.occurrences.clear();
    }
    for arrangement in &mut out.design.arrangements {
        arrangement.overrides.occurrences.clear();
        arrangement.nested.clear();
    }
    for current in out
        .design
        .scopes
        .iter_mut()
        .flat_map(|scope| &mut scope.current)
    {
        current.poses.clear();
    }
    rename(ir, &products, &entries, &mut out)?;
    out.finalize();
    current.ir = Cow::Owned(out);
    Ok(current)
}

/// Leads each reference to an instance to the records that state it now.
///
/// The prototype does this for the appearances, layers, attributes and PMI.
/// A path in physics, drawings, motion, routes, dimensions, assembly
/// operations, declared measures and cameras stays as it is, and names the
/// first of the split instances or none.
fn rename(
    ir: &CadIr,
    products: &CurrentProducts<'_>,
    entries: &Entries,
    out: &mut CadIr,
) -> Result<(), CodecError> {
    let mut tops = HashMap::<&ProductDefinitionId, Vec<usize>>::new();
    for &at in &entries.order {
        tops.entry(&products.definitions[at].record.id)
            .or_default()
            .push(at);
    }
    let owners: HashMap<_, _> = (ir.model.product_definitions.iter())
        .flat_map(|definition| (definition.occurrences.iter()).map(move |id| (id, &definition.id)))
        .collect();
    // The paths that state `path` now, one for each entry that it can start in.
    let led = |path: &OccurrencePath| -> Vec<OccurrencePath> {
        let Some(owner) = path.first_occurrence_id().and_then(|id| owners.get(id)) else {
            return Vec::new();
        };
        (tops.get(owner).into_iter().flatten())
            .filter_map(|&top| {
                let mut at = Some(top);
                let mut led = path.clone();
                for step in &mut led.0 {
                    let StepRef::Occurrence(id) = &mut step.occurrence else {
                        return None;
                    };
                    let entry = at?;
                    let held = (products.definitions[entry].occurrences.iter())
                        .find(|held| &held.record.id == id)?;
                    *id = OccurrenceId::mint(format!("{id}{}", entries.kept[&entry])).ok()?;
                    at = match held.shows {
                        Shows::Definition(child) => Some(child),
                        Shows::Nothing(_) | Shows::Unheld | Shows::Cyclic => None,
                    };
                }
                Some(led)
            })
            .collect()
    };
    let mut copies = Vec::new();
    for binding in &mut out.model.appearance_bindings {
        let targets: Vec<_> = match (&binding.target.path, &binding.target.entity) {
            (Some(path), _) => led(path)
                .into_iter()
                .map(|path| InstanceTarget {
                    path: Some(path),
                    ..binding.target.clone()
                })
                .collect(),
            (None, AppearanceTarget::Definition(id)) => (tops.get(id).into_iter().flatten())
                .filter_map(|at| {
                    ProductDefinitionId::mint(format!("{id}{}", entries.kept[at])).ok()
                })
                .map(|id| InstanceTarget {
                    entity: AppearanceTarget::Definition(id),
                    ..binding.target.clone()
                })
                .collect(),
            (None, AppearanceTarget::Occurrence(id)) => (owners.get(id).into_iter())
                .flat_map(|owner| tops.get(owner).into_iter().flatten())
                .filter_map(|at| OccurrenceId::mint(format!("{id}{}", entries.kept[at])).ok())
                .map(|id| InstanceTarget {
                    entity: AppearanceTarget::Occurrence(id),
                    ..binding.target.clone()
                })
                .collect(),
            _ => Vec::new(),
        };
        for (number, target) in targets.into_iter().enumerate() {
            if number == 0 {
                binding.target = target;
                continue;
            }
            let mut copy = binding.clone();
            copy.id = AppearanceBindingId::mint(format!("{}-instance{number}", binding.id))
                .map_err(|_| CodecError::malformed("a binding identity cannot be made"))?;
            copy.target = target;
            copies.push(copy);
        }
    }
    out.model.appearance_bindings.extend(copies);
    for layer in &mut out.model.presentation_layers {
        layer.items = std::mem::take(&mut layer.items)
            .into_iter()
            .flat_map(|item| match &item.path {
                None => vec![item],
                Some(path) => {
                    let paths = led(path);
                    if paths.is_empty() {
                        return vec![item];
                    }
                    (paths.into_iter())
                        .map(|path| InstanceTarget {
                            path: Some(path),
                            ..item.clone()
                        })
                        .collect()
                }
            })
            .collect();
    }
    for path in (out.model.attributes.iter_mut())
        .map(|held| &mut held.target.path)
        .chain(
            (out.model.pmi.iter_mut())
                .flat_map(|held| held.targets.iter_mut().map(|held| &mut held.path)),
        )
        .flatten()
    {
        if let Some(first) = led(path).into_iter().next() {
            *path = first;
        }
    }
    Ok(())
}

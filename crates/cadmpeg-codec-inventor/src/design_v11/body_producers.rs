// SPDX-License-Identifier: Apache-2.0
//! Persistent body operands joined to their first stored result.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::options::{Boolean, Targets};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{MemberOrder, Members, PickTarget, Picks, Selection};
use cadmpeg_ir::CadIr;

use crate::feature::result::FeatureResult;

fn boolean(operation: &FeatureOperation) -> Option<&Boolean> {
    match operation {
        FeatureOperation::Extrude(v) => v.output.boolean.as_ref(),
        FeatureOperation::Revolve(v) => v.output.boolean.as_ref(),
        FeatureOperation::Sweep(v) => v.output.boolean.as_ref(),
        FeatureOperation::Loft(v) => v.output.boolean.as_ref(),
        FeatureOperation::HelicalSweep(v) => v.output.boolean.as_ref(),
        FeatureOperation::Thicken(v) => v.boolean.as_ref(),
        _ => None,
    }
}

fn creates_body(operation: &FeatureOperation) -> bool {
    use cadmpeg_ir::design::ops::dressup::OffsetResult;
    use cadmpeg_ir::design::options::{BodyForm, Solidify};
    if matches!(boolean(operation), Some(Boolean::NewBody)) {
        return true;
    }
    let output = match operation {
        FeatureOperation::Extrude(v) => Some(&v.output),
        FeatureOperation::Revolve(v) => Some(&v.output),
        FeatureOperation::Sweep(v) => Some(&v.output),
        FeatureOperation::Loft(v) => Some(&v.output),
        FeatureOperation::HelicalSweep(v) => Some(&v.output),
        _ => None,
    };
    if let Some(output) = output {
        return output.body == Some(BodyForm::Sheet) && output.boolean.is_none();
    }
    match operation {
        FeatureOperation::Offset(v) => matches!(
            &v.result,
            OffsetResult::Copy(output)
                if output.solid == Some(Solidify::Sheet)
                    && matches!(output.boolean, None | Some(Boolean::NewBody))
        ),
        FeatureOperation::Knit(v) => {
            matches!(v.output.solid, None | Some(Solidify::Sheet))
                && matches!(v.output.boolean, None | Some(Boolean::NewBody))
        }
        _ => false,
    }
}

/// Where each feature stands in the design history, and which ones create a body.
struct Timeline<'a> {
    /// The timeline and position of each feature, or none when it is held more than once.
    place: BTreeMap<&'a FeatureId, Option<(usize, usize)>>,
    /// The features that create a new body, and whether each is active: not
    /// suppressed, and before the rollback of its container.
    new_bodies: BTreeMap<&'a FeatureId, bool>,
}

impl<'a> Timeline<'a> {
    fn new(ir: &'a CadIr) -> Result<Self, CodecError> {
        let mut place = BTreeMap::new();
        let mut reached = BTreeSet::new();
        for (container, (members, rollback)) in ir
            .design
            .containers
            .iter()
            .filter_map(|container| match container {
                Container::Ordered {
                    members, rollback, ..
                } => Some((members, rollback.as_ref())),
                _ => None,
            })
            .enumerate()
        {
            for member in super::members_before_rollback(members, rollback)? {
                if let Member::Feature(id) = member {
                    reached.insert(id);
                }
            }
            for (position, member) in members.iter().enumerate() {
                if let Member::Feature(id) = member {
                    place
                        .entry(id)
                        .and_modify(|place| *place = None)
                        .or_insert(Some((container, position)));
                }
            }
        }
        let new_bodies = ir
            .design
            .features
            .iter()
            .filter(|feature| creates_body(&feature.definition.operation))
            .map(|feature| {
                let active = matches!(feature.suppressed, None | Some(Dimension::Literal(false)))
                    && reached.contains(&feature.id);
                (&feature.id, active)
            })
            .collect();
        Ok(Self { place, new_bodies })
    }

    fn position(&self, feature: &FeatureId) -> Option<(usize, usize)> {
        *self.place.get(feature)?
    }

    /// The feature that makes the body `wrapper` names, for a `consumer` after it. `listing` is
    /// every result that lists the wrapper.
    fn producer(&self, listing: &[&FeatureResult], consumer: &FeatureId) -> Option<FeatureId> {
        let (container, end) = self.position(consumer)?;
        let mut earlier = listing
            .iter()
            .filter_map(|result| {
                let (of, position) = self.position(&result.output_of)?;
                (of == container && position < end).then_some((position, *result))
            })
            .collect::<Vec<_>>();
        earlier.sort_by_key(|(position, _)| *position);
        let new_bodies = earlier
            .iter()
            .filter(|(_, result)| self.new_bodies.contains_key(&result.output_of))
            .count();
        let (first, result) = *earlier.first()?;
        let listed_twice = earlier.get(1).is_some_and(|(second, _)| *second == first);
        (new_bodies == 1
            && !listed_twice
            && result.bodies.len() == 1
            && self.new_bodies.get(&result.output_of) == Some(&true))
        .then(|| result.output_of.clone())
    }
}

/// The results that list each body wrapper.
fn listings(results: &[FeatureResult]) -> BTreeMap<&str, Vec<&FeatureResult>> {
    let mut listings: BTreeMap<&str, Vec<&FeatureResult>> = BTreeMap::new();
    for result in results {
        for body in &result.bodies {
            listings.entry(body.as_str()).or_default().push(result);
        }
    }
    listings
}

#[cfg(test)]
fn producer(
    ir: &CadIr,
    results: &[FeatureResult],
    consumer: &FeatureId,
    wrapper: &str,
) -> Option<FeatureId> {
    let timeline = Timeline::new(ir).expect("timeline");
    timeline.producer(listings(results).get(wrapper)?, consumer)
}

pub(crate) fn project(ir: &mut CadIr, results: &[FeatureResult]) -> Result<(), CodecError> {
    let mut claims = BTreeMap::new();
    let timeline = Timeline::new(ir)?;
    for (wrapper, listing) in listings(results) {
        for feature in &ir.design.features {
            if let Some(id) = timeline.producer(&listing, &feature.id) {
                claims.insert((feature.id.clone(), wrapper.to_owned()), id);
            }
        }
    }
    drop(timeline);
    for feature in &mut ir.design.features {
        let id = &feature.id;
        let resolve = |selection: &mut cadmpeg_ir::design::selection::SetSelection| {
            resolve_selection(selection, |wrapper| {
                claims.get(&(id.clone(), wrapper.to_owned())).cloned()
            })
        };
        let operation = &mut feature.definition.operation;
        let output = match operation {
            FeatureOperation::Extrude(v) => Some(&mut v.output),
            FeatureOperation::Revolve(v) => Some(&mut v.output),
            FeatureOperation::Sweep(v) => Some(&mut v.output),
            FeatureOperation::Loft(v) => Some(&mut v.output),
            FeatureOperation::HelicalSweep(v) => Some(&mut v.output),
            _ => None,
        };
        if let Some(output) = output {
            if let Some(Boolean::Apply { targets, .. }) = &mut output.boolean {
                if targets.as_ref().is_none_or(
                    |t| matches!(t, Targets::Selected(s) if matches!(s.picks, Picks::Unread)),
                ) {
                    let lists = results
                        .iter()
                        .filter(|r| &r.output_of == id)
                        .collect::<Vec<_>>();
                    if let [result] = lists.as_slice() {
                        if result
                            .bodies
                            .iter()
                            .all(|w| claims.contains_key(&(id.clone(), w.as_str().to_owned())))
                        {
                            let picks = result
                                .bodies
                                .iter()
                                .map(|w| super::operations::selections::named(w.as_str(), None))
                                .collect::<Result<Vec<_>, _>>()
                                .map_err(CodecError::malformed)?;
                            *targets = Some(Targets::Selected(
                                super::operations::selections::selection(picks)
                                    .map_err(CodecError::malformed)?,
                            ));
                        }
                    }
                }
            }
            resolve_boolean(&mut output.boolean, &resolve)?;
        }
        match operation {
            FeatureOperation::Combine(v) => {
                if let Some(target) = &mut v.target {
                    resolve(target)?;
                }
                resolve_selection(&mut v.tools, |w| {
                    claims.get(&(id.clone(), w.to_owned())).cloned()
                })?;
            }
            FeatureOperation::Split(v) => {
                if let cadmpeg_ir::design::ops::body::SplitMode::ByTools {
                    targets, tools, ..
                } = &mut v.mode
                {
                    if let Some(targets) = targets {
                        resolve(targets)?;
                    }
                    if let cadmpeg_ir::design::ops::body::SplitTool::Geometry { tools, .. } = tools
                    {
                        resolve(tools)?;
                    }
                }
            }
            FeatureOperation::Knit(v) => resolve_selection(&mut v.elements, |w| {
                claims.get(&(id.clone(), w.to_owned())).cloned()
            })?,
            FeatureOperation::TransformBodies(v) => resolve(&mut v.bodies)?,
            FeatureOperation::Shell(v) => {
                if let Some(bodies) = &mut v.bodies {
                    resolve(bodies)?;
                }
            }
            FeatureOperation::Thicken(v) => resolve_boolean(&mut v.boolean, &resolve)?,
            _ => {}
        }
    }
    Ok(())
}

fn resolve_boolean(
    boolean: &mut Option<Boolean>,
    resolve: &impl Fn(&mut cadmpeg_ir::design::selection::SetSelection) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    if let Some(Boolean::Apply {
        targets: Some(Targets::Selected(selection)),
        ..
    }) = boolean
    {
        resolve(selection)?;
    }
    Ok(())
}

fn resolve_selection<O: MemberOrder>(
    selection: &mut Selection<O>,
    producer: impl Fn(&str) -> Option<FeatureId>,
) -> Result<(), CodecError> {
    if matches!(selection.picks, Picks::Unread) {
        if let Some(names) = selection.native.as_ref().filter(|names| names.len() == 1) {
            if let Some(feature) = producer(names[0].as_str()) {
                let mut pick = super::operations::selections::named(names[0].as_str(), None)
                    .map_err(CodecError::malformed)?;
                pick.target = PickTarget::FeatureResult(feature);
                selection.picks =
                    Picks::Named(Members::new(vec![pick]).map_err(CodecError::malformed)?);
            }
        }
    }
    let Picks::Named(members) = &selection.picks else {
        return Ok(());
    };
    let mut picks = members.as_slice().to_vec();
    for pick in &mut picks {
        if !matches!(pick.target, PickTarget::Native { within: None }) {
            continue;
        }
        let Some(native) = &pick.native else { continue };
        let NativeNameValue::Text(wrapper) = &native.value else {
            continue;
        };
        if let Some(feature) = producer(wrapper.as_str()) {
            pick.target = PickTarget::FeatureResult(feature);
        }
    }
    selection.picks = Picks::Named(Members::new(picks).map_err(CodecError::malformed)?);
    Ok(())
}

#[cfg(test)]
mod tests;

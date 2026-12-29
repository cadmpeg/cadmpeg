// SPDX-License-Identifier: Apache-2.0
//! The reading of an extrusion whose limit face is absent from the input state
//! (f3d.md §3.1).

use std::collections::BTreeMap;

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::{Extrude, ExtrudeOrigin};
use cadmpeg_ir::design::selection::{Members, Picked, Picks};
use cadmpeg_ir::document::Design;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Length;

use crate::design_v11::body::Source;
use crate::design_v11::exactness::{Mark, MarkOwner};
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::scope::DesignScopePayload;

pub(crate) struct AbsentLimit {
    extrude: Extrude,
    swapped: bool,
    dropped: Vec<LossNote>,
    added: Vec<LossNote>,
}

impl AbsentLimit {
    pub(in crate::design_v11) fn read(
        first: &Extrude,
        charged: &[LossNote],
        source: &Source<'_>,
    ) -> Option<Self> {
        let DesignScopePayload::Extrude(Some(stored)) = source.scope.payload() else {
            return None;
        };
        let groups = source.read.groups(source.scope);
        if !groups.iter().any(|group| source.names_partly(group)) {
            return None;
        }
        let mut losses = Vec::new();
        let mut again = source.without_absent_limits();
        let operation = super::extrude(stored, &mut again, &mut losses)?;
        let FeatureOperation::Extrude(extrude) = operation else {
            return None;
        };
        if *extrude == *first && losses == charged {
            return None;
        }
        let only = |notes: &[LossNote], others: &[LossNote]| {
            let mut notes = notes.to_vec();
            notes.retain(|note| !others.contains(note));
            notes
        };
        Some(Self {
            swapped: swapped(first, &extrude),
            dropped: only(charged, &losses),
            added: only(&losses, charged),
            extrude: *extrude,
        })
    }

    fn applies(&self, held: &Extrude) -> bool {
        let held = limit_picks(held);
        limit_picks(&self.extrude)
            .iter()
            .filter(|pick| pick.witness.is_some() && pick.native.is_some())
            .any(|pick| {
                held.iter()
                    .any(|held| held.native == pick.native && held.witness.is_none())
            })
    }

    fn state(self, held: &mut Extrude) {
        let read = self.extrude;
        held.direction = read.direction;
        held.draft = read.draft;
        held.output.body = read.output.body;
        match (&mut held.origin, read.origin) {
            (
                Some(ExtrudeOrigin::Faces { offset, .. }),
                Some(ExtrudeOrigin::Faces { offset: read, .. }),
            ) => *offset = read,
            (Some(ExtrudeOrigin::Offset(offset)), Some(ExtrudeOrigin::Offset(read))) => {
                *offset = read;
            }
            _ => {}
        }
        if let (
            Some(Span::Between { start, end }),
            Some(Span::Between {
                start: read_start,
                end: read_end,
            }),
        ) = (&mut held.span, read.span)
        {
            if self.swapped {
                std::mem::swap(start, end);
            }
            for (held, read) in [(start, read_start), (end, read_end)] {
                if let (Limit::ToGeometry { offset, .. }, Limit::ToGeometry { offset: read, .. }) =
                    (&mut **held, *read)
                {
                    *offset = read;
                }
            }
        }
    }
}

pub(crate) fn take(
    design: &mut Design,
    readings: &mut BTreeMap<FeatureId, AbsentLimit>,
    marks: &mut [Mark],
    losses: &mut Vec<LossNote>,
) {
    if readings.is_empty() {
        return;
    }
    for feature in &mut design.features {
        let FeatureOperation::Extrude(held) = &mut feature.definition.operation else {
            continue;
        };
        if !readings
            .get(&feature.id)
            .is_some_and(|reading| reading.applies(held))
        {
            continue;
        }
        let Some(mut reading) = readings.remove(&feature.id) else {
            continue;
        };
        losses.retain(|loss| !reading.dropped.contains(loss));
        losses.append(&mut reading.added);
        if reading.swapped {
            swap_paths(&feature.id, marks, losses);
        }
        reading.state(held);
    }
}

fn swap_paths(feature: &FeatureId, marks: &mut [Mark], losses: &mut [LossNote]) {
    let other = |text: &str, head: &str, tail: &str| {
        let rest = text.strip_prefix(head)?;
        [("start", "end"), ("end", "start")]
            .into_iter()
            .find_map(|(from, to)| {
                let rest = rest.strip_prefix(from)?.strip_prefix(tail)?;
                Some(format!("{head}{to}{tail}{rest}"))
            })
    };
    for mark in marks {
        if !matches!(&mark.owner, MarkOwner::Feature(owner) if owner == feature) {
            continue;
        }
        let field = other(&mark.field, "value.span.value.", ".")
            .or_else(|| other(&mark.field, "value.span.", "."));
        if let Some(field) = field {
            mark.field = field;
        }
    }
    let code = F3dLossCode::FeatureExtrudeLimitFaceUnresolved.kind();
    let head = format!("feature {feature}: its span ");
    for loss in losses
        .iter_mut()
        .filter(|loss| loss.code == code && loss.is_about(feature))
    {
        let swapped_role = loss.fields().and_then(|fields| {
            if fields.iter().any(|f| f.as_ref() == "span start") {
                Some(("span start", "span end"))
            } else if fields.iter().any(|f| f.as_ref() == "span end") {
                Some(("span end", "span start"))
            } else {
                None
            }
        });
        if let Some((from, to)) = swapped_role {
            let next_fields: Vec<String> = loss
                .fields()
                .into_iter()
                .flatten()
                .map(|field| {
                    if field.as_ref() == from {
                        to
                    } else {
                        field.as_ref()
                    }
                    .to_owned()
                })
                .collect();
            if let Some(message) = other(&loss.message, &head, " ") {
                loss.message = message;
            }
            *loss = loss.clone().with_fields(&next_fields);
        }
    }
}

fn swapped(first: &Extrude, second: &Extrude) -> bool {
    let (Some(Span::Between { start: first, .. }), Some(Span::Between { start, end })) =
        (&first.span, &second.span)
    else {
        return false;
    };
    !same_target(first, start) && same_target(first, end)
}

fn same_target(first: &Limit<Length>, second: &Limit<Length>) -> bool {
    match (first, second) {
        (Limit::ToGeometry { target: first, .. }, Limit::ToGeometry { target: second, .. }) => {
            first == second
        }
        _ => first == second,
    }
}

fn limit_picks(extrude: &Extrude) -> Vec<&Picked> {
    let Some(Span::Between { start, end }) = &extrude.span else {
        return Vec::new();
    };
    [start, end]
        .into_iter()
        .filter_map(|limit| match &**limit {
            Limit::ToGeometry { target, .. } => Some(&target.picks),
            _ => None,
        })
        .flat_map(|picks| match picks {
            Picks::Named(members) => vec![members],
            Picks::Rule {
                terms,
                resolved: None,
                ..
            } => terms.iter().map(|term| &term.seeds).collect(),
            _ => Vec::new(),
        })
        .flat_map(Members::as_slice)
        .collect()
}

// SPDX-License-Identifier: Apache-2.0
//! The reading of an extrusion whose limit face is absent from the input state
//! (f3d.md §3.1).

use std::collections::BTreeMap;

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::{Extrude, ExtrudeOrigin};
use cadmpeg_ir::design::selection::{Picked, Picks};
use cadmpeg_ir::document::Design;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Length;

use crate::design_v11::body::Source;
use crate::design_v11::exactness::{Mark, MarkOwner};
use crate::loss::F3dLossCode;
use crate::records::feature::scope::DesignScopePayload;

/// What an extrusion states where the input state lacks its limit face, in
/// place of its first reading.
pub(crate) struct AbsentLimit {
    extrude: Extrude,
    /// Whether the two limits change places.
    swapped: bool,
    /// The losses of the first reading that this one does not charge.
    dropped: Vec<LossNote>,
    /// The losses that this reading alone charges.
    added: Vec<LossNote>,
}

impl AbsentLimit {
    /// The second reading of the extrusion of `source`, whose first reading is
    /// `first` with the losses `charged`. `None` where the two agree or where
    /// each selected face carries every name of its recipe.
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

    /// Whether `held`, the extrusion with resolved picks, has given up the
    /// witness of a limit face.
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

    /// State this reading in `held`, whose picks stay.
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

/// State the second reading of each extrusion of `design` whose limit face has
/// lost its witness, and take that reading from `readings`.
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

/// Name the other limit in each mark and each unresolved limit of `feature`.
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
    for loss in losses.iter_mut().filter(|loss| loss.code == code) {
        if let Some(message) = other(&loss.message, &head, " ") {
            loss.message = message;
        }
    }
}

/// Whether the start of the span of `first` is the end of the span of `second`.
fn swapped(first: &Extrude, second: &Extrude) -> bool {
    let (Some(Span::Between { start: first, .. }), Some(Span::Between { start, end })) =
        (&first.span, &second.span)
    else {
        return false;
    };
    !same_target(first, start) && same_target(first, end)
}

/// Whether two limits have one target, whatever their offsets.
fn same_target(first: &Limit<Length>, second: &Limit<Length>) -> bool {
    match (first, second) {
        (Limit::ToGeometry { target: first, .. }, Limit::ToGeometry { target: second, .. }) => {
            first == second
        }
        _ => first == second,
    }
}

/// The picks that the limits of the span of `extrude` name.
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
        .filter_map(|picks| match picks {
            Picks::Named(members) => Some(members.as_slice()),
            _ => None,
        })
        .flatten()
        .collect()
}

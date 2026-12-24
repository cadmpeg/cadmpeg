// SPDX-License-Identifier: Apache-2.0
//! Threads in the v11 design layer (§6.4).

use std::collections::BTreeSet;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::dressup::{
    Bore, Hole, HoleShape, StandardSize, Thread, ThreadLength, ThreadSpec,
};
use cadmpeg_ir::design::options::{Hand, NativeOption, NativeOptions};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, PositiveLength};

use super::body::{Source, MM_PER_CM};
use super::read::Read;
use crate::ids::native_stream;
use crate::loss::F3dLossCode;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::feature::thread::{DesignThreadConstruction, DesignThreadEnd};

mod helix_hand;

pub(super) fn result_scope<'a>(
    hole: &'a DesignParameterScope,
    scopes: &'a [DesignParameterScope],
) -> Option<&'a DesignParameterScope> {
    use crate::records::feature::scope::DesignFeatureKind;

    if hole.kind() != DesignFeatureKind::Hole {
        return None;
    }
    let stream = native_stream(&hole.id)?;
    let mut threads = scopes.iter().filter(|scope| {
        native_stream(&scope.id) == Some(stream)
            && scope
                .thread_construction()
                .and_then(|stored| stored.hole)
                .is_some_and(|reference| reference.value.get() == hole.record_index)
    });
    let thread = threads.next()?;
    (threads.next().is_none()
        && hole.history_state_id().is_some()
        && thread.previous_history_state_id() == hole.history_state_id()
        && thread.history_state_id().is_some()
        && !hole.output_bodies.is_empty()
        && thread.output_bodies == hole.output_bodies)
        .then_some(thread)
}

/// A thread of the faces of its groups. A thread that names a hole is the
/// hole's (`of_hole`).
pub(super) fn thread(
    stored: &DesignThreadConstruction,
    source: &mut Source<'_>,
) -> Option<FeatureOperation> {
    if stored.hole.is_some() {
        return None;
    }
    start(source.scope, source);
    let face = source.listed(
        stored.face_group_record_indices.iter().copied(),
        "the threaded face",
    );
    let length = length_owner(source.scope, source.read).and_then(|record| {
        source.scalar(record, Quantity::LENGTH, |value| {
            PositiveLength::new(value * MM_PER_CM)
        })
    });
    let length = extent(stored, length, source.scope, source);
    if length.is_none() {
        source.unstated("the length");
    }
    let mut native_options = options(stored);
    if matches!(length, Some(ThreadLength::Blind(_))) {
        let (name, end) = measured_end(stored, source);
        native_options.insert(name, end);
    }
    Some(FeatureOperation::Thread(Box::new(Thread {
        face,
        start: None,
        spec: spec(stored, length, hand(stored, source.read)),
        native_options,
        source_settings: NativeOptions::new(),
    })))
}

/// State on `hole` the one thread of the stream that names it. The bore of a
/// hole without a stored diameter is assumed to be the minor diameter of its
/// thread.
pub(super) fn of_hole(hole: &mut Hole, source: &mut Source<'_>) {
    let threads = source.read.threads(source.scope);
    let [(scope, stored)] = threads else {
        if !threads.is_empty() {
            source.unstated("the thread");
        }
        return;
    };
    start(scope, source);
    let length = length_owner(scope, source.read).and_then(|record| {
        let value = source
            .read
            .scalar_owner(scope, record)?
            .evaluated_value()
            .get()
            * MM_PER_CM;
        let literal = PositiveLength::new(value)?;
        Some(source.listed_in(literal, value, Quantity::LENGTH, scope.record_index, record))
    });
    let length = extent(stored, length, scope, source);
    let thread = spec(stored, length, hand(stored, source.read));
    if let HoleShape::Bore(Bore { diameter, .. }) = &mut hole.shape {
        if diameter.is_none() && thread.minor_diameter.is_some() {
            diameter.clone_from(&thread.minor_diameter);
            source.assume(
                F3dLossCode::HoleThreadMinorDiameterAssumed,
                "the minor diameter of its thread is read as its bore, because its stored HoleDiameter is absent",
            );
        }
    }
    hole.standard = None;
    hole.thread = Some(thread);
    if stored.external {
        hole.native_options.extend(options(stored));
    } else {
        hole.native_options.extend(flank_angle(stored));
    }
}

/// Note a start of the thread of `scope` that the operation does not state.
fn start(scope: &DesignParameterScope, source: &mut Source<'_>) {
    let starts_off = source
        .read
        .local_owner(scope, 0)
        .is_some_and(|owner| owner.evaluated_value().get() > 0.0);
    if starts_off {
        source.unstated("the start of the thread");
    }
}

/// Report each thread that names a hole whose feature does not state it.
pub(super) fn unowned(
    features: &[Feature],
    scopes: &[DesignParameterScope],
    losses: &mut Vec<LossNote>,
) {
    let mut named = scopes
        .iter()
        .filter_map(|scope| {
            let hole = scope.thread_construction()?.hole?;
            Some(((native_stream(&scope.id)?, hole.value.get()), scope))
        })
        .collect::<Vec<_>>();
    if named.is_empty() {
        return;
    }
    let tapped = features
        .iter()
        .filter(|feature| {
            matches!(&feature.definition.operation, FeatureOperation::Hole(hole) if hole.thread.is_some())
        })
        .filter_map(|feature| feature.native_ref.as_ref().map(cadmpeg_ir::ids::Identity::as_str))
        .collect::<BTreeSet<_>>();
    let tapped = scopes
        .iter()
        .filter(|scope| tapped.contains(scope.id.as_str()))
        .filter_map(|scope| Some((native_stream(&scope.id)?, scope.record_index)))
        .collect::<BTreeSet<_>>();
    named.retain(|(hole, _)| !tapped.contains(hole));
    losses.extend(named.into_iter().map(|(_, thread)| {
        F3dLossCode::ThreadHoleNative.note(format!(
            "Thread {} retains its specification natively because its owning Hole has no admitted v11 construction.",
            thread.id
        ))
    }));
}

/// The owner record of the length of the thread of `scope`, its second scalar.
fn length_owner(scope: &DesignParameterScope, read: &Read<'_>) -> Option<u32> {
    Some(read.local_owner(scope, 1)?.record_index())
}

/// The full length where the thread stores that choice, else `length`. A
/// thread of `scope` that names no two owners, and whose reference table lists
/// face-selection groups alone, is assumed to have the full length.
fn extent(
    stored: &DesignThreadConstruction,
    length: Option<Dimension<PositiveLength>>,
    scope: &DesignParameterScope,
    source: &mut Source<'_>,
) -> Option<ThreadLength> {
    if stored.full_length {
        return Some(ThreadLength::Full);
    }
    if let Some(length) = length {
        return Some(ThreadLength::Blind(length));
    }
    (stored.owners.is_none() && stored.table_lists_groups_alone(scope)).then(|| {
        source.assume(
            F3dLossCode::ThreadFullLengthAssumed,
            "its thread stores full-length flag 0 and its scope reference table lists face-selection groups alone; it is read as a thread along the full face length (DR-142)",
        );
        ThreadLength::Full
    })
}

/// The end of its face that a thread of a stored length is measured from.
fn measured_end(
    stored: &DesignThreadConstruction,
    source: &mut Source<'_>,
) -> (CodecName, NativeOption) {
    let text = match stored.end {
        DesignThreadEnd::High => cadmpeg_core::nonblank_literal!("high"),
        DesignThreadEnd::Low => cadmpeg_core::nonblank_literal!("low"),
    };
    if stored.layout_assumed {
        source.assume(
            F3dLossCode::ThreadEndAssumed,
            format_args!(
                "its length is read as measured from the {} end of its face, which its second marker byte states in type version 5 (DR-142)",
                text.as_str()
            ),
        );
    }
    (
        cadmpeg_ir::codec_name!("f3d:thread_end"),
        NativeOption::Text(Dimension::Literal(text)),
    )
}

fn options(stored: &DesignThreadConstruction) -> NativeOptions {
    let mut options = flank_angle(stored);
    options.insert(
        cadmpeg_ir::codec_name!("f3d:external"),
        NativeOption::Bool(Dimension::Literal(stored.external)),
    );
    options
}

/// The stored angle between the flanks, in radians.
fn flank_angle(stored: &DesignThreadConstruction) -> NativeOptions {
    Angle::new(stored.angle.degrees().to_radians())
        .into_iter()
        .map(|angle| {
            (
                cadmpeg_ir::codec_name!("f3d:flank_angle"),
                NativeOption::Angle(Dimension::Literal(angle)),
            )
        })
        .collect()
}

fn hand(stored: &DesignThreadConstruction, read: &Read<'_>) -> Hand {
    helix_hand::stated(stored, || helix_hand::paths(read.procedural_surfaces()))
}

fn spec(stored: &DesignThreadConstruction, length: Option<ThreadLength>, hand: Hand) -> ThreadSpec {
    let millimetres = |value| PositiveLength::new(value * MM_PER_CM).map(Dimension::Literal);
    ThreadSpec {
        standard: Some(StandardSize {
            standard: stored.profile.clone(),
            kind: None,
            size: Some(Dimension::Literal(stored.designation.clone())),
            class: Some(stored.class.clone()),
        }),
        major_diameter: millimetres(stored.diameters.major()),
        minor_diameter: millimetres(stored.diameters.minor()),
        pitch_diameter: millimetres(stored.diameters.pitch()),
        pitch: millimetres(stored.pitch.get()),
        hand: Some(hand),
        length,
        modeled: Some(Dimension::Literal(stored.modeled)),
    }
}

#[cfg(test)]
mod tests;

// SPDX-License-Identifier: Apache-2.0
//! Threads in the v11 design layer (§6.4).

use std::collections::{BTreeMap, BTreeSet, HashMap};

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
use crate::records::topology::extrude_selection::DesignOperandRole;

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
                .and_then(|stored| stored.form.hole_reference())
                .is_some_and(|reference| reference.value.get() == hole.record_index)
    });
    let thread = threads.next()?;
    (threads.next().is_none() && continues(hole, thread)).then_some(thread)
}

/// Whether the state after `thread` follows the state after `hole` on the same
/// result bodies.
fn continues(hole: &DesignParameterScope, thread: &DesignParameterScope) -> bool {
    hole.history_state_id().is_some()
        && thread.previous_history_state_id() == hole.history_state_id()
        && thread.history_state_id().is_some()
        && !hole.output_bodies.is_empty()
        && thread.output_bodies == hole.output_bodies
}

/// A thread of the faces of its groups. A thread that names a hole is the
/// hole's (`of_hole`).
pub(super) fn thread(
    stored: &DesignThreadConstruction,
    source: &mut Source<'_>,
) -> Option<FeatureOperation> {
    if stored.form.hole_reference().is_some() {
        return None;
    }
    detail(stored, source.scope, source);
    let face = source.listed(
        stored.face_group_record_indices.iter().copied(),
        "the threaded face",
    );
    let length = length_owner(source.scope, source.read).and_then(|record| {
        source.scalar(record, Quantity::LENGTH, |value| {
            PositiveLength::new(value * MM_PER_CM)
        })
    });
    let length = extent(stored, source.scope, source.read, length);
    if length.is_none() {
        source.unstated("the length");
    }
    let mut native_options = options(stored);
    if matches!(length, Some(ThreadLength::Blind(_))) {
        native_options.extend(measured_end(stored, source));
    }
    Some(FeatureOperation::Thread(Box::new(Thread {
        face,
        start: None,
        spec: spec_with_geometric_hand(stored, length, source.read),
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
    detail(stored, scope, source);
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
    let length = extent(stored, scope, source.read, length);
    if length.is_none() {
        source.unstated("the length of the thread");
    }
    let thread = spec_with_geometric_hand(stored, length, source.read);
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
    if stored.external() == Some(false) {
        hole.native_options.extend(flank_angle(stored));
    } else {
        hole.native_options.extend(options(stored));
    }
}

/// Note what the operation does not state of the thread of `scope`.
fn detail(
    stored: &DesignThreadConstruction,
    scope: &DesignParameterScope,
    source: &mut Source<'_>,
) {
    let starts_off = source
        .read
        .local_owner(scope, 0)
        .is_some_and(|owner| owner.evaluated_value().get() > 0.0);
    if starts_off {
        source.unstated("the start of the thread");
    }
    let hand = stored
        .extended
        .as_ref()
        .and_then(|extended| extended.right_handed);
    let mut unread = Vec::new();
    if stored.external().is_none() {
        unread.push("its side");
    }
    if hand.is_none() {
        unread.push("its hand");
    }
    if unread.is_empty() {
        return;
    }
    let text = format!(
        "its thread {} does not state {}; the thread specification leaves it unread",
        scope.id,
        unread.join(" or "),
    );
    source.assume(F3dLossCode::ThreadDetailNative, text);
}

/// A Design stream and the record index of a hole scope in it.
type HoleKey<'a> = (&'a str, u32);

/// The scopes of the threads that name a hole, each with that hole: first those
/// whose hole feature states its thread, then the others.
fn named_by_hole<'a>(
    features: &[Feature],
    scopes: &'a [DesignParameterScope],
) -> [Vec<(HoleKey<'a>, &'a DesignParameterScope)>; 2] {
    let named = scopes
        .iter()
        .filter_map(|scope| {
            let hole = scope.thread_construction()?.form.hole_reference()?;
            Some(((native_stream(&scope.id)?, hole.value.get()), scope))
        })
        .collect::<Vec<_>>();
    if named.is_empty() {
        return [Vec::new(), Vec::new()];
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
    let (stated, unstated) = named
        .into_iter()
        .partition(|(hole, _)| tapped.contains(hole));
    [stated, unstated]
}

/// The ASM histories of the parameter scopes, by scope id: those of the root
/// document and those of the archive members. A projection that walks no states
/// has neither.
pub(super) type ScopeHistories<'a> = [Option<&'a HashMap<String, String>>; 2];

/// The ids of the thread scopes whose hole feature states their thread, each
/// with whether that feature also states their suppression state and result.
/// The result of the hole is that of its one thread in the same history of
/// `histories`; a suppressed pair has none. A stream with a thread scope without
/// a construction gives `false`, because that scope can name the hole too.
pub(super) fn stated_by_hole<'a>(
    features: &[Feature],
    stored: &[crate::design::features::Feature<'_>],
    scopes: &'a [DesignParameterScope],
    histories: ScopeHistories<'_>,
) -> BTreeMap<&'a str, bool> {
    let [stated, _] = named_by_hole(features, scopes);
    if stated.is_empty() {
        return BTreeMap::new();
    }
    let suppressed = stored
        .iter()
        .filter_map(|entry| {
            let key = (native_stream(&entry.scope.id)?, entry.scope.record_index);
            Some((key, entry.suppressed))
        })
        .collect::<BTreeMap<_, _>>();
    let unread = scopes
        .iter()
        .filter(|scope| {
            scope.kind() == crate::records::feature::scope::DesignFeatureKind::Thread
                && scope.thread_construction().is_none()
        })
        .filter_map(|scope| native_stream(&scope.id))
        .collect::<BTreeSet<_>>();
    let holes = scopes
        .iter()
        .filter_map(|scope| Some(((native_stream(&scope.id)?, scope.record_index), scope)))
        .collect::<BTreeMap<_, _>>();
    let mut threads = BTreeMap::<HoleKey<'_>, usize>::new();
    for (hole, _) in &stated {
        *threads.entry(*hole).or_default() += 1;
    }
    let history = |scope: &DesignParameterScope| {
        histories
            .into_iter()
            .flatten()
            .find_map(|all| all.get(&scope.id))
    };
    let walked = histories.into_iter().any(|all| all.is_some());
    let same_history = |hole: &DesignParameterScope, thread: &DesignParameterScope| {
        !walked || (history(hole).is_some() && history(hole) == history(thread))
    };
    let no_state = |scope: &DesignParameterScope| {
        scope.history_state_id().is_none() && scope.previous_history_state_id().is_none()
    };
    stated
        .into_iter()
        .map(|((stream, hole), thread)| {
            let alone = threads.get(&(stream, hole)) == Some(&1);
            let own = suppressed.get(&(stream, thread.record_index));
            let same_result =
                holes
                    .get(&(stream, hole))
                    .zip(own)
                    .is_some_and(|(scope, suppressed)| {
                        if *suppressed {
                            no_state(scope) && no_state(thread)
                        } else {
                            alone && continues(scope, thread) && same_history(scope, thread)
                        }
                    });
            let whole =
                same_result && own == suppressed.get(&(stream, hole)) && !unread.contains(stream);
            (thread.id.as_str(), whole)
        })
        .collect()
}

/// Report each thread that names a hole whose feature does not state it.
pub(super) fn unowned(
    features: &[Feature],
    scopes: &[DesignParameterScope],
    losses: &mut Vec<LossNote>,
) {
    let [_, unstated] = named_by_hole(features, scopes);
    losses.extend(unstated.into_iter().map(|(_, thread)| {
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

/// The length of the thread of `scope`: the stored choice of the full length,
/// else `length`, else the full length of a thread whose references are its
/// face groups alone.
fn extent(
    stored: &DesignThreadConstruction,
    scope: &DesignParameterScope,
    read: &Read<'_>,
    length: Option<Dimension<PositiveLength>>,
) -> Option<ThreadLength> {
    if stored.full_length == Some(true) {
        return Some(ThreadLength::Full);
    }
    let faces = || {
        let groups = read.groups(scope);
        stored
            .face_group_record_indices
            .iter()
            .map(|record| {
                let group = groups.iter().find(|group| {
                    group.record_index == *record && group.role() == DesignOperandRole::ROLE_0X10
                })?;
                match group.members() {
                    [member] => Some([*record, member.value]),
                    _ => None,
                }
            })
            .collect::<Option<Vec<_>>>()
            .is_some_and(|pairs| {
                pairs
                    .iter()
                    .flatten()
                    .eq(scope.reference_members().values())
            })
    };
    match length {
        Some(length) => Some(ThreadLength::Blind(length)),
        None => faces().then_some(ThreadLength::Full),
    }
}

/// The end of its face that a thread of a stored length is measured from.
fn measured_end(
    stored: &DesignThreadConstruction,
    source: &mut Source<'_>,
) -> Option<(CodecName, NativeOption)> {
    let Some(end) = stored.end() else {
        source.unstated("the end that the thread is measured from");
        return None;
    };
    let text = match end {
        DesignThreadEnd::High => cadmpeg_core::nonblank_literal!("high"),
        DesignThreadEnd::Low => cadmpeg_core::nonblank_literal!("low"),
    };
    if stored.extended.is_none() {
        source.assume(
            F3dLossCode::ThreadEndAssumed,
            format_args!(
                "its length is read as measured from the {} end of its face, which the second byte of its construction marker states in the extended form (DR-142)",
                text.as_str()
            ),
        );
    }
    Some((
        cadmpeg_ir::codec_name!("f3d:thread_end"),
        NativeOption::Text(Dimension::Literal(text)),
    ))
}

fn options(stored: &DesignThreadConstruction) -> NativeOptions {
    let mut options = flank_angle(stored);
    options.extend(stored.external().into_iter().map(|external| {
        (
            cadmpeg_ir::codec_name!("f3d:external"),
            NativeOption::Bool(Dimension::Literal(external)),
        )
    }));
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

fn spec(stored: &DesignThreadConstruction, length: Option<ThreadLength>) -> ThreadSpec {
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
        hand: stored
            .extended
            .as_ref()
            .and_then(|extended| extended.right_handed)
            .map(|right| if right { Hand::Right } else { Hand::Left }),
        length,
        modeled: Some(Dimension::Literal(stored.modeled)),
    }
}

/// The thread specification, with the hand of the helical faces of the final
/// model when the stored construction does not state it.
fn spec_with_geometric_hand(
    stored: &DesignThreadConstruction,
    length: Option<ThreadLength>,
    read: &Read<'_>,
) -> ThreadSpec {
    let mut projected = spec(stored, length);
    if projected.hand.is_none() {
        let helices = helix_hand::paths(read.procedural_surfaces());
        projected.hand = helix_hand::hand(&helices, stored);
    }
    projected
}

#[cfg(test)]
mod tests;

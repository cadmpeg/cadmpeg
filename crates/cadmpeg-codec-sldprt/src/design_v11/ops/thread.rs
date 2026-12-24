// SPDX-License-Identifier: Apache-2.0
//! Threads that the body holds as helical geometry (`moSweepThread_c`).

use std::f64::consts::{PI, TAU};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::dressup::{StandardSize, Thread, ThreadLength, ThreadSpec};
use cadmpeg_ir::design::options::{Hand, NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::SetSelection;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};

use super::super::read::selections::Stored;
use super::hole::UNREAD_THREAD;
use super::sizes::{ANGLE, LENGTH};
use super::Reader;
use crate::carchive::reader::{WalkedThread, WalkedThreadEnd};

/// The major diameter, the pitch and the length of a modeled thread.
const DIAMETER: &str = "D6";
const PITCH: &str = "D7";
const LENGTH_NAME: &str = "D4";
/// The start angle and the turn of the profile about its point, which no
/// neutral operand holds.
const ANGLES: [&str; 2] = ["D1", "D8"];
/// The offset of the start, which no neutral operand holds.
const START_OFFSET: &str = "D2";

pub(super) fn modeled_thread(mut reader: Reader<'_>) -> FeatureOperation {
    let context = reader.context;
    let walked = context.read.thread(reader.record);
    let face = walked
        .and_then(|walked| reader.listed_face(walked.face.as_deref()?))
        .unwrap_or_else(|| reader.unread_picks("the face of a modeled thread"));
    let start = walked
        .and_then(|walked| reader.listed_edge(walked.start.as_deref()?))
        .unwrap_or_else(|| reader.unread_picks("the start edge of a modeled thread"));
    let standard = walked.and_then(standard);
    if standard.is_none() {
        reader.unread("the profile of a modeled thread");
    }
    let pitch = reader.named_size(PITCH, &LENGTH, PositiveLength::new);
    if pitch.is_none() {
        reader.unread("the pitch of a modeled thread");
    }
    let length = walked.and_then(|walked| thread_length(&mut reader, walked));
    if length.is_none() {
        reader.unread("the length of a modeled thread");
    }
    let hand = walked.and_then(|walked| solid_hand(&reader, walked));
    match hand {
        Some(_) => reader.inferred("definition.operation.value.spec.hand"),
        None => reader.unread("the hand of a modeled thread"),
    }
    let major_diameter = reader.named_size(DIAMETER, &LENGTH, PositiveLength::new);
    let mut native_options = NativeOptions::new();
    for name in ANGLES {
        native_options.extend(reader.kept(name, &ANGLE, Angle::new, NativeOption::Angle));
    }
    native_options.extend(reader.kept(START_OFFSET, &LENGTH, Length::new, NativeOption::Length));
    FeatureOperation::Thread(Box::new(Thread {
        face,
        start: Some(start),
        spec: ThreadSpec {
            standard,
            major_diameter,
            pitch,
            hand,
            length,
            modeled: Some(Dimension::Literal(true)),
            ..UNREAD_THREAD
        },
        native_options,
        source_settings: NativeOptions::new(),
    }))
}

/// The profile library file and the size designation that the record states.
fn standard(walked: &WalkedThread) -> Option<StandardSize> {
    let file = walked.profile.rsplit(['\\', '/']).next()?;
    let name = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    Some(StandardSize {
        standard: NonBlankString::new(name.to_owned())?,
        kind: None,
        size: NonBlankString::new(walked.size.clone()).map(Dimension::Literal),
        class: None,
    })
}

/// The stated length, or the face or the edge that the thread ends at.
fn thread_length(reader: &mut Reader<'_>, walked: &WalkedThread) -> Option<ThreadLength> {
    match &walked.end {
        WalkedThreadEnd::Stated => reader
            .named_size(LENGTH_NAME, &LENGTH, PositiveLength::new)
            .map(ThreadLength::Blind),
        WalkedThreadEnd::Face(list) => Some(ThreadLength::ToElement {
            element: reader.listed_face(list.as_deref()?)?,
            offset: None,
        }),
        WalkedThreadEnd::Edge(lists) => Some(ThreadLength::ToElement {
            element: reader.listed_edge(lists.as_deref()?)?,
            offset: None,
        }),
    }
}

/// The hand that every helical face of the solid that the thread made has
/// about the axis of the thread.
fn solid_hand(reader: &Reader<'_>, walked: &WalkedThread) -> Option<Hand> {
    let source = reader.record.source_value()?;
    let context = reader.context;
    let (point, along) = (&walked.axis[..3], &walked.axis[3..]);
    let axis = (
        Point3::new(point[0] * 1000.0, point[1] * 1000.0, point[2] * 1000.0),
        Vector3::new(along[0], along[1], along[2]),
    );
    let mut hands = context
        .names
        .identities()
        .iter()
        .filter(|identity| identity.values.get(1) == Some(&source))
        .filter_map(|identity| {
            let face = context
                .faces
                .iter()
                .find(|face| face.id == identity.target)?;
            let surface = context.surfaces.iter().find(|row| row.id == face.surface)?;
            match surface.geometry.solved()? {
                SolvedSurfaceGeometry::Nurbs(nurbs) => surface_hand(nurbs, axis),
                _ => None,
            }
        });
    let hand = hands.next()?;
    hands.all(|other| other == hand).then_some(hand)
}

/// The hand of the helix along which the poles of `surface` run about `axis`,
/// where they turn about it at least once.
fn surface_hand(surface: &NurbsSurface, axis: (Point3, Vector3)) -> Option<Hand> {
    let (u, v) = (surface.u_count(), surface.v_count());
    let poles = if v >= u {
        (0..v)
            .filter_map(|v| surface.pole(0, v))
            .collect::<Vec<_>>()
    } else {
        (0..u).filter_map(|u| surface.pole(u, 0)).collect()
    };
    let poles = poles.iter().map(|pole| pole.get()).collect::<Vec<_>>();
    helix_hand(&poles, axis)
}

/// The hand of the polyline `points` about the axis from `origin` along the
/// unit vector `along`: the sense in which it turns as it advances. `None`
/// where it turns less than once.
fn helix_hand(points: &[Point3], (origin, along): (Point3, Vector3)) -> Option<Hand> {
    let radial = |point: &Point3| {
        let from = Vector3::new(point.x - origin.x, point.y - origin.y, point.z - origin.z);
        let height = from.dot(along);
        let radial = Vector3::new(
            from.x - along.x * height,
            from.y - along.y * height,
            from.z - along.z * height,
        );
        (radial, height)
    };
    let mut turn = 0.0;
    for pair in points.windows(2) {
        let [first, second] = pair else { continue };
        let ((from, _), (to, _)) = (radial(first), radial(second));
        let step = along.dot(from.cross(to)).atan2(from.dot(to));
        // Neighbours half a turn apart tell no sense.
        if step.abs() >= PI * 0.99 {
            return None;
        }
        turn += step;
    }
    let advance = radial(points.last()?).1 - radial(points.first()?).1;
    if turn.abs() < TAU || advance == 0.0 {
        return None;
    }
    Some(if (turn > 0.0) == (advance > 0.0) {
        Hand::Right
    } else {
        Hand::Left
    })
}

impl Reader<'_> {
    /// The face of the `FACE_ID_2001` list `list`, by its name.
    fn listed_face(&mut self, list: &[u32]) -> Option<SetSelection> {
        let hops = [list.to_vec()];
        let picks = super::picks::named(std::iter::once(self.named_face(&hops[0])))?;
        Some(self.selection(picks))
    }

    /// The edge of the faces `lists`, by their names.
    fn listed_edge(&mut self, lists: &[Vec<u32>]) -> Option<SetSelection> {
        let edge = Stored {
            hops: lists,
            path: String::new(),
            owner: None,
            producers: &[],
        };
        let picks = super::picks::named(std::iter::once(self.bounded(&edge)))?;
        Some(self.selection(picks))
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::design::options::Hand;
    use cadmpeg_ir::math::{Point3, Vector3};

    use super::helix_hand;

    /// Sixteen points a turn of a helix about the z axis that rises by `rise` a turn.
    fn helix(turns: f64, rise: f64) -> Vec<Point3> {
        (0_u8..=100)
            .map(|step| f64::from(step) / 16.0)
            .take_while(|turn| *turn <= turns)
            .map(|turn| {
                let angle = turn * std::f64::consts::TAU;
                Point3::new(4.0 * angle.cos(), 4.0 * angle.sin(), rise * turn)
            })
            .collect()
    }

    #[test]
    fn the_sense_of_the_turn_along_the_axis_is_the_hand() {
        let up = (Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0));
        let down = (Point3::new(0.0, 0.0, 9.0), Vector3::new(0.0, 0.0, -1.0));
        for axis in [up, down] {
            assert_eq!(helix_hand(&helix(3.0, 1.0), axis), Some(Hand::Right));
            assert_eq!(helix_hand(&helix(3.0, -1.0), axis), Some(Hand::Left));
        }
    }

    #[test]
    fn a_curve_that_turns_less_than_once_or_does_not_advance_has_no_hand() {
        let up = (Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0));
        assert_eq!(helix_hand(&helix(0.5, 1.0), up), None);
        assert_eq!(helix_hand(&helix(3.0, 0.0), up), None);
        assert_eq!(helix_hand(&[], up), None);
    }
}

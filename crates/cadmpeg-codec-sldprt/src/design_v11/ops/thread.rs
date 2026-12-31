// SPDX-License-Identifier: Apache-2.0
//! Threads that the body holds as helical geometry (`moSweepThread_c`).

use std::f64::consts::{PI, TAU};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::dressup::{
    StandardSize, Thread, ThreadLength, ThreadSpec, UnplacedSize,
};
use cadmpeg_ir::design::options::{Hand, NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::SetSelection;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};

use super::super::read::selections::Stored;
use super::hole::UNREAD_THREAD;
use super::sizes::{ANGLE, LENGTH};
use super::Reader;
use crate::carchive::reader::{WalkedThread, WalkedThreadEnd, WalkedThreadMethod};
use crate::resolved_features::helix::{axial_sweep, pole_lines};
use crate::resolved_features::profiles::ExactProfiles;
use crate::sole::unanimous;
use crate::stored::{millimetres, NATIVE_TO_IR};

const DIAMETER: &str = "D6";
const PITCH: &str = "D7";
const LENGTH_NAME: &str = "D4";
const ANGLES: [&str; 2] = ["D1", "D8"];
const START_OFFSET: &str = "D2";

pub(super) fn modeled_thread(mut reader: Reader<'_>) -> FeatureOperation {
    let context = reader.context;
    let walked = context.read.named(reader.record, ExactProfiles::thread);
    let face = walked
        .and_then(|walked| reader.listed_face(walked.face.as_deref()?))
        .unwrap_or_else(|| reader.unread_picks("the face of a modeled thread"));
    let start = walked
        .and_then(|walked| reader.listed_edge(walked.start.as_deref()?))
        .unwrap_or_else(|| reader.unread_picks("the start edge of a modeled thread"));
    let (standard, [_, unplaced_size, _]) = walked.map_or_else(Default::default, standard);
    if standard.is_none() {
        reader.unread("the profile of a modeled thread");
    }
    let pitch = reader
        .named_size(PITCH, &LENGTH, PositiveLength::new)
        .or_else(|| {
            let value = walked?.pitch?;
            PositiveLength::new(value * NATIVE_TO_IR).map(Dimension::Literal)
        });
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
    if let Some(size) = unplaced_size {
        native_options.insert(
            cadmpeg_ir::codec_name!("sldprt:thread_size"),
            NativeOption::Text(Dimension::Literal(size)),
        );
    }
    match walked.and_then(|walked| walked.method) {
        Some(method) => {
            native_options.insert(
                cadmpeg_ir::codec_name!("sldprt:thread_method"),
                NativeOption::text(match method {
                    WalkedThreadMethod::Cut => "cut",
                    WalkedThreadMethod::Add => "add",
                }),
            );
        }
        None => reader.unread("the method of a modeled thread"),
    }
    FeatureOperation::Thread(Box::new(Thread {
        start: Some(start),
        native_options,
        ..Thread::new(
            face,
            ThreadSpec {
                standard,
                major_diameter,
                pitch,
                hand,
                length,
                modeled: Some(Dimension::Literal(true)),
                ..UNREAD_THREAD
            },
        )
    }))
}

fn standard(walked: &WalkedThread) -> (Option<StandardSize>, UnplacedSize) {
    let file = walked
        .profile
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or_default();
    let name = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    StandardSize::of_parts(
        NonBlankString::new(name.to_owned()),
        None,
        NonBlankString::new(walked.size.clone()),
        None,
    )
}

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

fn solid_hand(reader: &Reader<'_>, walked: &WalkedThread) -> Option<Hand> {
    let source = reader.record.source_value()?;
    let (point, along) = (&walked.axis[..3], &walked.axis[3..]);
    let axis = (
        millimetres([point[0], point[1], point[2]])?.get(),
        Vector3::new(along[0], along[1], along[2]),
    );
    unanimous(
        reader
            .context
            .nurbs_of(source)
            .filter_map(|nurbs| surface_hand(nurbs, axis)),
    )
}

fn surface_hand(surface: &NurbsSurface, axis: (Point3, Vector3)) -> Option<Hand> {
    let hand = |along_v| {
        let lines = pole_lines(surface, along_v)?;
        unanimous(lines.iter().filter_map(|line| helix_hand(line, axis)))
    };
    match (hand(true), hand(false)) {
        (Some(hand), None) | (None, Some(hand)) => Some(hand),
        _ => None,
    }
}

fn helix_hand(points: &[Point3], (origin, along): (Point3, Vector3)) -> Option<Hand> {
    let axis = UnitVector3::normalized(along)?;
    let (turn, advance) = axial_sweep(points, origin, axis, PI * 0.99)?;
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
    fn listed_face(&mut self, list: &[u32]) -> Option<SetSelection> {
        let hops = [list.to_vec()];
        let picks = super::picks::named(std::iter::once(self.named_face(&hops[0])))?;
        Some(self.selection(picks))
    }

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
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use cadmpeg_ir::math::{Point3, Vector3};

    use super::{helix_hand, surface_hand};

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

    fn degree_one_axis(count: usize) -> NurbsSurfaceAxis {
        let last = cadmpeg_core::convert::f64_from_index(count - 1).expect("small index");
        let inner =
            (0..count).map(|k| cadmpeg_core::convert::f64_from_index(k).expect("small index"));
        let knots: Vec<f64> = std::iter::once(0.0).chain(inner).chain([last]).collect();
        NurbsSurfaceAxis::new(1, knots, false)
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
    fn helix_hand_normalizes_non_unit_axis_and_rejects_zero_axis() {
        let scaled_up = (Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 2.0));
        let scaled_down = (Point3::new(0.0, 0.0, 9.0), Vector3::new(0.0, 0.0, -2.0));
        for axis in [scaled_up, scaled_down] {
            assert_eq!(helix_hand(&helix(3.0, 1.0), axis), Some(Hand::Right));
            assert_eq!(helix_hand(&helix(3.0, -1.0), axis), Some(Hand::Left));
        }
        let zero = (Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 0.0));
        assert_eq!(helix_hand(&helix(3.0, 1.0), zero), None);
    }

    #[test]
    fn surface_hand_handles_more_profile_poles_and_on_axis_border() {
        let axis = (Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0));
        // Short-turn helix: 10 poles along 1.5 turns, 14 poles across the profile.
        let helix_steps = 10_usize;
        let profile_steps = 14_usize;
        let make_row = |radius: f64, z_offset: f64| -> Vec<Point3> {
            (0..helix_steps)
                .map(|step| {
                    let turn = 1.5 * f64::from(u32::try_from(step).unwrap())
                        / f64::from(u32::try_from(helix_steps - 1).unwrap());
                    let angle = turn * std::f64::consts::TAU;
                    Point3::new(
                        radius * angle.cos(),
                        radius * angle.sin(),
                        2.0 * turn + z_offset,
                    )
                })
                .collect()
        };
        // Case 1: more profile poles than axial poles (both u-along and v-along).
        let rows: Vec<Vec<Point3>> = (0..profile_steps)
            .map(|p| make_row(4.0 + f64::from(u32::try_from(p).unwrap()) * 0.1, 0.0))
            .collect();
        let surf_v = NurbsSurface::from_lanes(
            degree_one_axis(profile_steps),
            degree_one_axis(helix_steps),
            NurbsSurfaceLanes::new(rows.clone(), None),
            false,
        )
        .unwrap();
        assert_eq!(surface_hand(&surf_v, axis), Some(Hand::Right));

        let cols: Vec<Vec<Point3>> = (0..helix_steps)
            .map(|h| (0..profile_steps).map(|p| rows[p][h]).collect())
            .collect();
        let surf_u = NurbsSurface::from_lanes(
            degree_one_axis(helix_steps),
            degree_one_axis(profile_steps),
            NurbsSurfaceLanes::new(cols, None),
            false,
        )
        .unwrap();
        assert_eq!(surface_hand(&surf_u, axis), Some(Hand::Right));

        // Case 2: boundary-0 pole row lies on the axis (radius 0), while interior rows are helical.
        let axis_border_rows: Vec<Vec<Point3>> = (0..4_usize)
            .map(|p| {
                let r = if p == 0 {
                    0.0
                } else {
                    3.0 + f64::from(u32::try_from(p).unwrap())
                };
                make_row(r, 0.0)
            })
            .collect();
        let surf_border = NurbsSurface::from_lanes(
            degree_one_axis(4),
            degree_one_axis(helix_steps),
            NurbsSurfaceLanes::new(axis_border_rows, None),
            false,
        )
        .unwrap();
        assert_eq!(surface_hand(&surf_border, axis), Some(Hand::Right));
    }
}

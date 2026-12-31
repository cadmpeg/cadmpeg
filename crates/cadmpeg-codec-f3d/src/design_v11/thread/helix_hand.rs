// SPDX-License-Identifier: Apache-2.0
//! Hand of a modeled Thread, read from the final helical faces.

use cadmpeg_core::agreement::unanimous;
use cadmpeg_ir::design::options::Hand;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::ProceduralSurface;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

use cadmpeg_f3d_native::history_records::same_axis_line_within;
use cadmpeg_f3d_native::records::feature::thread::DesignThreadConstruction;

const EPS_PITCH_RELATIVE: f64 = 1.0e-6;
/// The distance of a helix centre from a face axis, against the radius.
const EPS_AXIS_RELATIVE: f64 = 1.0e-6;

use crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE as MILLIMETRES_PER_CENTIMETRE;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct HelicalPath {
    line: Option<(Point3, UnitVector3)>,
    radius: f64,
    pitch: f64,
    hand: Hand,
}

/// The helical paths of procedural surfaces of the final model.
///
/// Rotation from the major to the minor vector turns about `major × minor`;
/// the pitch vector points along that direction for a right-handed helix and
/// against it for a left-handed helix.
pub(super) fn paths<'a>(
    surfaces: impl IntoIterator<Item = &'a ProceduralSurface>,
) -> Vec<HelicalPath> {
    surfaces
        .into_iter()
        .filter_map(|surface| {
            let ProceduralSurfaceDefinition::Helix { construction } = surface.definition() else {
                return None;
            };
            let path = construction.path();
            let (major, minor, pitch): (Vector3, Vector3, Vector3) =
                (path.major().get(), path.minor().get(), path.pitch().get());
            let rise = major.cross(minor).dot(pitch);
            let pitch_length = pitch.norm();
            let hand = if rise > 0.0 {
                Hand::Right
            } else if rise < 0.0 {
                Hand::Left
            } else {
                return None;
            };
            (pitch_length > 0.0).then_some(HelicalPath {
                line: UnitVector3::normalized(path.axis().get())
                    .map(|axis| (path.center().get(), axis)),
                radius: major.norm(),
                pitch: pitch_length,
                hand,
            })
        })
        .collect()
}

/// What the helical faces say about the hand of one thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HelixHand {
    Read(Hand),
    /// No fitting path turns about the axis of a face of the thread; the
    /// fitting paths elsewhere turn this way.
    Elsewhere(Hand),
    Unread,
}

/// The hand of the helical paths that fit `construction`. Where the axis of a
/// face resolved, the paths about an axis of `faces` alone are the thread's.
pub(super) fn hand(
    paths: &[HelicalPath],
    faces: &[(FinitePoint3, UnitVector3)],
    construction: &DesignThreadConstruction,
) -> HelixHand {
    if !construction.modeled {
        return HelixHand::Unread;
    }
    let pitch = construction.pitch.get() * MILLIMETRES_PER_CENTIMETRE;
    let minor = construction.diameters.minor() * MILLIMETRES_PER_CENTIMETRE / 2.0;
    let major = construction.diameters.major() * MILLIMETRES_PER_CENTIMETRE / 2.0;
    let matching = paths.iter().filter(|path| {
        (path.pitch - pitch).abs() <= EPS_PITCH_RELATIVE * pitch
            && path.radius >= minor - pitch
            && path.radius <= major + pitch
    });
    let matching = matching.collect::<Vec<_>>();
    let on_face = |path: &&HelicalPath| {
        path.line.is_some_and(|line| {
            faces.iter().any(|&(origin, axis)| {
                same_axis_line_within(
                    line,
                    (origin.get(), axis),
                    EPS_AXIS_RELATIVE * major.max(1.0),
                )
            })
        })
    };
    if faces.is_empty() || matching.iter().any(on_face) {
        let own = matching
            .into_iter()
            .filter(|path| faces.is_empty() || on_face(path));
        unanimous(own.map(|path| path.hand)).map_or(HelixHand::Unread, HelixHand::Read)
    } else {
        unanimous(matching.into_iter().map(|path| path.hand))
            .map_or(HelixHand::Unread, HelixHand::Elsewhere)
    }
}

#[cfg(test)]
mod tests;

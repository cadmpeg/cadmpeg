// SPDX-License-Identifier: Apache-2.0
//! Hand of a modeled Thread, read from the final helical faces.

use cadmpeg_core::agreement::unanimous;
use cadmpeg_ir::design::options::Hand;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::ProceduralSurface;
use cadmpeg_ir::math::Vector3;

use cadmpeg_f3d_native::records::feature::thread::DesignThreadConstruction;

const EPS_PITCH_RELATIVE: f64 = 1.0e-6;

use crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE as MILLIMETRES_PER_CENTIMETRE;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct HelicalPath {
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
                radius: major.norm(),
                pitch: pitch_length,
                hand,
            })
        })
        .collect()
}

pub(super) fn hand(paths: &[HelicalPath], construction: &DesignThreadConstruction) -> Option<Hand> {
    if !construction.modeled {
        return None;
    }
    let pitch = construction.pitch.get() * MILLIMETRES_PER_CENTIMETRE;
    let minor = construction.diameters.minor() * MILLIMETRES_PER_CENTIMETRE / 2.0;
    let major = construction.diameters.major() * MILLIMETRES_PER_CENTIMETRE / 2.0;
    let matching = paths.iter().filter(|path| {
        (path.pitch - pitch).abs() <= EPS_PITCH_RELATIVE * pitch
            && path.radius >= minor - pitch
            && path.radius <= major + pitch
    });
    unanimous(matching.map(|path| path.hand))
}

#[cfg(test)]
mod tests;

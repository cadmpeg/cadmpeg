// SPDX-License-Identifier: Apache-2.0
//! Class-`3d` surface copies of an object stream.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};
use cadmpeg_ir::transform::Transform;

use super::{B5Record, B5Surface};
use crate::families::object_frames::ObjectFrame;
use crate::layout::b5_surface_copy_tail as tail;
use crate::wire;
use crate::wire::bytes::{compact_int, read_f64_array};

/// Relative departure of the images of a copy from orthogonal vectors of one
/// length.
const IMAGE_TOLERANCE: f64 = 1.0e-9;

/// The copy of a surface under a rotation, a uniform scale, and a translation.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct SurfaceCopy {
    pub(in crate::families) base: CopiedBase,
    pub(in crate::families) scale: PositiveReal,
    /// The rotation and the translation, applied after the scale.
    pub(in crate::families) placement: Transform,
}

/// The surface that a copy maps.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) enum CopiedBase {
    /// The object id of a surface record.
    Surface(u32),
    /// The ruled surface over the guide that a copy maps.
    Ruled(Box<NurbsSurface>),
}

/// Read the copies that `frames` state, by the id of the result surface. The
/// result of a class-`40` record over a copied guide is a copy.
pub(in crate::families) fn surface_copies_from_frames(
    bytes: &[u8],
    frames: &[ObjectFrame],
) -> BTreeMap<u32, SurfaceCopy> {
    if !frames
        .iter()
        .any(|frame| frame.family == 0xb5 && frame.class == 0x3d)
    {
        return BTreeMap::new();
    }
    let mut records = HashMap::<u32, Option<B5Record>>::new();
    for record in frames
        .iter()
        .filter(|frame| {
            frame.family == 0xb5 && matches!(frame.class, 0x3d | 0x40)
                || super::is_guide_class(frame.family, frame.class)
        })
        .filter_map(|frame| super::record_from_frame(bytes, frame))
    {
        records
            .entry(record.object_id)
            .and_modify(|stored| {
                if stored.as_ref().is_some_and(|stored| {
                    stored.class != record.class || stored.payload != record.payload
                }) {
                    *stored = None;
                }
            })
            .or_insert_with(|| Some(record.clone()));
    }
    let record = |id: u32| records.get(&id)?.as_ref();
    let mut copies = BTreeMap::new();
    for stated in records.values().flatten() {
        let copy = match stated.class {
            0x3d => parse(stated),
            0x40 => copied_ruling(stated, record),
            _ => None,
        };
        if let Some(copy) = copy {
            copies.insert(stated.object_id, copy);
        }
    }
    copies
}

/// The fields of a class-`3d` record.
pub(super) struct CopyRecord {
    pub(super) base: u32,
    /// Bounds of U and V. Each counts from the knot that its ordinal selects.
    pub(super) bounds: [[f64; 2]; 2],
    pub(super) ordinals: [[u32; 2]; 2],
    /// Images of the model axes.
    pub(super) images: [[f64; 3]; 3],
    /// Image of the model origin.
    pub(super) translation: [f64; 3],
}

impl CopyRecord {
    pub(super) fn read(record: &B5Record) -> Option<Self> {
        (record.family == 0xb5 && record.class == 0x3d).then_some(())?;
        let (references, position) = wire::tokens::counted_refs(&record.payload)?;
        let [base] = references[..] else {
            return None;
        };
        let tail = record.payload.get(position..)?;
        (tail.len() == tail::LEN).then_some(())?;
        let [u0, v0, u1, v1] = read_f64_array::<4>(tail, tail::BOUNDS)?.map(FiniteReal::get);
        let mut at = tail::ORDINALS;
        let mut ordinal = || compact_int(tail, &mut at);
        let [u0_from, v0_from, u1_from, v1_from] = [ordinal()?, ordinal()?, ordinal()?, ordinal()?];
        (at == tail::IMAGE_X).then_some(())?;
        let vector = |at: usize| Some(read_f64_array::<3>(tail, at)?.map(FiniteReal::get));
        Some(Self {
            base,
            bounds: [[u0, u1], [v0, v1]],
            ordinals: [[u0_from, u1_from], [v0_from, v1_from]],
            images: [
                vector(tail::IMAGE_X)?,
                vector(tail::IMAGE_Y)?,
                vector(tail::IMAGE_Z)?,
            ],
            translation: vector(tail::TRANSLATION)?,
        })
    }
}

fn parse(record: &B5Record) -> Option<SurfaceCopy> {
    let CopyRecord {
        base,
        images,
        translation,
        ..
    } = CopyRecord::read(record)?;
    let dot = |a: [f64; 3], b: [f64; 3]| a[0].mul_add(b[0], a[1].mul_add(b[1], a[2] * b[2]));
    let square = dot(images[0], images[0]);
    let scale = PositiveReal::new(square.sqrt())?;
    let uniform = (0..3).all(|row| {
        (0..=row).all(|column| {
            let expected = if row == column { square } else { 0.0 };
            (dot(images[row], images[column]) - expected).abs() <= IMAGE_TOLERANCE * square
        })
    });
    let axis = |row: usize| {
        [
            images[0][row] / scale.get(),
            images[1][row] / scale.get(),
            images[2][row] / scale.get(),
            translation[row],
        ]
    };
    let placement = Transform::affine([axis(0), axis(1), axis(2)])?;
    (uniform && placement.is_proper_rigid()).then_some(SurfaceCopy {
        base: CopiedBase::Surface(base),
        scale,
        placement,
    })
}

/// The copy that a class-`40` record rules over the guide that its class-`3d`
/// guide reference maps.
fn copied_ruling<'a>(
    ruled: &B5Record,
    record: impl Fn(u32) -> Option<&'a B5Record>,
) -> Option<SurfaceCopy> {
    let mut mapped = None;
    let surface = super::ruled_surface(ruled, |guide| {
        let copy = parse(record(guide)?)?;
        let CopiedBase::Surface(base) = copy.base else {
            return None;
        };
        mapped = Some(copy);
        record(base)
    })?;
    let B5Surface::Nurbs(surface) = surface else {
        return None;
    };
    Some(SurfaceCopy {
        base: CopiedBase::Ruled(Box::new(surface)),
        ..mapped?
    })
}

#[cfg(test)]
mod tests {
    use super::{parse, CopiedBase};
    use crate::families::b5::graph::B5Record;
    use cadmpeg_ir::math::Point3;

    /// A copy of object 7 with the images of the three axes and a translation.
    fn record(images: [[f64; 3]; 3]) -> B5Record {
        let mut payload = vec![0x81, 0x87];
        for bound in [0.0_f64, 0.0, 1.0, 1.0] {
            payload.extend_from_slice(&bound.to_le_bytes());
        }
        payload.extend_from_slice(&[0x05; 4]);
        for value in images.into_iter().flatten().chain([10.0, 20.0, 30.0]) {
            payload.extend_from_slice(&value.to_le_bytes());
        }
        B5Record {
            offset: 0,
            family: 0xb5,
            class: 0x3d,
            object_id: 9,
            payload,
        }
    }

    #[test]
    fn a_copy_scales_then_places_its_base() {
        let copy = parse(&record([
            [0.0, 2.0, 0.0],
            [-2.0, 0.0, 0.0],
            [0.0, 0.0, 2.0],
        ]))
        .expect("surface copy");
        assert_eq!(copy.base, CopiedBase::Surface(7));
        assert!((copy.scale.get() - 2.0).abs() < 1.0e-12);
        let placed = copy
            .placement
            .apply_point(Point3::new(1.0, 0.0, 0.0))
            .expect("point")
            .get();
        assert!(placed.distance(Point3::new(10.0, 21.0, 30.0)) < 1.0e-12);
    }

    #[test]
    fn a_copy_needs_one_scale_and_a_right_handed_rotation() {
        for images in [
            [[1.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 1.0]],
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]],
            [[1.0, 0.0, 0.0], [0.6, 0.8, 0.0], [0.0, 0.0, 1.0]],
            [[0.0; 3]; 3],
        ] {
            assert!(parse(&record(images)).is_none());
        }
        let mut long = record([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
        assert!(parse(&long).is_some());
        long.payload.push(0);
        assert!(parse(&long).is_none());
    }
}

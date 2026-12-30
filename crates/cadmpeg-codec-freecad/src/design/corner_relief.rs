// SPDX-License-Identifier: Apache-2.0
//! The corner relief of the `SheetMetal` add-on: a Python feature of class
//! `SMCornerRelief` that cuts the sheet where two bends meet
//! (`docs/formats/freecad_fcstd.md` §8).

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength};

use super::bend::Bend;
use super::bend_wall::{self, holds, StoredShapes};
use super::operand::{Links, ReadSelection};
use super::{ObjectRecord, PropertyRecord};
use crate::native::property;
use crate::native::{COINCIDENT_MM as EPS_VERTEX_MM, PERPENDICULAR_TOLERANCE as EPS_PERPENDICULAR};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadCornerRelief {
    pub(super) parameters: BTreeMap<NonBlankString, String>,
    pub(super) cut: Result<ReadCut, &'static str>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ReadCut {
    pub(super) edges: [ReadSelection; 2],
    pub(super) form: ReliefForm,
    pub(super) size: PositiveLength,
    pub(super) measure: PositiveLength,
    pub(super) k_factor: FiniteReal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReliefForm {
    Round,
    Square,
}

impl ReliefForm {
    fn measure(self, size: PositiveLength) -> Option<PositiveLength> {
        PositiveLength::new(match self {
            Self::Round => 2.0 * size.get(),
            Self::Square => std::f64::consts::SQRT_2 * size.get(),
        })
    }
}

pub(super) fn is_corner_relief(object: &ObjectRecord, properties: &[&PropertyRecord]) -> bool {
    bend_wall::is_command(
        object,
        properties,
        "SheetMetalCornerReliefCmd",
        "SMCornerRelief",
    )
}

pub(super) fn read(
    ctx: &DecodeContext<'_>,
    owned: &[&PropertyRecord],
    links: &Links<'_>,
) -> Result<ReadCornerRelief, CodecError> {
    Ok(ReadCornerRelief {
        parameters: super::native_parameters(ctx, owned)?,
        cut: read_cut(ctx, owned, links)?,
    })
}

fn read_cut(
    ctx: &DecodeContext<'_>,
    owned: &[&PropertyRecord],
    links: &Links<'_>,
) -> Result<Result<ReadCut, &'static str>, CodecError> {
    let form = match super::enumeration_label(owned, "ReliefSketch") {
        Some("Circle") => ReliefForm::Round,
        Some("Square") => ReliefForm::Square,
        Some("Circle-Scaled" | "Square-Scaled" | "Weld-Scaled") => {
            return Ok(Err("a ratio sizes it"));
        }
        Some("Weld") => return Ok(Err("it is a weld relief")),
        Some("Sketch") => return Ok(Err("a sketch gives its outline")),
        _ => return Ok(Err("its shape is not known")),
    };
    for name in ["XOffset", "YOffset"] {
        let offset = stated!(
            bend_wall::absent_zero(ctx, owned, name)?,
            "an offset it stores is not readable"
        );
        if offset.get() != 0.0 {
            return Ok(Err("it is offset from the corner"));
        }
    }
    let size = stated!(
        super::component_parameters::dynamic_scalar_named(owned, "Size")
            .and_then(PositiveLength::from_assigned_real),
        "its size is not a positive number"
    );
    let measure = stated!(form.measure(size), "its size is not a positive number");
    let k_factor = stated!(
        super::component_parameters::dynamic_scalar_named(owned, "kfactor")
            .filter(|value| value.get() >= 0.0),
        "its K-factor is not a number of zero or more"
    );
    let selection = links.selection(stated!(property(owned, "baseObject"), "it names no edge"));
    let edges = stated!(pair(&selection), "it is not on two edges of one sheet");
    Ok(Ok(ReadCut {
        edges,
        form,
        size,
        measure,
        k_factor,
    }))
}

fn pair(selection: &ReadSelection) -> Option<[ReadSelection; 2]> {
    let (_, numbers) = bend_wall::element_numbers(selection, "Edge")?;
    let [Some(link)] = selection.links.as_slice() else {
        return None;
    };
    if numbers.len() != 2 {
        return None;
    }
    let one = |index: usize| {
        let mut link = link.clone();
        link.subelements = vec![link.subelements.get(index)?.clone()];
        Some(ReadSelection {
            property: selection.property.clone(),
            links: vec![Some(link)],
        })
    };
    Some([one(0)?, one(1)?])
}

const NO_SHAPE: &str = "its shape or that of its sheet is not decoded";
const NO_CORNER: &str = "its edges are not where two perpendicular bends of its sheet meet";
const NO_MATCH: &str = "its stored shape does not agree with its properties";

struct Corner<'a> {
    at: Point3,
    along: [Vector3; 2],
    length: [f64; 2],
    bends: [Bend<'a>; 2],
}

impl<'a> Corner<'a> {
    fn of(bends: [Bend<'a>; 2]) -> Option<Self> {
        let [first, second] = &bends;
        let at = first
            .line
            .into_iter()
            .find(|end| holds(&second.line, *end))?;
        let away = |bend: &Bend<'_>| {
            let far = bend
                .line
                .into_iter()
                .max_by(|a, b| a.distance(at).total_cmp(&b.distance(at)))?;
            Some((far.vector_from(at).unit()?, far.distance(at)))
        };
        let ((first_along, first_length), (second_along, second_length)) =
            (away(first)?, away(second)?);
        let opposed = |a: Vector3, b: Vector3| (a + b).norm() <= EPS_PERPENDICULAR;
        (opposed(first.outward, second_along)
            && opposed(second.outward, first_along)
            && (first.through - second.through).norm() <= EPS_VERTEX_MM)
            .then_some(Self {
                at,
                along: [first_along, second_along],
                length: [first_length, second_length],
                bends,
            })
    }

    fn vertices(&self, form: ReliefForm, size: f64) -> Option<Vec<Point3>> {
        let half = [0, 1].map(|index| 0.5 * self.bends[index].developed);
        let through = self.bends[0].through;
        let mut found = Vec::new();
        for (index, bend) in self.bends.iter().enumerate() {
            let reach = match form {
                ReliefForm::Round => (size * size - half[index] * half[index]).sqrt(),
                ReliefForm::Square => {
                    let reach = std::f64::consts::FRAC_1_SQRT_2 * size;
                    (reach - half[index] > EPS_VERTEX_MM).then_some(reach)?
                }
            };
            let distance = reach - half[1 - index];
            if !(distance > EPS_VERTEX_MM && distance < self.length[index] - EPS_VERTEX_MM) {
                return None;
            }
            let on_line = self.at.translated(self.along[index], distance);
            let behind = on_line.translated(through, 1.0);
            found.extend([
                on_line,
                behind,
                on_line.translated(bend.across[0], 1.0),
                behind.translated(bend.across[1], 1.0),
            ]);
        }
        if form == ReliefForm::Square {
            let reach = std::f64::consts::FRAC_1_SQRT_2 * size;
            let inner = self
                .at
                .translated(self.along[0], reach - half[1])
                .translated(self.along[1], reach - half[0]);
            found.extend([inner, inner.translated(through, 1.0)]);
        }
        Some(found)
    }
}

impl StoredShapes<'_> {
    pub(super) fn settle_relief(&self, object: &str, cut: &ReadCut) -> Result<(), &'static str> {
        let mut bends = Vec::new();
        for edge in &cut.edges {
            let (sheet, numbers) = bend_wall::element_numbers(edge, "Edge").ok_or(NO_CORNER)?;
            let (shape, _) = self.shape(sheet).ok_or(NO_SHAPE)?;
            for number in numbers {
                let id = self.element(shape, "Edge", number).ok_or(NO_SHAPE)?;
                bends.push(self.bend(shape, id, cut.k_factor.get()).ok_or(NO_CORNER)?);
            }
        }
        let bends = <[Bend<'_>; 2]>::try_from(bends).map_err(|_| NO_CORNER)?;
        let corner = Corner::of(bends).ok_or(NO_CORNER)?;
        let (_, vertices) = self.shape(object).ok_or(NO_SHAPE)?;
        let expected = corner
            .vertices(cut.form, cut.size.get())
            .ok_or("it does not reach the face between its bends")?;
        let removed = [
            corner.at,
            corner.at.translated(corner.bends[0].through, 1.0),
        ];
        (expected.iter().all(|vertex| holds(vertices, *vertex))
            && !removed.iter().any(|vertex| holds(vertices, *vertex)))
        .then_some(())
        .ok_or(NO_MATCH)
    }
}

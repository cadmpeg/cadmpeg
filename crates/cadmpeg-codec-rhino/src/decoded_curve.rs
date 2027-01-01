// SPDX-License-Identifier: Apache-2.0
//! A decoded curve: a leaf geometry or a compound of decoded curves, with the
//! warnings of its reading.

use crate::loss::Diagnostics;
use crate::settings::MillimeterScale;
use cadmpeg_ir::eval::arc_chart::CoordinateArcs;
use cadmpeg_ir::geometry::nurbs::arc::RationalArc;
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::scalar::FiniteReal;
use std::f64::consts::TAU;

/// What the geometry of a leaf is to the file.
#[derive(Debug, Clone, Copy)]
pub(crate) enum LeafSource {
    /// The file stores it.
    Stored,
    /// The file stores this arc.
    Arc(RationalArc),
    /// The decoder joined it from stored segments.
    Joined,
}

impl LeafSource {
    fn arc(self) -> Option<RationalArc> {
        match self {
            Self::Arc(arc) => Some(arc),
            Self::Stored | Self::Joined => None,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum DecodedCurve {
    Leaf {
        geometry: CurveGeometry,
        source: LeafSource,
        warnings: Diagnostics,
    },
    Compound {
        children: Vec<(FiniteReal, DecodedCurve)>,
        end_parameter: FiniteReal,
        scale: MillimeterScale,
        warnings: Diagnostics,
    },
}

impl DecodedCurve {
    pub(crate) fn leaf(geometry: CurveGeometry, warnings: Diagnostics) -> Self {
        Self::Leaf {
            geometry,
            source: LeafSource::Stored,
            warnings,
        }
    }

    /// Whether the decoder computes the geometry of a leaf: it joins stored
    /// segments, and it makes a spline of an arc whose stored domain is not its
    /// angle. A compound states its segments as the file does.
    pub(crate) fn is_computed(&self) -> bool {
        match self {
            Self::Leaf {
                source: LeafSource::Joined,
                ..
            } => true,
            Self::Leaf { .. } => !self.arcs().as_slice().is_empty(),
            Self::Compound { .. } => false,
        }
    }

    pub(crate) fn arcs(&self) -> CoordinateArcs {
        match self {
            Self::Leaf {
                geometry, source, ..
            } => source
                .arc()
                .filter(|_| {
                    matches!(
                        geometry,
                        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_))
                    )
                })
                .into(),
            Self::Compound {
                children,
                end_parameter,
                ..
            } => {
                let ends = children.iter().skip(1).map(|(start, _)| *start);
                CoordinateArcs::Parts(
                    children
                        .iter()
                        .zip(ends.chain(std::iter::once(*end_parameter)))
                        .flat_map(|((start, child), end)| child.arcs_over([*start, end]))
                        .collect(),
                )
            }
        }
    }

    fn arcs_over(&self, target: [FiniteReal; 2]) -> Vec<RationalArc> {
        let target = target.map(FiniteReal::get);
        match self {
            Self::Leaf {
                geometry, source, ..
            } => source
                .arc()
                .filter(|_| !keeps_circle(geometry, target))
                .and_then(|arc| arc.over(target))
                .into_iter()
                .collect(),
            Self::Compound {
                children,
                end_parameter,
                ..
            } => {
                let map = |parameter: f64| {
                    let first = children.first()?.0.get();
                    cadmpeg_ir::scalar::parameter_fraction(parameter, first, end_parameter.get())
                        .and_then(|fraction| {
                            cadmpeg_ir::scalar::interpolate(target[0], target[1], fraction.get())
                        })
                        .map(FiniteReal::get)
                };
                self.arcs()
                    .as_slice()
                    .iter()
                    .filter_map(|arc| {
                        let [start, end] = arc.domain();
                        arc.over([map(start)?, map(end)?])
                    })
                    .collect()
            }
        }
    }

    pub(crate) fn warnings(&self) -> &Diagnostics {
        match self {
            Self::Leaf { warnings, .. } | Self::Compound { warnings, .. } => warnings,
        }
    }

    pub(crate) fn append_warnings<P: std::fmt::Display + Copy>(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        destination: &mut Diagnostics,
        prefix: Option<P>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let _nested = ctx.enter_nested("Rhino curve warning tree")?;
        for warning in self.warnings() {
            match prefix {
                Some(prefix) => {
                    destination
                        .push_coded(warning.code, format_args!("{prefix}: {}", warning.message));
                }
                None => {
                    destination.push_coded(warning.code, format_args!("{}", warning.message));
                }
            }
        }
        if let Self::Compound { children, .. } = self {
            for (_, child) in children {
                child.append_warnings(ctx, destination, prefix)?;
            }
        }
        Ok(())
    }

    pub(crate) fn warnings_mut(&mut self) -> &mut Diagnostics {
        match self {
            Self::Leaf { warnings, .. } | Self::Compound { warnings, .. } => warnings,
        }
    }

    #[cfg(test)]
    pub(crate) fn reported_geometry(&self) -> &CurveGeometry {
        match self {
            Self::Leaf { geometry, .. } => geometry,
            Self::Compound { .. } => &UNKNOWN_REPORTED_CURVE,
        }
    }
}

#[cfg(test)]
static UNKNOWN_REPORTED_CURVE: CurveGeometry =
    CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None });

pub(crate) fn keeps_circle(geometry: &CurveGeometry, target: [f64; 2]) -> bool {
    matches!(
        geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(_))
    ) && target == [0.0, TAU]
}

// SPDX-License-Identifier: Apache-2.0
//! Subset curves restated on the parameter of the curve they trim.
//!
//! A subset curve runs on the local parameter from its first trim, and its
//! cache and edge ranges are on that parameter. A format whose trimmed-curve
//! record keeps the parameter of its basis cannot state that. The lowering
//! restates a subset on its first source that is not lowered. A NURBS cache
//! moves onto that source's parameter, and any other cache becomes that
//! source's geometry. The subset interval and every interval on the curve are
//! on that source's parameter, and a subset that runs against that source also
//! reverses the edges on it. A chain of lowered subsets composes into one map.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;

use crate::document::CadIr;
use crate::geometry::curve_payloads::SubsetCurveConstruction;
use crate::geometry::nurbs::NurbsCurve;
use crate::geometry::procedural_curves::ProceduralCurveDefinition;
use crate::geometry::{Curve, CurveGeometry, ProceduralCurve, SolvedCurveGeometry};
use crate::ids::{CoedgeId, CurveId, EdgeId, ProceduralCurveId};
use crate::scalar::FiniteReal;
use crate::topology::{IncreasingParameterInterval, ParameterInterval, Sense};

/// The map from a subset's local parameter `s` onto its root source's
/// parameter, `offset + s` or `offset - s`.
#[derive(Clone, Copy)]
struct RootMap {
    offset: f64,
    forward: bool,
}

impl RootMap {
    const IDENTITY: Self = Self {
        offset: 0.0,
        forward: true,
    };

    /// This map followed by a subset map from `[first, last]` with `sense`.
    fn then(self, [first, last]: [f64; 2], sense: bool) -> Self {
        if sense {
            Self {
                offset: first + self.offset,
                forward: self.forward,
            }
        } else {
            Self {
                offset: last - self.offset,
                forward: !self.forward,
            }
        }
    }

    /// `cache`, a spline on the local parameter, on the root parameter.
    fn spline(self, cache: &NurbsCurve) -> Option<NurbsCurve> {
        let mut spline = cache.clone();
        if self.forward {
            spline
                .edit_knots(|knots| knots.iter_mut().for_each(|knot| *knot += self.offset))
                .ok()?;
        } else {
            spline.reverse_parameterization_in_range(
                FiniteReal::ZERO,
                FiniteReal::new(self.offset)?,
            )?;
        }
        Some(spline)
    }

    fn interval(self, [start, end]: [f64; 2]) -> Result<ParameterInterval, CodecError> {
        let mapped = if self.forward {
            [self.offset + start, self.offset + end]
        } else {
            [self.offset - end, self.offset - start]
        };
        ParameterInterval::new(mapped).map_err(CodecError::malformed)
    }
}

struct Lowering {
    curve: CurveId,
    construction: ProceduralCurveId,
    geometry: SolvedCurveGeometry,
    map: RootMap,
    definition: SubsetCurveConstruction,
    carrier_range: ParameterInterval,
    edge_ranges: BTreeMap<EdgeId, ParameterInterval>,
    use_ranges: BTreeMap<CoedgeId, ParameterInterval>,
}

/// A document with its selected subset curves restated.
pub struct SubsetLowering<'a> {
    /// The document with every selected subset restated, except the subsets
    /// in `unlowered`. A subset in `unlowered` keeps its stated construction.
    /// Where the lowering restated its source, its interval stays on the
    /// earlier parameter of that source, so a writer writes it only as its
    /// cache.
    pub ir: Cow<'a, CadIr>,
    /// Each selected subset that cannot be restated on its source.
    pub unlowered: Vec<UnloweredSubset>,
}

/// A selected subset curve that the lowering cannot restate.
#[derive(Debug)]
pub struct UnloweredSubset {
    /// The curve the subset construction defines.
    pub curve: CurveId,
    /// The subset construction.
    pub construction: ProceduralCurveId,
    /// Why the subset cannot be restated.
    pub error: CodecError,
}

/// `ir` with every subset curve that `lower` selects restated on its first
/// source that `lower` does not select. A subset whose chain ends at a source
/// with no solved geometry is kept. A subset that cannot be restated is kept
/// unchanged and named in [`SubsetLowering::unlowered`].
pub fn lower_subset_curves(ir: &CadIr, lower: impl Fn(&Curve) -> bool) -> SubsetLowering<'_> {
    let mut lowerings = Vec::new();
    let mut unlowered = Vec::new();
    if !ir
        .geometry
        .procedural_curves
        .iter()
        .any(|p| matches!(p.definition(), ProceduralCurveDefinition::Subset(_)))
    {
        return SubsetLowering {
            ir: Cow::Borrowed(ir),
            unlowered,
        };
    }
    let mut index = SubsetIndex {
        owners: ir.geometry.procedural_curve_owners(),
        curves: BTreeMap::new(),
        constructions: BTreeMap::new(),
        edges: BTreeMap::new(),
        uses: BTreeMap::new(),
        coedges: BTreeMap::new(),
        segments: BTreeMap::new(),
    };
    for (i, edge) in ir.geometry.edges.iter().enumerate() {
        if let Some(id) = edge.curve() {
            index.edges.entry(id).or_default().push(i);
        }
    }
    for (i, coedge) in ir.geometry.coedges.iter().enumerate() {
        index.coedges.entry(&coedge.edge).or_default().push(i);
        if let Some(use_curve) = &coedge.use_curve {
            index.uses.entry(&use_curve.curve).or_default().push(i);
        }
    }
    // Preserve first-match lookup, but update every matching construction.
    for (i, curve) in ir.geometry.curves.iter().enumerate() {
        index.curves.entry(&curve.id).or_insert(i);
        index.index_segments(i, &curve.geometry);
    }
    for (i, procedural) in ir.geometry.procedural_curves.iter().enumerate() {
        index
            .constructions
            .entry(&procedural.id)
            .or_default()
            .push(i);
    }
    for procedural in &ir.geometry.procedural_curves {
        let Some((curve, subset)) = subset_owner(ir, procedural, &index) else {
            continue;
        };
        if !lower(curve) {
            continue;
        }
        match lowering(ir, procedural, curve, subset, &lower, &index) {
            Ok(Some(lowering)) => lowerings.push(lowering),
            Ok(None) => {}
            Err(error) => unlowered.push(UnloweredSubset {
                curve: curve.id.clone(),
                construction: procedural.id.clone(),
                error,
            }),
        }
    }
    if lowerings.is_empty() {
        return SubsetLowering {
            ir: Cow::Borrowed(ir),
            unlowered,
        };
    }
    let mut lowered = ir.clone();
    for lowering in lowerings {
        apply(&mut lowered, lowering, &mut index);
    }
    SubsetLowering {
        ir: Cow::Owned(lowered),
        unlowered,
    }
}

struct SubsetIndex<'a> {
    owners: crate::document::ProceduralOwners<'a, CurveId>,
    curves: BTreeMap<&'a CurveId, usize>,
    constructions: BTreeMap<&'a ProceduralCurveId, Vec<usize>>,
    edges: BTreeMap<&'a CurveId, Vec<usize>>,
    uses: BTreeMap<&'a CurveId, Vec<usize>>,
    coedges: BTreeMap<&'a EdgeId, Vec<usize>>,
    segments: BTreeMap<CurveId, BTreeSet<(usize, usize)>>,
}

impl SubsetIndex<'_> {
    fn index_segments(&mut self, position: usize, geometry: &CurveGeometry) {
        if let Some(SolvedCurveGeometry::Composite { segments, .. }) = geometry.solved() {
            for (i, segment) in segments.iter().enumerate() {
                self.segments
                    .entry(segment.curve.clone())
                    .or_default()
                    .insert((position, i));
            }
        }
    }
}

fn subset_owner<'ir>(
    ir: &'ir CadIr,
    procedural: &'ir ProceduralCurve,
    index: &SubsetIndex<'_>,
) -> Option<(&'ir Curve, &'ir SubsetCurveConstruction)> {
    let ProceduralCurveDefinition::Subset(subset) = procedural.definition() else {
        return None;
    };
    let owner = index.owners.get(procedural.id.as_str())?;
    Some((&ir.geometry.curves[*index.curves.get(owner)?], subset))
}

/// The restatement of `curve`, defined by `subset`, with every interval on it
/// mapped, so that [`apply`] cannot fail part way.
fn lowering(
    ir: &CadIr,
    procedural: &ProceduralCurve,
    curve: &Curve,
    subset: &SubsetCurveConstruction,
    lower: &impl Fn(&Curve) -> bool,
    index: &SubsetIndex<'_>,
) -> Result<Option<Lowering>, CodecError> {
    let [first, last] = subset.parameter_range().endpoints();
    let mut map = RootMap::IDENTITY.then([first, last], *subset.sense());
    let mut visited = BTreeSet::from([&curve.id]);
    let mut source = subset.source();
    let root = loop {
        let Some(&position) = index.curves.get(source) else {
            return Ok(None);
        };
        let candidate = &ir.geometry.curves[position];
        if !visited.insert(&candidate.id) {
            return Err(CodecError::malformed(format_args!(
                "subset curve {} has a cyclic source chain",
                curve.id
            )));
        }
        let inner = candidate
            .geometry
            .procedural_construction()
            .and_then(|construction| {
                let position = *index.constructions.get(construction)?.first()?;
                Some(&ir.geometry.procedural_curves[position])
            })
            .and_then(|inner| subset_owner(ir, inner, index))
            .filter(|(inner_curve, _)| lower(inner_curve));
        let Some((_, inner)) = inner else {
            break candidate;
        };
        map = map.then(inner.parameter_range().endpoints(), *inner.sense());
        source = inner.source();
    };
    let spline = match curve.geometry.solved() {
        Some(SolvedCurveGeometry::Nurbs(cache)) => map.spline(cache),
        _ => None,
    };
    let Some(geometry) = spline
        .map(SolvedCurveGeometry::Nurbs)
        .or_else(|| root.geometry.solved().cloned())
    else {
        return Ok(None);
    };
    let span = last - first;
    let definition = SubsetCurveConstruction::try_new(
        root.id.clone(),
        map.interval([0.0, span])?.endpoints(),
        map.forward,
        subset.legacy_cache(),
    )
    .map_err(|error| CodecError::malformed(format_args!("subset curve {}: {error}", curve.id)))?;
    let carrier_range = map.interval(
        curve
            .parameter_range
            .map_or([0.0, span], IncreasingParameterInterval::endpoints),
    )?;
    let mut edge_ranges = BTreeMap::new();
    for &i in index.edges.get(&curve.id).into_iter().flatten() {
        let edge = &ir.geometry.edges[i];
        if let Some(range) = edge.param_range() {
            edge_ranges.insert(edge.id.clone(), map.interval(range.get())?);
        }
    }
    let mut use_ranges = BTreeMap::new();
    for &i in index.uses.get(&curve.id).into_iter().flatten() {
        let coedge = &ir.geometry.coedges[i];
        if let Some(use_curve) = &coedge.use_curve {
            use_ranges.insert(
                coedge.id.clone(),
                map.interval(use_curve.parameter_range.endpoints())?,
            );
        }
    }
    Ok(Some(Lowering {
        curve: curve.id.clone(),
        construction: procedural.id.clone(),
        geometry,
        map,
        definition,
        carrier_range,
        edge_ranges,
        use_ranges,
    }))
}

fn apply(ir: &mut CadIr, lowering: Lowering, index: &mut SubsetIndex<'_>) {
    let Lowering {
        curve,
        construction,
        geometry,
        map,
        definition,
        carrier_range,
        edge_ranges,
        use_ranges,
    } = lowering;
    if let Some(&position) = index.curves.get(&curve) {
        let carrier = &mut ir.geometry.curves[position];
        if let CurveGeometry::Procedural { cache, .. } = &mut carrier.geometry {
            *cache = Some(geometry);
            index.index_segments(position, &carrier.geometry);
        }
        carrier.parameter_range = IncreasingParameterInterval::new(carrier_range.endpoints());
    }
    for &position in &index.constructions[&construction] {
        ir.geometry.procedural_curves[position] = ProceduralCurve::new(
            construction.clone(),
            ProceduralCurveDefinition::Subset(definition.clone()),
        );
    }
    let mut reversed = BTreeSet::new();
    for &i in index.edges.get(&curve).into_iter().flatten() {
        let edge = &mut ir.geometry.edges[i];
        if let Some(range) = edge_ranges.get(&edge.id) {
            edge.set_param_range(Some(*range));
        }
        if !map.forward {
            if let Some(ends) = &mut edge.ends {
                std::mem::swap(&mut ends.start, &mut ends.end);
            }
            reversed.insert(edge.id.clone());
        }
    }
    for edge in reversed {
        for &i in index.coedges.get(&edge).into_iter().flatten() {
            let coedge = &mut ir.geometry.coedges[i];
            coedge.sense = match coedge.sense {
                Sense::Forward => Sense::Reversed,
                Sense::Reversed => Sense::Forward,
            };
        }
    }
    for &i in index.uses.get(&curve).into_iter().flatten() {
        let coedge = &mut ir.geometry.coedges[i];
        if let (Some(use_curve), Some(range)) = (
            coedge
                .use_curve
                .as_mut()
                .filter(|use_curve| use_curve.curve == curve),
            use_ranges.get(&coedge.id),
        ) {
            use_curve.parameter_range = *range;
        }
    }
    if !map.forward {
        for &(position, i) in index.segments.get(&curve).into_iter().flatten() {
            let carrier = &mut ir.geometry.curves[position];
            let (CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. })
            | CurveGeometry::Procedural {
                cache: Some(SolvedCurveGeometry::Composite { segments, .. }),
                ..
            }) = &mut carrier.geometry
            else {
                continue;
            };
            // A later cache replacement can invalidate an earlier segment entry.
            if let Some(segment) = segments.get_mut(i).filter(|segment| segment.curve == curve) {
                segment.same_sense = !segment.same_sense;
            }
        }
    }
}

#[cfg(test)]
mod tests;

// SPDX-License-Identifier: Apache-2.0
//! The read of the sketches of a document from its stored records.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use super::{
    Sketch, SketchConstraint, SketchEntity, SpatialSketch, SpatialSketchConstraint,
    SpatialSketchEntity,
};
use crate::design::dimensions::{DimensionConstraintInputs, TypedFrameConflicts};
use crate::design::features::Feature;
use crate::design::sketch_project::SketchProjectInputs;
use crate::design::sketch_project::{SpatialProfileSearch, SPATIAL_PROFILE_SEARCH_WORK};
use crate::loss::named_records::NamedRecords;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::dimensions::{
    DesignDimensionAnnotationFrame, DesignDimensionLocusGroup, DesignDimensionLocusPair,
    DesignDimensionPresentationFrame, DesignDimensionRecipeRecord,
};
use cadmpeg_f3d_native::records::parameters::{
    DesignParameter, DesignParameterCompanion, DesignParameterOwner,
};
use cadmpeg_f3d_native::records::sketch_geometry::{
    SketchCurveGeometry, SketchCurveIdentity, SketchPoint, SketchSurface, SketchText,
};
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;
use cadmpeg_f3d_native::records::sketch_relations::SketchRelation;

#[derive(Debug, Default)]
pub(crate) struct Sketches {
    pub(crate) planar: Vec<Sketch>,
    pub(crate) entities: Vec<SketchEntity>,
    pub(crate) constraints: Vec<SketchConstraint>,
    pub(crate) spatial: Vec<SpatialSketch>,
    pub(crate) spatial_entities: Vec<SpatialSketchEntity>,
    pub(crate) spatial_constraints: Vec<SpatialSketchConstraint>,
}

impl Sketches {
    pub(crate) fn append(&mut self, other: Self) {
        let Self {
            planar,
            entities,
            constraints,
            spatial,
            spatial_entities,
            spatial_constraints,
        } = other;
        self.planar.extend(planar);
        self.entities.extend(entities);
        self.constraints.extend(constraints);
        self.spatial.extend(spatial);
        self.spatial_entities.extend(spatial_entities);
        self.spatial_constraints.extend(spatial_constraints);
    }

    pub(crate) fn sort(&mut self) {
        self.planar.sort_by(|a, b| a.id.cmp(&b.id));
        self.entities.sort_by(|a, b| a.id().cmp(b.id()));
        self.constraints.sort_by(|a, b| a.id.cmp(&b.id));
        self.spatial.sort_by(|a, b| a.id.cmp(&b.id));
        self.spatial_entities.sort_by(|a, b| a.id().cmp(b.id()));
        self.spatial_constraints.sort_by(|a, b| a.id.cmp(&b.id));
    }
}

pub(crate) struct Sources<'a> {
    pub(crate) features: &'a [Feature<'a>],
    pub(crate) placements: &'a [DesignSketchPlacement],
    pub(crate) foot_origin: &'a BTreeSet<String>,
    pub(crate) points: &'a [SketchPoint],
    pub(crate) curves: &'a [SketchCurveIdentity],
    pub(crate) texts: &'a [SketchText],
    pub(crate) surfaces: &'a [SketchSurface],
    pub(crate) relations: &'a [SketchRelation],
    pub(crate) parameters: &'a [DesignParameter],
    pub(crate) owners: &'a [DesignParameterOwner],
    pub(crate) companions: &'a [DesignParameterCompanion],
    pub(crate) pairs: &'a [DesignDimensionLocusPair],
    pub(crate) null_pairs: &'a [DesignDimensionLocusPair],
    pub(crate) groups: &'a [DesignDimensionLocusGroup],
    pub(crate) annotation_frames: &'a [DesignDimensionAnnotationFrame],
    pub(crate) presentation_frames: &'a [DesignDimensionPresentationFrame],
    pub(crate) recipe_records: &'a [DesignDimensionRecipeRecord],
    pub(crate) linear_tolerance: f64,
}

pub(crate) fn read(
    ctx: &DecodeContext<'_>,
    sources: &Sources<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Sketches, CodecError> {
    let parallel = cadmpeg_core::parallelism() > 1;
    let (planar_res, spatial_res) = cadmpeg_f3d_native::scoped::join(
        parallel,
        || {
            crate::design::sketch_project::project_planar_sketches(
                &SketchProjectInputs::new(
                    sources.placements,
                    sources.points,
                    sources.curves,
                    sources.relations,
                    sources.texts,
                )
                .with_foot_origin(sources.foot_origin),
                sources.linear_tolerance,
            )
        },
        || {
            crate::design::sketch_project::project_spatial_sketch_design(
                ctx,
                (sources.placements, sources.foot_origin),
                sources.points,
                sources.curves,
                sources.surfaces,
                sources.relations,
                SpatialProfileSearch {
                    linear_tolerance: sources.linear_tolerance,
                    work: SPATIAL_PROFILE_SEARCH_WORK,
                },
            )
        },
    );
    let (planar, entities) = planar_res?;
    let spatial = spatial_res?;
    losses.extend(spatial.losses);
    let mut assumed = BTreeMap::<&str, NamedRecords>::new();
    for sketch in planar.iter().filter(|sketch| sketch.origin.is_none()) {
        let record = sketch.native_ref.as_deref();
        assumed
            .entry(
                record
                    .and_then(native_stream)
                    .unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM),
            )
            .or_default()
            .push(record.unwrap_or_else(|| sketch.id.as_str()));
    }
    for (stream, sketches) in assumed {
        losses.push(crate::loss::F3dLossCode::SketchOriginAssumed.note_records(&sketches, &format!(
            "planar sketch(es) in {stream} have no readable frame of their own and store a 329-byte or older scope placement frame whose translation is neither the foot of the design origin nor the origin of a `WorkPlane` placement with the same normal; each takes the stored translation as the point that its coordinates start from and states no origin kind."
        )));
    }
    let mut out = Sketches {
        planar,
        entities,
        constraints: Vec::new(),
        spatial: spatial.sketches,
        spatial_entities: spatial.entities,
        spatial_constraints: Vec::new(),
    };
    losses.extend(crate::design::sketch_names::bind_sketch_names(
        sources.features,
        sources.placements,
        &mut out.planar,
        &mut out.spatial,
    ));
    let conflicts = constraints(ctx, sources, &mut out, losses)?;
    charge_typed_frame_conflicts(&conflicts, losses);
    let fixed = crate::design::constraints::spatial_fixed_point_constraints(
        sources.points,
        sources.relations,
        &out.spatial_entities,
        &out.spatial_constraints,
    );
    out.spatial_constraints.extend(fixed);
    out.spatial_constraints.sort_by(|a, b| a.id.cmp(&b.id));
    losses.extend(crate::design::constraints::fixed_point_losses(
        sources.points,
        sources.curves,
        &out.entities,
        &out.spatial_constraints,
    ));
    let stated = out
        .constraints
        .iter()
        .filter(|constraint| {
            matches!(
                constraint.definition,
                crate::design::sketches::SketchConstraintDefinition::Fixed { .. }
            )
        })
        .filter_map(|constraint| constraint.native_ref.as_deref())
        .collect::<BTreeSet<_>>();
    let mut unprojected = BTreeMap::<&str, [NamedRecords; 2]>::new();
    for curve in sources
        .curves
        .iter()
        .filter(|curve| curve.fixed == Some(true) && !stated.contains(curve.id.as_str()))
    {
        let circular = matches!(curve.geometry, Some(SketchCurveGeometry::Arc { .. }));
        unprojected
            .entry(native_stream(&curve.id).unwrap_or(cadmpeg_f3d_native::ids::DEFAULT_STREAM))
            .or_default()[usize::from(circular)]
        .push(&curve.id);
    }
    for (stream, [lines, circular]) in unprojected {
        if !lines.is_empty() {
            losses.push(crate::loss::F3dLossCode::SketchFixedLineUnprojected.note_records(
                &lines,
                &format!("planar sketch line(s) in {stream} store a unit auxiliary normal and the fixed byte `1` but project to no planar sketch entity; the reader emits no Fixed relation for them."),
            ));
        }
        if !circular.is_empty() {
            losses.push(crate::loss::F3dLossCode::SketchFixedLineUnprojected.note_records(
                &circular,
                &format!("circular sketch curve(s) in {stream} store the fixed byte `1` but project to no planar sketch entity; the reader emits no Fixed relation for them."),
            ));
        }
    }
    Ok(out)
}

const TYPED_FRAME_NOTES: usize = 16;

fn charge_typed_frame_conflicts(conflicts: &TypedFrameConflicts, losses: &mut Vec<LossNote>) {
    charge_frames(
        conflicts.kept.iter().map(|frame| {
            format!("Typed-reference dimension frame {frame} states a relation other than the kept relation of its parameter; the companion relation is kept.")
        }),
        crate::loss::F3dLossCode::DimensionCompanionRelationAssumed,
        "state a relation other than the kept relation of their parameter; the companion relation is kept",
        losses,
    );
    charge_frames(
        conflicts.other_values.iter().map(|frame| {
            format!("Typed-reference dimension frame {frame} stores a measured value other than the value that the kept relation of its parameter measures; the companion relation is kept.")
        }),
        crate::loss::F3dLossCode::DimensionCompanionRelationAssumed,
        "store a measured value other than the value that the kept relation of their parameter measures; the companion relation is kept",
        losses,
    );
    charge_frames(
        conflicts.unused_sectors.iter().map(|frame| {
            format!("Typed-reference dimension frame {frame} states the sector of an angle whose kept relation has none; the companion relation is kept.")
        }),
        crate::loss::F3dLossCode::DimensionCompanionRelationAssumed,
        "state the sector of an angle whose kept relation has none; the companion relation is kept",
        losses,
    );
    charge_frames(
        conflicts.replaced.iter().map(|replaced| {
            let measures = replaced
                .measures
                .iter()
                .map(|measure| format!("the repeated relation {} over {}", measure.constraint, measure.members))
                .collect::<Vec<_>>()
                .join(" and ");
            format!(
                "Typed-reference dimension frame {} states one relation of its parameter, which replaces {measures}.",
                replaced.frame
            )
        }),
        crate::loss::F3dLossCode::DimensionFrameRelationAssumed,
        "each state one relation of their parameter, which replaces a repeated relation",
        losses,
    );
}

fn charge_frames(
    mut notes: impl ExactSizeIterator<Item = String>,
    code: crate::loss::F3dLossCode,
    statement: &str,
    losses: &mut Vec<LossNote>,
) {
    losses.extend(
        notes
            .by_ref()
            .take(TYPED_FRAME_NOTES)
            .map(|note| code.note(note)),
    );
    let rest = notes.len();
    if rest != 0 {
        losses.push(code.note(format!(
            "{rest} further typed-reference dimension frame(s) {statement}."
        )));
    }
}

fn constraints(
    ctx: &DecodeContext<'_>,
    sources: &Sources<'_>,
    out: &mut Sketches,
    losses: &mut Vec<LossNote>,
) -> Result<TypedFrameConflicts, CodecError> {
    let inputs = DimensionConstraintInputs {
        placements: sources.placements,
        parameters: sources.parameters,
        owners: sources.owners,
        pairs: sources.pairs,
        groups: sources.groups,
        annotation_frames: sources.annotation_frames,
        null_pairs: sources.null_pairs,
        companions: sources.companions,
        recipe_records: sources.recipe_records,
        points: sources.points,
        curves: sources.curves,
        entities: &out.entities,
    };
    let parallel = cadmpeg_core::parallelism() > 1;
    let (constraints_res, mut spatial, (dimensions, conflicts), spatial_dimensions) = if parallel {
        cadmpeg_f3d_native::scoped::scope(|scope| {
            let spatial_handle = scope.spawn(|| {
                crate::design::sketch_project::project_spatial_sketch_constraints(
                    sources.placements,
                    sources.relations,
                    sources.points,
                    sources.curves,
                    sources.surfaces,
                    &out.spatial_entities,
                    sources.linear_tolerance,
                )
            });
            let spatial_dim_handle = scope.spawn(|| {
                crate::design::dimensions::project_spatial_dimension_constraints(
                    &inputs,
                    sources.presentation_frames,
                    &out.spatial,
                    &out.spatial_entities,
                    sources.linear_tolerance,
                )
            });
            let constraints_res = crate::design::constraints::project_sketch_constraints(
                ctx,
                sources.placements,
                sources.parameters,
                (sources.points, sources.curves, sources.texts),
                sources.relations,
                &out.entities,
                sources.linear_tolerance,
            );
            let dims = crate::design::dimensions::project_dimension_constraints(
                &inputs,
                sources.presentation_frames,
                &out.spatial,
                sources.linear_tolerance,
            );
            let spatial = spatial_handle
                .join()
                .unwrap_or_else(|err| std::panic::resume_unwind(err));
            let spatial_dims = spatial_dim_handle
                .join()
                .unwrap_or_else(|err| std::panic::resume_unwind(err));
            (constraints_res, spatial, dims, spatial_dims)
        })
    } else {
        (
            crate::design::constraints::project_sketch_constraints(
                ctx,
                sources.placements,
                sources.parameters,
                (sources.points, sources.curves, sources.texts),
                sources.relations,
                &out.entities,
                sources.linear_tolerance,
            ),
            crate::design::sketch_project::project_spatial_sketch_constraints(
                sources.placements,
                sources.relations,
                sources.points,
                sources.curves,
                sources.surfaces,
                &out.spatial_entities,
                sources.linear_tolerance,
            ),
            crate::design::dimensions::project_dimension_constraints(
                &inputs,
                sources.presentation_frames,
                &out.spatial,
                sources.linear_tolerance,
            ),
            crate::design::dimensions::project_spatial_dimension_constraints(
                &inputs,
                sources.presentation_frames,
                &out.spatial,
                &out.spatial_entities,
                sources.linear_tolerance,
            ),
        )
    };
    let mut constraints = constraints_res?;
    let unread = crate::design::dimensions::angles_without_sector(&inputs, &dimensions);
    if let Some(first) = unread.first() {
        losses.push(crate::loss::F3dLossCode::DimensionAngleSectorUnread.note(format!(
            "{} sketch angle dimension(s), the first of parameter {}, have a frame whose quadrant and point positions do not give the angle of its lines; which angle between the lines they measure is not stated.",
            unread.len(),
            first.as_str()
        )));
    }
    let assumed = crate::design::dimensions::angles_of_assumed_quadrant(&inputs, &dimensions);
    if let Some(first) = assumed.first() {
        losses.push(crate::loss::F3dLossCode::DimensionAngleQuadrantAssumed.note(format!(
            "{} sketch angle dimension(s), the first of parameter {}, have a frame that stores the quadrant 3; the two rays between which they measure are assumed from the order of the other quadrants.",
            assumed.len(),
            first.as_str()
        )));
    }
    let mut found_by_size = conflicts.found_by_size;
    found_by_size.extend(spatial_dimensions.conflicts.found_by_size);
    if let Some(first) = found_by_size.first() {
        losses.push(crate::loss::F3dLossCode::DimensionOperandsFoundBySize.note(format!(
            "{} sketch dimension(s), the first {first}, name no operands; their entities were found by the measured size, so equal sizes can bind other entities.",
            found_by_size.len()
        )));
    }
    constraints.extend(dimensions);
    spatial.extend(spatial_dimensions.constraints);
    let kept = conflicts
        .kept
        .into_iter()
        .filter(|frame| !spatial_dimensions.stated_frames.contains(frame))
        .chain(spatial_dimensions.conflicts.kept)
        .collect::<BTreeSet<_>>();
    let mut replaced = conflicts.replaced;
    replaced.extend(spatial_dimensions.conflicts.replaced);
    crate::design::dimensions::bind_offset_dimension_parameters(
        &mut constraints,
        &inputs,
        sources.presentation_frames,
        sources.linear_tolerance,
    );
    constraints.sort_by(|a, b| a.id.cmp(&b.id));
    spatial.sort_by(|a, b| a.id.cmp(&b.id));
    out.constraints = constraints;
    out.spatial_constraints = spatial;
    Ok(TypedFrameConflicts {
        kept: kept.into_iter().collect(),
        replaced,
        found_by_size,
        ..conflicts
    })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod parallel_parity_tests {
    use super::*;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    #[test]
    fn sketches_read_parallel_matches_serial_and_loss_order() {
        let sources = Sources {
            features: &[],
            placements: &[],
            foot_origin: &BTreeSet::new(),
            points: &[],
            curves: &[],
            texts: &[],
            surfaces: &[],
            relations: &[],
            parameters: &[],
            owners: &[],
            companions: &[],
            pairs: &[],
            null_pairs: &[],
            groups: &[],
            annotation_frames: &[],
            presentation_frames: &[],
            recipe_records: &[],
            linear_tolerance: 1e-3,
        };
        let arena = DecodeArena::new();
        let policy = DecodePolicy::desktop();
        let (ctx_s, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let mut losses_s = Vec::new();
        let out_s = cadmpeg_core::parallelism::serially(|| read(&ctx_s, &sources, &mut losses_s))
            .expect("serial read");
        let (ctx_p, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let mut losses_p = Vec::new();
        let out_p = read(&ctx_p, &sources, &mut losses_p).expect("parallel read");
        assert_eq!(out_p.planar.len(), out_s.planar.len());
        assert_eq!(out_p.entities.len(), out_s.entities.len());
        assert_eq!(out_p.constraints.len(), out_s.constraints.len());
        assert_eq!(out_p.spatial.len(), out_s.spatial.len());
        assert_eq!(out_p.spatial_entities.len(), out_s.spatial_entities.len());
        assert_eq!(
            out_p.spatial_constraints.len(),
            out_s.spatial_constraints.len()
        );
        assert_eq!(losses_p, losses_s);
    }
}

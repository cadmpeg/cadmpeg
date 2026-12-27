// SPDX-License-Identifier: Apache-2.0
//! The STEP writer with the measured roles of the shells of solid regions.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_codec_step::{RegionShells, ShellRoles, StepCodec, StepWriteOptions};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDemand, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    target::ResolvedWrite, EditSupport, EncodeInput, EncoderBackend, ExportBody,
};
use cadmpeg_ir::codec::FormatId;
use cadmpeg_ir::ids::{BodyId, RegionId, ShellId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::topology::shell_volume::turn_about;
use cadmpeg_ir::topology::{Body, BodyKind, Region};
use cadmpeg_ir::CadIr;
use cadmpeg_measure::reason::UnavailableReason;
use cadmpeg_measure::report::BodyMeasures;
use cadmpeg_measure::value::{Quantity, Reading};
use cadmpeg_measure::{
    state_document, MeasureError, MeasureInput, MeasureOptions, Measurer, Selection, WorkProfile,
};
use cadmpeg_tessellate::{Options as TessellateOptions, Tessellator};

pub(crate) struct StepWriter;

impl EncoderBackend for StepWriter {
    const FORMAT: FormatId = <StepCodec as EncoderBackend>::FORMAT;
    const NAME: &'static str = StepCodec::NAME;
    const DEMAND: DecodeDemand = StepCodec::DEMAND;
    const REUSES_SOURCE: bool = StepCodec::REUSES_SOURCE;
    const EDIT_SUPPORT: EditSupport = StepCodec::EDIT_SUPPORT;
    const COMPARES_UNEDITED: bool = StepCodec::COMPARES_UNEDITED;
    const APPLIES_DEACTIVATION: bool = StepCodec::APPLIES_DEACTIVATION;
    const DEFINITION_PER_FILE: bool = StepCodec::DEFINITION_PER_FILE;
    type Target = <StepCodec as EncoderBackend>::Target;
    const TARGET: Self::Target = StepCodec::TARGET;

    fn plan_resolved(
        &self,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        input: EncodeInput<'_>,
        target: ResolvedWrite<'_>,
    ) -> Result<ExportBody, CodecError> {
        StepCodec {
            options: StepWriteOptions {
                region_shells: region_shells(input.ir),
                ..StepWriteOptions::default()
            },
        }
        .plan_resolved(ctx, token, input, target)
    }
}

fn region_shells(ir: &CadIr) -> Vec<RegionShells> {
    let several: Vec<&Region> = ir
        .geometry
        .regions
        .iter()
        .filter(|region| region.stated_shells().nth(1).is_some())
        .collect();
    if several.is_empty() {
        return Vec::new();
    }
    let solid_bodies: BTreeSet<&BodyId> = ir
        .geometry
        .bodies
        .iter()
        .filter(|body| body.kind == BodyKind::Solid)
        .map(|body| &body.id)
        .collect();
    let children = ir.geometry.child_lists();
    let regions: Vec<(&Region, &[ShellId])> = several
        .into_iter()
        .filter(|region| solid_bodies.contains(&region.body))
        .filter_map(|region| Some((region, children.complete_shells(region)?)))
        .collect();
    if regions.is_empty() {
        return Vec::new();
    }
    let measured = measure_shells(ir, regions.iter().flat_map(|(_, shells)| *shells));
    let mut meshes = ShellMeshes::new(ir);
    regions
        .into_iter()
        .map(|(region, shells)| {
            let roles = match &measured {
                Ok(measured) => roles(shells, measured, &mut meshes),
                Err(error) => Err(format!("the shells were not measured: {error}")),
            };
            RegionShells {
                region: region.id.clone(),
                roles: roles.unwrap_or_else(ShellRoles::Undecided),
            }
        })
        .collect()
}

const CHORD_RATIO: f64 = 1e-2;
const MIN_CHORD: f64 = 1e-6;
const INSIDE_TURN: f64 = 0.75;
const OUTSIDE_TURN: f64 = 0.25;

type ShellMesh = (Vec<[Point3; 3]>, Point3);

struct ShellMeshes<'ir> {
    ir: &'ir CadIr,
    tessellator: Tessellator<'ir>,
    cache: BTreeMap<ShellId, Option<ShellMesh>>,
}

impl<'ir> ShellMeshes<'ir> {
    fn new(ir: &'ir CadIr) -> Self {
        Self {
            ir,
            tessellator: Tessellator::new(ir, TessellateOptions::default()),
            cache: BTreeMap::new(),
        }
    }

    fn get(&mut self, id: &ShellId, bounds: Option<(Point3, Point3)>) -> Option<&ShellMesh> {
        if !self.cache.contains_key(id) {
            let built = self.build(id, bounds);
            self.cache.insert(id.clone(), built);
        }
        self.cache.get(id).and_then(Option::as_ref)
    }

    fn build(&mut self, id: &ShellId, bounds: Option<(Point3, Point3)>) -> Option<ShellMesh> {
        let diag = bounds.map_or(1.0, |(min, max)| {
            let (dx, dy, dz) = (max.x - min.x, max.y - min.y, max.z - min.z);
            (dx * dx + dy * dy + dz * dz).sqrt().max(1.0)
        });
        self.tessellator.set_options(TessellateOptions {
            chord: (diag * CHORD_RATIO).max(MIN_CHORD),
            ..TessellateOptions::default()
        });
        let faces: Vec<_> = self
            .ir
            .geometry
            .faces
            .iter()
            .filter(|face| &face.shell == id)
            .map(|face| &face.id)
            .collect();
        if faces.is_empty() {
            return None;
        }
        let mut triangles = Vec::new();
        let mut largest: Option<(f64, Point3)> = None;
        for meshed in self.tessellator.faces(&faces) {
            let mesh = meshed.ok()?;
            for [a, b, c] in mesh.triangles {
                let (pa, pb, pc) = (mesh.positions[a], mesh.positions[b], mesh.positions[c]);
                let area = pb.vector_from(pa).cross(pc.vector_from(pa)).norm();
                if largest.is_none_or(|(best, _)| area > best) {
                    largest = Some((
                        area,
                        Point3::new(
                            (pa.x + pb.x + pc.x) / 3.0,
                            (pa.y + pb.y + pc.y) / 3.0,
                            (pa.z + pb.z + pc.z) / 3.0,
                        ),
                    ));
                }
                triangles.push([pa, pb, pc]);
            }
        }
        Some((triangles, largest?.1))
    }

    fn encloses(
        &mut self,
        outer_id: &ShellId,
        outer: &MeasuredShell,
        inner_id: &ShellId,
        inner: &MeasuredShell,
    ) -> Option<bool> {
        let point = self.get(inner_id, Some((inner.min, inner.max)))?.1;
        let triangles = &self.get(outer_id, Some((outer.min, outer.max)))?.0;
        let turns: f64 = triangles.iter().map(|&tri| turn_about(tri, point)).sum();
        let mag = turns.abs();
        if mag > INSIDE_TURN {
            Some(true)
        } else if mag < OUTSIDE_TURN {
            Some(false)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone)]
struct UncertainShell {
    reason: String,
    bounds: Option<[Point3; 2]>,
}

impl From<String> for UncertainShell {
    fn from(reason: String) -> Self {
        Self {
            reason,
            bounds: None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct MeasuredShell {
    positive: bool,
    min: Point3,
    max: Point3,
}

impl MeasuredShell {
    fn of(row: &BodyMeasures) -> Result<Self, UncertainShell> {
        let (volume, error) = match row.volume() {
            Some(Quantity::Measured(volume)) => (
                volume.value().value.get(),
                volume.numeric_error().get() + volume.model_uncertainty().get(),
            ),
            Some(Quantity::Unavailable(volume))
                if volume.reason() == UnavailableReason::VolumeOrientationConflict
                    && *row.orientation().consistent() == Some(true) =>
            {
                volume
                    .candidates()
                    .iter()
                    .find(|candidate| candidate.reading() == Reading::FaceSense)
                    .map(|candidate| {
                        (
                            candidate.value().value.get(),
                            candidate.numeric_error().get() + candidate.model_uncertainty().get(),
                        )
                    })
                    .ok_or_else(|| volume.message().to_owned())?
            }
            Some(Quantity::Unavailable(volume)) => {
                let bounds = match row.bbox() {
                    Quantity::Measured(bbox)
                        if volume.reason() == UnavailableReason::AggregateMemberUnavailable =>
                    {
                        Some([bbox.value().min.get(), bbox.value().max.get()])
                    }
                    _ => None,
                };
                return Err(UncertainShell {
                    reason: volume.message().to_owned(),
                    bounds,
                });
            }
            None => return Err("it has no face".to_owned().into()),
        };
        if volume.abs() <= error {
            return Err(format!("its volume {volume} mm³ is within its error {error} mm³").into());
        }
        let bbox = match row.bbox() {
            Quantity::Measured(bbox) => bbox.value(),
            Quantity::Unavailable(bbox) => return Err(bbox.message().to_owned().into()),
        };
        Ok(Self {
            positive: volume > 0.0,
            min: bbox.min.get(),
            max: bbox.max.get(),
        })
    }

    fn contains(&self, other: &Self) -> bool {
        self.min.x <= other.min.x
            && self.min.y <= other.min.y
            && self.min.z <= other.min.z
            && self.max.x >= other.max.x
            && self.max.y >= other.max.y
            && self.max.z >= other.max.z
    }

    fn box_volume(&self) -> f64 {
        (self.max.x - self.min.x) * (self.max.y - self.min.y) * (self.max.z - self.min.z)
    }
}

fn measure_shells<'ir>(
    ir: &CadIr,
    shells: impl Iterator<Item = &'ir ShellId>,
) -> Result<BTreeMap<&'ir ShellId, Result<MeasuredShell, UncertainShell>>, MeasureError> {
    let mut records = ir.geometry.clone();
    records.bodies.clear();
    records.regions.clear();
    let mut owners = BTreeMap::new();
    for (index, shell) in shells.enumerate() {
        let body = BodyId::compose(
            &cadmpeg_ir::identity_namespace!("cadir", "shell-roles", "body"),
            index,
        );
        let region = RegionId::compose(
            &cadmpeg_ir::identity_namespace!("cadir", "shell-roles", "region"),
            index,
        );
        records.regions.push(Region::new(
            region.clone(),
            body.clone(),
            vec![shell.clone()],
        ));
        records
            .bodies
            .push(Body::new(body.clone(), BodyKind::Solid));
        owners.insert(shell, (body, region));
    }
    for shell in &mut records.shells {
        if let Some((_, region)) = owners.get(&shell.id) {
            shell.region = region.clone();
        }
    }
    let document = state_document(ir, records);
    let arena = DecodeArena::new();
    let ctx = DecodeContext::for_loaded_input(&arena, &DecodePolicy::service(), 0)?;
    let input = MeasureInput {
        ir: &document,
        fidelity: None,
        geometry_transferred: true,
    };
    let options = MeasureOptions {
        work: WorkProfile::Service,
        ..MeasureOptions::default()
    };
    let report = Measurer::new(input, options).measure(&ctx, &Selection::default())?;
    ctx.finish_session()?;
    let rows: BTreeMap<&str, &BodyMeasures> = report
        .bodies()
        .iter()
        .map(|row| (row.body().as_str(), row))
        .collect();
    Ok(owners
        .into_iter()
        .filter_map(|(shell, (body, _))| Some((shell, MeasuredShell::of(rows.get(body.as_str())?))))
        .collect())
}

fn roles(
    shells: &[ShellId],
    measured: &BTreeMap<&ShellId, Result<MeasuredShell, UncertainShell>>,
    meshes: &mut ShellMeshes<'_>,
) -> Result<ShellRoles, String> {
    if let Some(solid) = around_every_void(shells, measured) {
        return Ok(ShellRoles::Solids(vec![solid]));
    }
    let mut outer = Vec::new();
    let mut voids = Vec::new();
    for id in shells {
        match measured.get(id) {
            Some(Ok(shell)) if shell.positive => outer.push((shell, vec![id.clone()])),
            Some(Ok(shell)) => voids.push((id, shell)),
            Some(Err(uncertain)) => {
                return Err(format!(
                    "shell {id} has no certain sign: {}",
                    uncertain.reason
                ))
            }
            None => return Err(format!("shell {id} was not measured")),
        }
    }
    if outer.is_empty() {
        return Err("no shell has a positive volume".to_owned());
    }
    if let Some((inner, around)) = unseparated(&outer, &voids, meshes) {
        return Err(format!(
            "shell {inner} of positive volume lies in the box of shell {around} of positive volume, and no cavity shell separates them"
        ));
    }
    let mut assumed = Vec::new();
    for (id, void) in voids {
        let mut containers = Vec::new();
        for (shell, solid) in &mut outer {
            if shell.contains(void) && meshes.encloses(&solid[0], shell, id, void) != Some(false) {
                containers.push((*shell, solid));
            }
        }
        containers.sort_by(|(a, _), (b, _)| a.box_volume().total_cmp(&b.box_volume()));
        match containers.as_mut_slice() {
            [] => {
                return Err(format!(
                    "no shell of positive volume contains the cavity shell {id}"
                ))
            }
            [(first, _), (second, _), ..] if first.box_volume() >= second.box_volume() => {
                return Err(format!(
                    "two shells of positive volume with equal boxes contain the cavity shell {id}"
                ))
            }
            [(_, solid), others @ ..] => {
                if !others.is_empty() {
                    assumed.push(format!(
                        "cavity shell {id} lies in the boxes of {} shells of positive volume and was given to the smallest",
                        others.len() + 1
                    ));
                }
                solid.push(id.clone());
            }
        }
    }
    let solids = outer.into_iter().map(|(_, solid)| solid).collect();
    Ok(if assumed.is_empty() {
        ShellRoles::Solids(solids)
    } else {
        ShellRoles::AssumedVoids {
            solids,
            reason: assumed.join("; "),
        }
    })
}

fn around_every_void(
    shells: &[ShellId],
    measured: &BTreeMap<&ShellId, Result<MeasuredShell, UncertainShell>>,
) -> Option<Vec<ShellId>> {
    let mut around = None;
    let mut voids = Vec::new();
    for id in shells {
        match measured.get(id)? {
            Ok(shell) if shell.positive => return None,
            Ok(shell) => voids.push((id, shell)),
            Err(uncertain) => {
                let [min, max] = uncertain.bounds?;
                let shell = MeasuredShell {
                    positive: true,
                    min,
                    max,
                };
                if around.replace((id, shell)).is_some() {
                    return None;
                }
            }
        }
    }
    let (id, shell) = around?;
    (!voids.is_empty() && voids.iter().all(|(_, void)| shell.contains(void))).then(|| {
        std::iter::once(id)
            .chain(voids.into_iter().map(|(void, _)| void))
            .cloned()
            .collect()
    })
}

fn unseparated<'a>(
    outer: &'a [(&MeasuredShell, Vec<ShellId>)],
    voids: &[(&ShellId, &MeasuredShell)],
    meshes: &mut ShellMeshes<'_>,
) -> Option<(&'a ShellId, &'a ShellId)> {
    for (index, (inner, inner_ids)) in outer.iter().enumerate() {
        let inner_id = inner_ids.first()?;
        for (other, (shell, around_ids)) in outer.iter().enumerate() {
            if other == index || !shell.contains(inner) {
                continue;
            }
            let around_id = around_ids.first()?;
            if meshes.encloses(around_id, shell, inner_id, inner) == Some(false) {
                continue;
            }
            let separated = voids.iter().any(|(void_id, void)| {
                shell.contains(void)
                    && void.contains(inner)
                    && meshes.encloses(around_id, shell, void_id, void) != Some(false)
                    && meshes.encloses(void_id, void, inner_id, inner) != Some(false)
            });
            if !separated {
                return Some((inner_id, around_id));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests;

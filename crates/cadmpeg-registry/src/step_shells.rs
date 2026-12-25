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
use cadmpeg_ir::topology::{Body, BodyKind, Region};
use cadmpeg_ir::CadIr;
use cadmpeg_measure::reason::UnavailableReason;
use cadmpeg_measure::report::BodyMeasures;
use cadmpeg_measure::value::{Quantity, Reading};
use cadmpeg_measure::{
    state_document, MeasureError, MeasureInput, MeasureOptions, Measurer, Selection, WorkProfile,
};

/// [`StepCodec`] with [`StepWriteOptions::region_shells`] measured from the
/// document it writes.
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

/// The shell roles of each solid region of `ir` that states every child and
/// more than one shell.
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
    regions
        .into_iter()
        .map(|(region, shells)| {
            let roles = match &measured {
                Ok(measured) => roles(shells, measured),
                Err(error) => Err(format!("the shells were not measured: {error}")),
            };
            RegionShells {
                region: region.id.clone(),
                roles: roles.unwrap_or_else(ShellRoles::Undecided),
            }
        })
        .collect()
}

/// A shell without a role of its own.
#[derive(Debug, Clone)]
struct UncertainShell {
    reason: String,
    /// The box of the shell, `min` and `max`, where the shell is closed and
    /// only the volume of a member is missing.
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

/// A closed shell whose volume has a certain sign.
#[derive(Debug, Clone, Copy)]
struct MeasuredShell {
    /// Whether the shell bounds material, and not a cavity.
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
            // The measured body states its shell as the outer one. With every
            // face orientation consistent, only a negative volume conflicts.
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

/// Measures each shell as the one shell of a body of its own, so the order of
/// a region's shells gives no shell a role.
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
        records.bodies.push(Body {
            id: body.clone(),
            kind: BodyKind::Solid,
            transform: None,
            name: None,
            color: None,
            visible: None,
            unstated: None,
        });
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

/// The solids that `shells` bound, each its outer shell and then its voids, or
/// why their roles are not certain.
fn roles(
    shells: &[ShellId],
    measured: &BTreeMap<&ShellId, Result<MeasuredShell, UncertainShell>>,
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
    if let Some((inner, around)) = unseparated(&outer, &voids) {
        return Err(format!(
            "shell {inner} of positive volume lies in the box of shell {around} of positive volume, and no cavity shell separates them"
        ));
    }
    let mut assumed = Vec::new();
    for (id, void) in voids {
        let mut containers: Vec<_> = outer
            .iter_mut()
            .filter(|(shell, _)| shell.contains(void))
            .collect();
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

/// The one uncertain shell of `shells` and then every other shell, where each
/// other shell has a negative volume and lies in its box. A cavity lies in a
/// solid, so the uncertain shell is the outer one.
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

/// A shell of positive volume in the box of another one with no cavity shell
/// between them, and that other shell. The inner one can be a cavity whose
/// faces are stated outward.
fn unseparated<'a>(
    outer: &'a [(&MeasuredShell, Vec<ShellId>)],
    voids: &[(&ShellId, &MeasuredShell)],
) -> Option<(&'a ShellId, &'a ShellId)> {
    let separated = |shell: &MeasuredShell, inner: &MeasuredShell| {
        voids
            .iter()
            .any(|(_, void)| shell.contains(void) && void.contains(inner))
    };
    outer
        .iter()
        .enumerate()
        .find_map(|(index, (inner, inner_ids))| {
            let (_, (_, around_ids)) = outer.iter().enumerate().find(|(other, (shell, _))| {
                *other != index && shell.contains(inner) && !separated(shell, inner)
            })?;
            Some((inner_ids.first()?, around_ids.first()?))
        })
}

#[cfg(test)]
mod tests;

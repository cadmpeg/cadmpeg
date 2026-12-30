// SPDX-License-Identifier: Apache-2.0
//! Exact location identity independent of affine arithmetic.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::transform::Transform;

use super::{location_transform_error, transform_power, Tables, TextLocation};

// resource-cap: MAX_LOCATION_TERMS = 4
const MAX_LOCATION_TERMS: usize = 65_536;
// resource-cap: MAX_LOCATION_WORK = 4
const MAX_LOCATION_WORK: usize = 16_777_216;

#[derive(Debug)]
/// Failure or local bound while normalizing OCCT location chains.
pub enum LocationIdentityError {
    /// Bounded variant.
    Bounded,
    /// Decode variant.
    Decode(CodecError),
}

impl From<CodecError> for LocationIdentityError {
    fn from(error: CodecError) -> Self {
        Self::Decode(error)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
/// Canonical reduced word representing an OCCT location chain.
pub struct LocationIdentity(Vec<(usize, i64)>);

impl LocationIdentity {
    /// Returns the identity location word.
    pub fn identity() -> Self {
        Self(Vec::new())
    }

    /// Returns the number of collapsed `(location, power)` terms in this word.
    pub fn term_count(&self) -> usize {
        self.0.len()
    }

    /// Removes exact-identity elementary location datums and collapses adjacent powers.
    pub fn without_identity_datums(&self, locations: &[TextLocation]) -> Option<Self> {
        let mut terms: Vec<(usize, i64)> = Vec::new();
        for &(datum, power) in &self.0 {
            let is_identity = datum
                .checked_sub(1)
                .and_then(|index| locations.get(index))
                .is_some_and(|location| {
                    location
                        .transform
                        .rows()
                        .into_iter()
                        .flatten()
                        .zip(Transform::identity().rows().into_iter().flatten())
                        .all(|(left, right)| left == right)
                });
            if is_identity {
                continue;
            }
            if let Some(last) = terms.last_mut().filter(|last| last.0 == datum) {
                let sum = last.1.checked_add(power)?;
                if sum == 0 {
                    terms.pop();
                } else {
                    last.1 = sum;
                }
            } else {
                terms.push((datum, power));
            }
        }
        Some(Self(terms))
    }

    /// Evaluates the affine transform represented by this location word.
    pub fn transform(&self, locations: &[TextLocation]) -> Result<Transform, CodecError> {
        let mut result = Transform::identity();
        for &(datum, power) in &self.0 {
            let location = datum
                .checked_sub(1)
                .and_then(|index| locations.get(index))
                .ok_or_else(|| CodecError::Malformed("missing elementary location datum".into()))?;
            let powered = transform_power(location.transform, power)?;
            result = result.compose(powered).map_err(location_transform_error)?;
        }
        Ok(result)
    }

    /// Composes `self` with `other` under the default location work budget.
    pub fn compose(
        &self,
        ctx: &DecodeContext<'_>,
        other: &Self,
    ) -> Result<Self, LocationIdentityError> {
        self.compose_bounded(ctx, other, &WorkBudget::new(MAX_LOCATION_WORK))
    }

    fn compose_bounded(
        &self,
        ctx: &DecodeContext<'_>,
        other: &Self,
        work: &WorkBudget,
    ) -> Result<Self, LocationIdentityError> {
        let count = self
            .0
            .len()
            .checked_add(other.0.len())
            .ok_or(LocationIdentityError::Bounded)?;
        charge(work, count)?;
        let mut terms = ctx.alloc_filled(count, (0_usize, 0_i64), "freecad_location_identity")?;
        let mut used: usize = 0;
        for &(datum, power) in self.0.iter().chain(&other.0) {
            if let Some(last) = used
                .checked_sub(1)
                .and_then(|index| terms.get_mut(index))
                .filter(|last| last.0 == datum)
            {
                let sum = last
                    .1
                    .checked_add(power)
                    .ok_or(LocationIdentityError::Bounded)?;
                if sum == 0 {
                    used = used.checked_sub(1).ok_or(LocationIdentityError::Bounded)?;
                } else {
                    last.1 = sum;
                }
            } else {
                if used == MAX_LOCATION_TERMS {
                    return Err(LocationIdentityError::Bounded);
                }
                let slot = terms.get_mut(used).ok_or(LocationIdentityError::Bounded)?;
                *slot = (datum, power);
                used = used.checked_add(1).ok_or(LocationIdentityError::Bounded)?;
            }
        }
        terms.truncate(used);
        Ok(Self(terms))
    }

    fn power(
        &self,
        ctx: &DecodeContext<'_>,
        power: i64,
        work: &WorkBudget,
    ) -> Result<Self, LocationIdentityError> {
        if power == 0 || self.0.is_empty() {
            return Ok(Self::identity());
        }
        if let [(datum, exponent)] = self.0.as_slice() {
            charge(work, 1)?;
            let exponent = exponent
                .checked_mul(power)
                .ok_or(LocationIdentityError::Bounded)?;
            return Ok(Self(ctx.alloc_filled(
                1,
                (*datum, exponent),
                "freecad_location_power",
            )?));
        }
        charge(work, self.0.len())?;
        let mut factor = ctx.alloc_filled(self.0.len(), (0, 0), "freecad_location_power")?;
        for (target, &(datum, exponent)) in factor.iter_mut().zip(&self.0) {
            *target = (
                datum,
                if power < 0 {
                    exponent
                        .checked_neg()
                        .ok_or(LocationIdentityError::Bounded)?
                } else {
                    exponent
                },
            );
        }
        if power < 0 {
            factor.reverse();
        }
        let mut factor = Self(factor);
        let mut result = Self::identity();
        let mut remaining = power.unsigned_abs();
        while remaining != 0 {
            if remaining & 1 != 0 {
                result = result.compose_bounded(ctx, &factor, work)?;
            }
            remaining >>= 1;
            if remaining != 0 {
                factor = factor.compose_bounded(ctx, &factor, work)?;
            }
        }
        Ok(result)
    }
}

impl Tables<'_> {
    /// Computes canonical location identities for every entry in `locations`.
    pub fn location_identities(
        &self,
        ctx: &DecodeContext<'_>,
    ) -> Result<Vec<LocationIdentity>, LocationIdentityError> {
        identities(ctx, self.locations)
    }
}

fn identities(
    ctx: &DecodeContext<'_>,
    locations: &[TextLocation],
) -> Result<Vec<LocationIdentity>, LocationIdentityError> {
    let allowance = locations
        .len()
        .checked_mul(1024)
        .ok_or(LocationIdentityError::Bounded)?
        .max(MAX_LOCATION_WORK);
    let work = WorkBudget::new(allowance);
    let count = locations
        .len()
        .checked_add(1)
        .ok_or(LocationIdentityError::Bounded)?;
    charge(&work, count)?;
    let mut result = ctx.alloc_filled(count, LocationIdentity::identity(), "freecad_locations")?;
    for (position, location) in locations.iter().enumerate() {
        let index = position
            .checked_add(1)
            .ok_or(LocationIdentityError::Bounded)?;
        if location.factors.is_empty() {
            result[index] =
                LocationIdentity(ctx.alloc_filled(1, (index, 1), "freecad_location_datum")?);
        } else {
            let mut identity = LocationIdentity::identity();
            for factor in &location.factors {
                charge(&work, 1)?;
                if factor.location == 0 || factor.location >= index {
                    return Err(CodecError::Malformed(
                        "location factor must refer to an earlier nonzero location".into(),
                    )
                    .into());
                }
                let powered = result[factor.location].power(ctx, factor.power, &work)?;
                identity = powered.compose_bounded(ctx, &identity, &work)?;
            }
            result[index] = identity;
        }
    }
    Ok(result)
}

fn charge(work: &WorkBudget, count: usize) -> Result<(), LocationIdentityError> {
    if work.charge_by(count) {
        Ok(())
    } else {
        Err(LocationIdentityError::Bounded)
    }
}

#[cfg(test)]
mod tests;

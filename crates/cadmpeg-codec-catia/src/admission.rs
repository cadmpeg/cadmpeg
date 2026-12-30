// SPDX-License-Identifier: Apache-2.0
//! Entity accounting of a decode family and of its trial transfers.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

pub(crate) struct FamilyEntityAdmission<'a, 'b> {
    ctx: &'a DecodeContext<'b>,
    admitted: u64,
    /// In a trial, the entities of the model that the trial extends.
    trial_base: Option<u64>,
}

impl<'a, 'b> FamilyEntityAdmission<'a, 'b> {
    pub(crate) fn new(ctx: &'a DecodeContext<'b>) -> Self {
        Self {
            ctx,
            admitted: 0,
            trial_base: None,
        }
    }

    pub(crate) fn context(&self) -> &DecodeContext<'b> {
        self.ctx
    }

    pub(crate) fn charge(&mut self) -> Result<(), CodecError> {
        self.charge_count(1, "admit CATIA family model entity")
    }

    pub(crate) fn charge_count(
        &mut self,
        count: u64,
        operation: &'static str,
    ) -> Result<(), CodecError> {
        if let Some(base) = self.trial_base {
            let limit = self.ctx.policy().limits.max_entities;
            let Some(used) = base.checked_add(self.admitted) else {
                return Err(CodecError::malformed(
                    "CATIA trial entity count overflows u64",
                ));
            };
            if limit.checked_sub(used).is_none_or(|left| count > left) {
                self.ctx.charge_entities(self.admitted, operation)?;
                self.ctx.charge_entities(count, operation)?;
            }
        } else {
            self.ctx.charge_entities(count, operation)?;
        }
        self.admitted = self
            .admitted
            .checked_add(count)
            .ok_or_else(|| CodecError::malformed("CATIA family entity count overflows u64"))?;
        Ok(())
    }

    /// Runs a transfer that can be refused. Only a kept transfer is charged.
    pub(crate) fn attempt<T>(
        &mut self,
        transfer: impl FnOnce(&mut Self) -> Result<Option<T>, CodecError>,
    ) -> Result<Option<T>, CodecError> {
        let trial_base = self
            .trial_base
            .unwrap_or(0)
            .checked_add(self.admitted)
            .ok_or_else(|| CodecError::malformed("CATIA trial entity count overflows u64"))?;
        let mut trial = Self {
            trial_base: Some(trial_base),
            ..Self::new(self.ctx)
        };
        let kept = transfer(&mut trial)?;
        if kept.is_some() {
            self.charge_count(trial.admitted, "admit CATIA family topology")?;
        }
        Ok(kept)
    }

    pub(crate) fn admitted(&self) -> u64 {
        self.admitted
    }
}

#[cfg(test)]
mod tests {
    use super::FamilyEntityAdmission;
    use cadmpeg_core::CodecError;

    #[test]
    fn only_a_kept_transfer_is_charged() {
        crate::test_support::with_entity_limit(5, |ctx| {
            let mut admission = FamilyEntityAdmission::new(ctx);
            let mut transfer = |count, kept: bool| {
                admission.attempt(|trial| {
                    trial.charge_count(count, "test")?;
                    Ok(kept.then_some(()))
                })
            };
            assert_eq!(transfer(4, false).expect("within the limit"), None);
            assert_eq!(
                transfer(4, true).expect("the first is not charged"),
                Some(())
            );
            assert!(matches!(
                transfer(2, true),
                Err(CodecError::ResourceLimit(_))
            ));
            assert_eq!(admission.admitted(), 4);
        });
        crate::test_support::with_entity_limit(5, |ctx| {
            let refused = FamilyEntityAdmission::new(ctx)
                .attempt(|trial| trial.charge_count(6, "test").map(|()| None::<()>));
            assert!(matches!(refused, Err(CodecError::ResourceLimit(_))));
        });
    }
}

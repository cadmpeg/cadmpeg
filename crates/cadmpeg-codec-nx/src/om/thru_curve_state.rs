// SPDX-License-Identifier: Apache-2.0
//! Member-count-dependent `THRU_CURVE` branch states.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::branch_items::BranchItems;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ThruCurveBranchItems<T> {
    Standard(BranchItems<T>),
    Extended {
        members: [T; 4],
        values: [[u8; 4]; 2],
    },
}

impl<T> ThruCurveBranchItems<T> {
    pub(crate) fn from_parts(members: Vec<T>, lane: &[u8]) -> Result<Self, &'static str> {
        if lane.len().checked_sub(4) == Some(members.len()) && lane.iter().all(|&byte| byte == 0) {
            return BranchItems::new(members).map(Self::Standard);
        }
        if let [0, 0, 0, 0, 1, 5, a, b, c, d, 1, 5, e, f, g, h, 0, 0] = lane {
            let members = members
                .try_into()
                .map_err(|_| "state_lane extended form requires four members")?;
            return Ok(Self::Extended {
                members,
                values: [[*a, *b, *c, *d], [*e, *f, *g, *h]],
            });
        }
        Err("state_lane must be the member-count-sized zero lane or the four-member extended lane")
    }

    pub(crate) fn as_slice(&self) -> &[T] {
        match self {
            Self::Standard(members) => members.as_slice(),
            Self::Extended { members, .. } => members,
        }
    }

    pub(crate) fn declared_count(&self) -> u8 {
        match self {
            Self::Standard(members) => members.declared_count(),
            Self::Extended { .. } => 5,
        }
    }

    pub(super) fn state_lane_len(&self) -> usize {
        match self {
            Self::Standard(members) => [members.len(), 4_usize].into_iter().sum(),
            Self::Extended { .. } => 18,
        }
    }

    #[allow(clippy::many_single_char_names)]
    #[cfg(test)]
    pub(crate) fn state_lane(&self) -> Vec<u8> {
        match self {
            Self::Standard(members) => [0; 258][..members.len() + 4].to_vec(),
            Self::Extended {
                values: [[a, b, c, d], [e, f, g, h]],
                ..
            } => vec![0, 0, 0, 0, 1, 5, *a, *b, *c, *d, 1, 5, *e, *f, *g, *h, 0, 0],
        }
    }

    pub(super) fn map_indexed<U>(
        self,
        mut f: impl FnMut(usize, T) -> U,
    ) -> ThruCurveBranchItems<U> {
        match self {
            Self::Standard(members) => ThruCurveBranchItems::Standard(members.map_indexed(f)),
            Self::Extended { members, values } => {
                let [m0, m1, m2, m3] = members;
                ThruCurveBranchItems::Extended {
                    members: [f(0, m0), f(1, m1), f(2, m2), f(3, m3)],
                    values,
                }
            }
        }
    }
}

// SPDX-License-Identifier: Apache-2.0
//! Immutable source markers and lazy owner-specific coordinate rosters.

use std::cell::RefCell;
use std::collections::HashMap;

use crate::records::{SketchInputEntity, SketchInputKind};
use crate::resolved_features::sketch_lists::SketchRecordLists;

type OwnerRows<'a> = HashMap<Option<&'a str>, Vec<&'a SketchInputEntity>>;

fn has_coordinates(marker: &SketchInputEntity) -> bool {
    marker.coordinates_m.is_some()
        && matches!(
            marker.kind(),
            SketchInputKind::Point
                | SketchInputKind::ConstrainedPoint
                | SketchInputKind::LineOrCircle
                | SketchInputKind::Arc
        )
}

pub(in crate::resolved_features) struct CoordinateRosters<'lists, 'a> {
    markers: Vec<&'a SketchInputEntity>,
    lists: &'lists SketchRecordLists,
    by_offset: HashMap<u64, &'a SketchInputEntity>,
    rows: RefCell<[Option<OwnerRows<'a>>; 2]>,
}
impl<'lists, 'a> CoordinateRosters<'lists, 'a> {
    pub(in crate::resolved_features) fn new(
        markers: Vec<&'a SketchInputEntity>,
        lists: &'lists SketchRecordLists,
    ) -> Self {
        Self {
            by_offset: markers
                .iter()
                .map(|marker| (marker.offset(), *marker))
                .collect(),
            markers,
            lists,
            rows: RefCell::new([None, None]),
        }
    }

    /// The markers with coordinates on the two point records that the record of
    /// `curve` names ([`SketchRecordLists::curve_points`]).
    pub(in crate::resolved_features) fn stated_points(
        &self,
        payload: &[u8],
        curve: &SketchInputEntity,
    ) -> Option<[Option<&'a SketchInputEntity>; 2]> {
        let offset = usize::try_from(curve.offset()).ok()?;
        let points = self.lists.curve_points(payload, offset)?;
        Some(points.map(|point| {
            let marker = *self.by_offset.get(&u64::try_from(point?).ok()?)?;
            has_coordinates(marker).then_some(marker)
        }))
    }
}
impl<'a> std::ops::Deref for CoordinateRosters<'_, 'a> {
    type Target = [&'a SketchInputEntity];
    fn deref(&self) -> &Self::Target {
        &self.markers
    }
}
impl<'a, 'r> IntoIterator for &'r CoordinateRosters<'_, 'a> {
    type Item = &'r &'a SketchInputEntity;
    type IntoIter = std::slice::Iter<'r, &'a SketchInputEntity>;
    fn into_iter(self) -> Self::IntoIter {
        self.markers.iter()
    }
}

pub(in crate::resolved_features) trait CoordinateRosterSource<'a> {
    fn markers(&self) -> &[&'a SketchInputEntity];
    /// The ends that the record of `curve` states: both, or none where one of
    /// its point records gives no coordinates. `None` where the record states
    /// no ends.
    fn stated_ends(
        &self,
        payload: &[u8],
        curve: &SketchInputEntity,
    ) -> Option<Vec<&'a SketchInputEntity>>;
    fn with_roster<T>(
        &self,
        owner: &SketchInputEntity,
        complete: bool,
        read: impl FnOnce(&[&'a SketchInputEntity]) -> T,
    ) -> T;
}
impl<'a, S: AsRef<[&'a SketchInputEntity]> + ?Sized> CoordinateRosterSource<'a> for S {
    fn markers(&self) -> &[&'a SketchInputEntity] {
        self.as_ref()
    }
    fn stated_ends(&self, _: &[u8], _: &SketchInputEntity) -> Option<Vec<&'a SketchInputEntity>> {
        None
    }
    fn with_roster<T>(
        &self,
        owner: &SketchInputEntity,
        complete: bool,
        read: impl FnOnce(&[&'a SketchInputEntity]) -> T,
    ) -> T {
        let mut roster =
            super::collect_endpoint_markers(self.as_ref().iter().copied(), owner, |marker| {
                complete || has_coordinates(marker)
            });
        super::sort_endpoint_markers(&mut roster);
        read(&roster)
    }
}
impl<'a> CoordinateRosterSource<'a> for CoordinateRosters<'_, 'a> {
    fn markers(&self) -> &[&'a SketchInputEntity] {
        &self.markers
    }
    fn stated_ends(
        &self,
        payload: &[u8],
        curve: &SketchInputEntity,
    ) -> Option<Vec<&'a SketchInputEntity>> {
        Some(match self.stated_points(payload, curve)? {
            [Some(first), Some(second)] => vec![first, second],
            _ => Vec::new(),
        })
    }
    fn with_roster<T>(
        &self,
        owner: &SketchInputEntity,
        complete: bool,
        read: impl FnOnce(&[&'a SketchInputEntity]) -> T,
    ) -> T {
        let mut rows = self.rows.borrow_mut();
        let index = usize::from(complete);
        let owners = rows[index].get_or_insert_with(|| {
            let mut owners: OwnerRows<'a> = HashMap::new();
            for &marker in self.markers.iter() {
                if !complete && !has_coordinates(marker) {
                    continue;
                }
                owners
                    .entry(marker.feature_ref.as_deref())
                    .or_default()
                    .push(marker);
            }
            for roster in owners.values_mut() {
                super::sort_endpoint_markers(roster);
            }
            owners
        });
        let roster = owners.get(&owner.feature_ref.as_deref());
        read(roster.map_or(&[], Vec::as_slice))
    }
}

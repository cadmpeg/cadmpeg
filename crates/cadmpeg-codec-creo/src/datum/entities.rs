// SPDX-License-Identifier: Apache-2.0
//! Feature-owned datum entities in `ActEntity`.

use super::definitions::{packed, Cursor};
use cadmpeg_core::decode::exactly_one;
use cadmpeg_core::bytes::find_iter;

const GROUP: &[u8] = b"\xe2";
const COORDINATE_SYSTEM: u32 = 18;

fn name(c: &mut Cursor<'_>) -> Option<()> {
    let n = c.0.unread().iter().take(256).position(|b| *b == 0)?;
    let text = c.0.take(n)?;
    (!text.is_empty() && !text.iter().any(u8::is_ascii_control)).then_some(())?;
    c.expect(b"\0")
}

fn point(c: &mut Cursor<'_>, owner: u32) -> Option<(u32, [f64; 3])> {
    let entity = c.number()?;
    c.expect(b"\x01\xe2\x02")?;
    c.class()?;
    c.number()?;
    let p = c.scalars()?;
    c.expect(b"\xf6")?;
    (c.number()? == owner).then_some(())?;
    c.expect(b"\xe3\x21")?;
    name(c)?;
    c.expect(b"\x01\x00\x18\xe5")?;
    c.class()?;
    (c.number()? == owner).then_some(())?;
    c.expect(b"\x10\x10\xe2\x10")?;
    Some((entity, p))
}

fn point_group(body: &[u8], owner: u32) -> Option<Vec<(u32, [f64; 3])>> {
    let mut c = Cursor::new(body);
    c.expect(b"\xe2")?;
    (c.number()? == owner).then_some(())?;
    c.expect(b"\xf6")?;
    c.number()?;
    c.class()?;
    c.expect(b"\xe3")?;
    let mut points = vec![point(&mut c, owner)?];
    while !matches!(c.peek()?, 0xf2 | 0xf4) {
        (points.len() < 4096).then_some(())?;
        crate::psb::framing(&mut c.0)?;
        c.class()?;
        c.expect(b"\xe3")?;
        let p = point(&mut c, owner)?;
        (!points.iter().any(|(id, _)| *id == p.0)).then_some(())?;
        points.push(p);
    }
    Some(points)
}

pub(crate) fn points(body: &[u8], owner: u32) -> Option<Vec<(u32, [f64; 3])>> {
    let mut mark = vec![0xe2];
    mark.extend(packed(owner)?);
    mark.push(0xf6);
    let at = exactly_one(find_iter(body, &mark))?;
    point_group(body.get(at..)?, owner)
}

#[derive(Debug)]
pub(crate) struct CoordinateSystem {
    pub feature: u32,
    pub values: Option<[f64; 12]>,
}

fn named_coordinate_system(body: &[u8]) -> Option<CoordinateSystem> {
    let mut c = Cursor::new(body);
    c.expect(b"\xe3\xe0\x01id\0")?;
    c.number()?;
    c.expect(b"\xe0\x01type\0")?;
    (c.number()? == COORDINATE_SYSTEM).then_some(())?;
    c.expect(b"\xe0\x00gen_info\0\xe2")?;
    for label in [
        b"\xe0\x01color\0".as_slice(),
        b"\xe0\x01sys_type\0",
        b"\xe0\x01ref_csys_type\0",
    ] {
        c.expect(label)?;
        crate::psb::framing(&mut c.0)?;
        c.nullable()?;
    }
    c.expect(b"\xe0\x02radius\0")?;
    c.scalars::<1>()?;
    c.expect(b"\xe0\x02local_sys\0")?;
    let end =
        c.0.unread()
            .windows(b"\xe0\x02length\0".len())
            .position(|b| b == b"\xe0\x02length\0")?;
    (end <= 111).then_some(())?;
    let field = c.0.take(end)?;
    let mut matrix = Cursor::new(field);
    let values = (|| {
        matrix.expect(b"\xf9\x04\x03")?;
        let values = matrix.scalars()?;
        (matrix.0.remaining() == 0).then_some(values)
    })();
    c.expect(b"\xe0\x02length\0")?;
    c.scalars::<1>()?;
    c.expect(b"\xe0\x01disp_flags\0")?;
    crate::psb::framing(&mut c.0)?;
    c.nullable()?;
    c.expect(b"\xe0\x01feat_id\0")?;
    Some(CoordinateSystem {
        feature: c.number()?,
        values,
    })
}

fn positional_coordinate_system(body: &[u8]) -> Option<CoordinateSystem> {
    let mut c = Cursor::new(body);
    let feature = group_head(&mut c)?;
    c.class()?;
    c.expect(b"\xe3")?;
    c.number()?;
    (c.number()? == COORDINATE_SYSTEM).then_some(())?;
    c.expect(b"\xe2")?;
    for _ in 0..3 {
        crate::psb::framing(&mut c.0)?;
        c.class()?;
        c.nullable()?;
    }
    c.scalars::<1>()?;
    let values = c.scalars()?;
    c.scalars::<1>()?;
    crate::psb::framing(&mut c.0)?;
    c.nullable()?;
    (c.number()? == feature).then_some(CoordinateSystem {
        feature,
        values: Some(values),
    })
}

pub(crate) fn coordinate_systems(body: &[u8]) -> Vec<CoordinateSystem> {
    const LABEL: &[u8] = b"\xe0\x00entity_ptr(coord_sys)\0";
    find_iter(body, GROUP)
        .filter_map(|at| {
            let body = body.get(at..)?;
            let mut c = Cursor::new(body);
            let owner = group_head(&mut c)?;
            if c.peek() == Some(0xe0) {
                c.expect(LABEL)?;
                let record = named_coordinate_system(c.0.unread())?;
                (record.feature == owner).then_some(record)
            } else {
                positional_coordinate_system(body)
            }
        })
        .collect()
}

/// Read a group head up to its first entity and return the owning feature.
fn group_head(c: &mut Cursor<'_>) -> Option<u32> {
    c.expect(GROUP)?;
    let feature = c.number()?;
    (feature != 0).then_some(())?;
    c.expect(b"\xf6")?;
    c.number()?;
    Some(feature)
}

/// The owning feature and the first entity type of an active-entity group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Group {
    pub feature: u32,
    entity_type: u32,
}

impl Group {
    /// The schema classes of the feature rows that own a group of this kind. A class-949 row owns
    /// what its sketch holds: curves, points, or an axis.
    pub(crate) fn classes(self) -> &'static [u32] {
        match self.entity_type {
            COORDINATE_SYSTEM => &[979],
            1 => &[931, 949],
            11 => &[926, 949],
            41 => &[949],
            _ => &[],
        }
    }
}

fn group(body: &[u8]) -> Option<Group> {
    let mut c = Cursor::new(body);
    let feature = group_head(&mut c)?;
    let entity_type = if c.peek()? == 0xe0 {
        c.expect(b"\xe0\x00entity_ptr(")?;
        name(&mut c)?;
        c.expect(b"\xe3\xe0\x01id\0")?;
        c.number()?;
        c.expect(b"\xe0\x01type\0")?;
        c.number()?
    } else {
        c.class()?;
        c.expect(b"\xe3")?;
        c.number()?;
        let entity_type = c.number()?;
        c.expect(b"\xe2")?;
        entity_type
    };
    Some(Group {
        feature,
        entity_type,
    })
}

pub(crate) fn groups(body: &[u8]) -> impl Iterator<Item = Group> + '_ {
    find_iter(body, GROUP).filter_map(move |at| group(body.get(at..)?))
}

#[cfg(test)]
mod tests {
    use super::{coordinate_systems, groups, points};
    use crate::test_support::datum_steps::{
        coordinate_entity, curve_group, positional_coordinate_entity, scalars, XY,
    };

    fn point_group() -> Vec<u8> {
        let mut b = b"\xe2\x03\xf6\x00\xe3\x04\x01\xe2\x02\x00".to_vec();
        scalars(&mut b, &[1., 2., 3.]);
        b.extend(b"\xf6\x03\xe3\x21P\0\x01\x00\x18\xe5\x03\x10\x10\xe2\x10\xf2");
        b
    }

    #[test]
    fn act_entity_point_groups_refuse_duplicates_and_incomplete_owned_rows() {
        let b = point_group();
        assert_eq!(points(&b, 3), Some(vec![(4, [1., 2., 3.])]));
        assert!(points(&[b.clone(), b.clone()].concat(), 3).is_none());
        assert!(points(&b[..b.len() - 1], 3).is_none());
    }

    #[test]
    fn group_heads_name_their_feature_and_first_entity() {
        for (body, coordinate_system) in [
            (coordinate_entity(XY), true),
            (positional_coordinate_entity(XY), true),
            (curve_group(3), false),
            (point_group(), false),
        ] {
            let heads = groups(&body).collect::<Vec<_>>();
            let [head] = heads.as_slice() else {
                panic!("one group head: {heads:?}");
            };
            assert_eq!(head.feature, 3);
            assert_eq!(head.classes() == [979], coordinate_system);
        }
    }

    #[test]
    fn group_heads_refuse_a_datum_identifier_a_null_owner_and_truncation() {
        let mut datum = curve_group(3);
        datum[2] = 0x05;
        assert_eq!(groups(&datum).count(), 0);
        assert_eq!(groups(&curve_group(0)).count(), 0);
        assert_eq!(groups(&positional_coordinate_entity(XY)[..9]).count(), 0);
    }

    #[test]
    fn named_coordinate_systems_refuse_contradicting_group_owners() {
        let body = coordinate_entity(XY);
        assert_eq!(coordinate_systems(&body).len(), 1);
        let mut wrong = body;
        wrong[1] = 5;
        assert!(coordinate_systems(&wrong).is_empty());
    }

    #[test]
    fn coordinate_systems_keep_every_complete_group_in_the_bounded_section() {
        let body = coordinate_entity(XY).repeat(4097);
        assert_eq!(coordinate_systems(&body).len(), 4097);
        assert!(coordinate_systems(b"\xe2\x03\xf6").is_empty());
    }

    #[test]
    fn a_positional_coordinate_system_repeats_its_owner_after_the_frame() {
        let frame = [0., 1., 0., 0., 0., 1., 1., 0., 0., 1., 2., 3.];
        let body = positional_coordinate_entity(frame);
        let records = coordinate_systems(&body);
        let [record] = records.as_slice() else {
            panic!("one coordinate system: {records:?}");
        };
        assert_eq!((record.feature, record.values), (3, Some(frame)));
        let mut other_owner = body.clone();
        let owner = other_owner.len() - b"\x03\xe3\x22CS1\0".len();
        other_owner[owner] = 0x05;
        assert!(coordinate_systems(&other_owner).is_empty());
        assert!(coordinate_systems(&body[..owner]).is_empty());
    }
}

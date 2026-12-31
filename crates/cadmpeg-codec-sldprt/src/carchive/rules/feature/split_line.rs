// SPDX-License-Identifier: Apache-2.0
//! The form, the faces and the tools of a split line (`moPLine_c`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::surfacefeature;
use crate::carchive::reader::{
    Reader, Res, WalkedSplitForm, WalkedSplitLine, SPLIT_PROJECTION_CLASS, V,
};

/// `moPLine_c`: a surface feature. Its block holds its projection (`moPLineProject_c`) with the
/// faces it divides, or its intersection (`moPLineIntersect_c`) and the lists of its tools, of the
/// faces it divides and of its tools again.
pub(crate) fn split_line(r: &mut Reader<'_>) -> Res<V> {
    let start = r.p;
    let n = surfacefeature(r)?;
    let objects = &r.trace[r.trace.partition_point(|object| object.at <= start)..];
    let forms = objects.iter().filter_map(|object| match &*object.class {
        SPLIT_PROJECTION_CLASS => Some((object.at, true)),
        "moPLineIntersect_c" => Some((object.at, false)),
        _ => None,
    });
    let forms = forms.collect::<Vec<_>>();
    let [(at, projects)] = forms[..] else {
        return Ok(n);
    };
    let form = if projects {
        WalkedSplitForm::Projection {
            one_way: one_way(r, at),
        }
    } else {
        WalkedSplitForm::Intersection
    };
    let (tools, faces) = if projects {
        (Vec::new(), r.entities_from(at))
    } else {
        let lists = objects.iter().filter(|object| object.at > at);
        let lists = lists.filter(|object| &*object.class == "suObList");
        let lists = lists.map(|object| object.at).collect::<Vec<_>>();
        let [tools, faces, again] = lists[..] else {
            return Ok(n);
        };
        (r.entities_in(tools..faces), r.entities_in(faces..again))
    };
    let feature = n.get("oid").as_int();
    let Some(feature) = feature.and_then(|feature| u32::try_from(feature).ok()) else {
        return Ok(n);
    };
    r.split_lines.push(WalkedSplitLine {
        feature,
        form,
        tools,
        faces,
    });
    Ok(n)
}

/// The byte of a projection in one direction, and the zero bytes after it that end the object of a
/// split line.
const SPLIT_LINE_TAIL: usize = 8;
const SPLIT_LINE_TAIL_ZEROS: usize = SPLIT_LINE_TAIL - 1;

/// Whether the split line that ends here projects in one direction. `None` where its tail starts
/// before the end of its projection, which starts at `projection`, or has another form.
fn one_way(r: &Reader<'_>, projection: usize) -> Option<bool> {
    let from = *r.ends.get(&projection)?;
    let at = r.p.checked_sub(SPLIT_LINE_TAIL).filter(|at| *at >= from)?;
    let zeros_at = at.checked_add(1)?;
    if !r.zeros(zeros_at, SPLIT_LINE_TAIL_ZEROS) {
        return None;
    }
    match r.byte(at).ok()? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::one_way;
    use crate::test_support::carchive::{inline_declaration, read_with};

    #[test]
    fn the_tail_of_a_split_line_tells_a_projection_in_one_direction() {
        // A projection that points to no split line and names no face.
        let mut projection = inline_declaration("moPLineProject_c");
        projection.extend([0, 0, 1, 0, 0, 0, 0, 0]);
        for (tail, expected) in [
            (&[0, 0, 0, 0, 0, 0, 0, 0][..], Some(false)),
            (&[1, 0, 0, 0, 0, 0, 0, 0], Some(true)),
            (&[9, 9, 1, 0, 0, 0, 0, 0, 0, 0], Some(true)),
            (&[2, 0, 0, 0, 0, 0, 0, 0], None),
            (&[1, 0, 0, 5, 0, 0, 0, 0], None),
            // The tail starts in the projection.
            (&[0, 0, 0, 0, 0, 0, 0], None),
        ] {
            let bytes = [&projection[..], tail].concat();
            read_with(&bytes, None, |reader| {
                reader.ptr(None).unwrap();
                assert_eq!(reader.p, projection.len());
                reader.p = bytes.len();
                assert_eq!(one_way(reader, 0), expected, "{tail:?}");
            });
        }
    }
}

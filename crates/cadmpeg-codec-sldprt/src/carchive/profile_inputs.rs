// SPDX-License-Identifier: Apache-2.0

use super::reader::{bad, Reader, Res, Stop};
use super::rules::feature::{block_inputs, named};
use crate::records::{FeatureInputName, ObjectId};

pub(super) fn recover_profile_inputs(
    reader: &mut Reader<'_>,
    names: &[FeatureInputName],
) -> Res<()> {
    for name in names {
        let snapshot = reader.snapshot();
        let count = reader.profile_inputs.len();
        let result = (|| {
            reader.p = usize::try_from(name.offset).map_err(|_| bad("feature name offset"))?;
            reader.open.clear();
            reader.open.push(("moRevolution_c".into(), reader.p));
            let fields = named(reader)?;
            if fields.get("name").as_str() != Some(name.value.as_str()) {
                return Err(bad("feature name differs"));
            }
            if name.object_id.and_then(ObjectId::value).map(i64::from) != fields.get("oid").as_int()
            {
                return Err(bad("feature object identifier differs"));
            }
            block_inputs(reader, "moRevolution_c")?;
            Ok(reader.profile_inputs[count..].to_vec())
        })();
        reader.restore(snapshot);
        match result {
            Ok(inputs) => {
                for input in inputs {
                    if !reader.profile_inputs.contains(&input) {
                        reader.profile_inputs.push(input);
                    }
                }
            }
            Err(refusal @ Stop::Refused(_)) => return Err(refusal),
            Err(_) => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;

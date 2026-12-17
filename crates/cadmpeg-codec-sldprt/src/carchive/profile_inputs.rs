// SPDX-License-Identifier: Apache-2.0

use super::reader::{bad, Reader, Res, Stop};
use super::rules::feature::{block_inputs, named};
use crate::records::{FeatureInputName, ObjectId};

pub(super) fn recover_profile_inputs(
    reader: &mut Reader<'_>,
    names: &[FeatureInputName],
) -> Res<()> {
    for name in names {
        let mut recovery = reader.profile_recovery_reader();
        let count = recovery.profile_inputs.len();
        let result = (|| {
            recovery.p = usize::try_from(name.offset).map_err(|_| bad("feature name offset"))?;
            recovery.open.clear();
            recovery.open.push(("moRevolution_c".into(), recovery.p));
            let fields = named(&mut recovery)?;
            if fields.get("name").as_str() != Some(name.value.as_str()) {
                return Err(bad("feature name differs"));
            }
            if name.object_id.and_then(ObjectId::value).map(i64::from) != fields.get("oid").as_int()
            {
                return Err(bad("feature object identifier differs"));
            }
            block_inputs(&mut recovery, "moRevolution_c")?;
            Ok(recovery.profile_inputs[count..].to_vec())
        })();
        recovery.check_depth_stop()?;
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

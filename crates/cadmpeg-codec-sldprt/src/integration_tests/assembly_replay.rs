// SPDX-License-Identifier: Apache-2.0
//! An unchanged assembly replays its retained source bytes.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::container::{make_block, outer_header};
use crate::SldprtCodec;

const TREE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<swSolidWorks xmlns="http://www.solidworks.com/sw2003/schema" swVersion="17000">
 <swHeader>
  <swFile id="3" swDocType="ASSEMBLY" swPath="C:\work\Top.SLDASM"/>
  <swFile id="9" swDocType="PART" swPath="C:\work\Pin.SLDPRT"/>
 </swHeader>
 <swModelList>
  <swModel id="8" swName="Pin" swConfigurationName="Default" swFileRef="9"/>
  <swModel id="2" swName="Top" swConfigurationName="Default" swFileRef="3">
   <swReference id="4" swName="Pin" swReferenceNumber="1" swModelRef="8" swSuppressed="NO" swHidden="NO" swIsVirtualComponent="NO" swTransform="1 0 0 0 0 1 0 0 0 0 1 0 0.003 0 0 1"/>
  </swModel>
 </swModelList>
 <swConfigurationList>
  <swConfiguration id="1" swName="Default" swMostRecentConfiguration="YES" swModelRef="2"/>
 </swConfigurationList>
</swSolidWorks>"#;

fn assembly() -> Vec<u8> {
    let mut file = outer_header();
    file.extend(make_block(
        0x43,
        "swXmlContents/COMPINSTANCETREE",
        TREE.as_bytes(),
    ));
    file
}

#[test]
fn an_unchanged_assembly_replays_its_source_bytes() {
    let source = assembly();
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source.clone()), &DecodeOptions::default())
        .expect("synthesized assembly decodes");
    assert!(!decoded.ir().model.occurrences.is_empty());
    cadmpeg_test_support::roundtrip::verbatim_replay_holds(&SldprtCodec, "assembly", &source);
}

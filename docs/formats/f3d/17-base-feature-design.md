### 3.1 Design metadata: Base Feature design records

#### Records of a Base Feature design

This subsection gives the records that a Design stream holds when its MetaStream header stores serializer magic `1234` and its timeline lists one `Base Feature` item that stores `N > 0` result bodies. A reference to a record of the same segment is in the eleven-byte plain form. The cross-segment references are the exceptions, and the records that hold them say so: the one in the `549FBB80-B890-473E-A5C0-415D3D9BF4E6` record is 15 bytes wide (marker, u64, segment flag, segment index), and the component aggregate, the component naming space, and the root instance hold one each. "**ACT segment of a Base Feature design.**" gives their targets. Record indices are local to one Design `BulkStream`. The feature item tail, the paired scope record, the tracked-results table, the item-tail companion, the timeline context, the persistent-id table, and the origin of the previous subsection apply. The type table registers the types below in addition to the types of the previous subsection that these records name.

| Type GUID | Base-type GUID | Version | Add-in | Role |
|---|---|---|---|---|
| `D7015B81-AB4D-4C89-BED7-AA4411E1964A` | `2FCB0587-233E-449B-9724-9AAE5AA23647` | 4 | `Fusion` | `Base Feature` parameter scope |
| `493A89BA-E146-498D-9033-2783FE727AF4` | `D0D7E795-ECF7-48A8-A7A3-F983C5A29F8B` | 3 | `Fusion` | Base Feature result owner |
| `5988EB6C-011B-4012-B500-089A713F57BF` | `5C069ACB-169F-4555-9792-815B4671DDA0` | 2 | `Fusion` | Base Feature body tracking entry |

**Record roster.** The Design stream of a `Base Feature` design with one solid result body holds the records below, in ascending record index. Each type GUID of this subsection is spelled in the letter case that the type table stores. Each further solid body adds ten records: its two body-reference records, two Scene nodes (type `702b9cd2-537c-429e-8cc4-22beeeb98c37`), their two records of type `a9dcf6c1-617c-4f65-8302-c6f3a9ebbc4c` and two auxiliary records (type `2343b7ab-a2e0-4c66-8b74-99a05e4c670b`), one body tracking entry, and one browser-node member. A sheet result body adds one record of the alternate `Body` owner type `3A8E00DC-E342-4C03-8521-846BD9F7513E`, type version `3`, which its design body-reference record names in place of the design `Body` owner.

| Index | Type GUID | Version | Length | Role |
|---|---|---|---|---|
| 0 | `23FD63FB-4EBE-4c85-A42B-5D9809AA3499` | 17 or 18 | 494 or 515 | `AssetSettings` |
| 1 | `2C54F6D6-5C2B-4C4A-89A2-2AB486EF152D` | 0 | variable | Protein asset manager |
| 2 | `3B9288E7-E1DE-414D-90BD-1C0CDAC77EB1` | 0 | 22 | the header and eleven zero bytes |
| 3 | `E03784ED-5E19-4E14-B9F2-3B07017018CD` | 23 | variable | component aggregate |
| 4 | `BC84911E-A581-4E51-ABE4-B0F681CFED06` | 1 | 77 | components root |
| 5 | `F9CB8717-EB86-47F2-AAA7-39E142C57A09` | 1 | 36 | |
| 6 | `904F885E-D859-4755-A7EF-6EBED8732FAD` | 1 | 52 | component naming space |
| 7 | `CD57BC48-50EC-47DC-975A-FB6DEA72F4DA` | 4 | 103 or 107 | design `Body` owner |
| 10 | `5275CBA4-3D7D-40DC-A651-1DFF3FC8AFBF` | 4 | 115 | sketch collection |
| 11 | `A8635B5F-1E2C-45FD-8BA9-0173B0FEB75E` | 3 | 70 | |
| 12 | `FCB17D75-8538-4E8E-BDBE-CB4FE2120DB7` | 1 | 42 | |
| 13 | `596C8B98-D176-4E40-B294-6404BAD566BC` | 3 | 46 | |
| 14 | `AC202226-A700-462A-BC41-13631C9E95D5` | 0 | 41 | |
| 15 | `0DBF95ED-82D2-4CC4-936D-642370679CBB` | 0 | 45 | |
| 16 | `77EF6384-409E-498D-8167-BCA537533B35` | 0 | 41 | |
| 17 | `B0556F58-EE09-46A7-B18F-E296F48E5B13` | 4 | 61 + 11n | parameter collection |
| 18 | `E276745D-D84E-40D5-88BC-8C94DD4ACCDF` | 1 | 44 | parameter-collection companion |
| 19 | `372234A0-2A6C-4122-8047-E74DBA04F326` | 0 | 42 | alternate `Body` owner list |
| 20 | `30DCFC57-8E13-405B-9295-5CF74AC1FB39` | 0 | 41 | |
| 21 | `47C245A2-2DBE-4B1F-9C56-762F373BB0C8` | 0 | 41 | |
| 22 | `0C5DAB90-715E-49EA-A56E-E30F2328F43E` | 0 | 41 | |
| 23 | `F670456D-872C-4818-95E9-DE115B264ACA` | 0 | 59 | |
| 24 | `2972A3B8-3627-49BC-8C3D-18707605EC44` | 1 | 115 | origin container |
| 25 | `0E18EEF2-0D6F-480C-997E-5EBC7369AE5F` | 0 | 165 | origin point |
| 26–28 | `19031004-3AB6-4D13-ABBF-C51EE214688D` | 0 | 205 | origin axes `X`, `Y`, `Z` |
| 29–31 | `8D424E29-DE23-4B1F-A3AD-84C52A497D1A` | 1 | 252 | origin planes `XY`, `XZ`, `YZ` |
| 32 | `64435F6E-077A-4f6b-A7B6-537BF84BA414` | 0 | 55 | |
| 33 | `BF7A6B8B-6E56-4C84-8882-1E8A1C1FE487` | 0 | 55 | |
| 34 | `8EF00D65-F18D-4179-A644-FE0CA39943D6` | 5 | 80 | |
| 36 | `878C70A7-15B8-4B0B-B1B7-C2A7A23CC45C` | 3 | 60 | |
| 37 | `AD3F9695-7FDF-4708-AE05-B21309CDE969` | 1 | 42 | |
| 38 | `3978701C-58EC-401A-8D24-A6FF4103DC24` | 0 | 62 | |
| 39 | `91461D14-4F77-44B2-9E79-8B052566D9CE` | 0 | 60 | |
| 40 | `1E650EA7-07C5-4111-B639-7DEE3A659799` | 0 | 61 | |
| 41 | `7E84430B-74C7-4B67-92D0-4131A0B79109` | 0 | 72 | |
| 42 | `074F9459-89C2-4B7D-8AB4-DCE67AE944FE` | 1 | 67 | |
| 43 | `CE2913AA-CFE0-4F04-9102-24424ED3BCFA` | 2 | 252 or 384 | `rootInstance` |
| 44 | `D50DCC35-42CC-4E7D-9B81-4EB8252712D0` | 0 | 85 | component instances root |
| 45 | `0FAF9824-8ECA-45ED-B199-589022ED5F6D` | 9 | 114 | `VisualAnalyses` |
| 46 | `A1675506-5D2D-47a5-8AD2-8FD5CE946DA0` | 0 | 103 | unit-system root |
| 47–160 | `21086CE0-C398-4b1b-9CD6-86F092429833`, `B61F1D39-4984-47b0-9248-3A1113E86FC1`, `C6EE7300-667E-4ea5-9F61-71F98412DE8B` | 2, 0, 0 | 95 to 356 | six unit-system groups. Each group is one unit-system record of type `21086CE0-C398-4b1b-9CD6-86F092429833`, two records of type `B61F1D39-4984-47b0-9248-3A1113E86FC1`, and unit-type records of type `C6EE7300-667E-4ea5-9F61-71F98412DE8B`: 17, 17, 17, 14, 14, and 17 in the six groups in record order |
| 161 | `778FECF0-46E7-4EB8-A8D0-52C950CCEAAE` | 0 | 48 | `NamedTrackedEntitySet` |
| 162 | `B4CDE096-07DE-4272-BA4A-B257EFE0B470` | 0 | 51 | |
| 163 | `88A5C187-5E68-4318-8A33-3AAA72F9DDB1` | 0 | 70 | named-view list |
| 164–171 | `736DEAAF-2425-405E-B871-003AAB726295`, `1787C882-91E2-4363-9C18-80C98EBE4C77` | 5, 0 | 153; 54 to 58 | cameras and view names of four named views |
| 172 | `d9554b4f-2333-42c2-9495-2148d96f7437` | 11 | 261 | lighting environment |
| 173–176 | `830A2A2B-0AA9-4D6A-ACA1-F7A2B2A06573` | 0 | 25 | archive-entry names |
| 177 | `C170F594-38B1-4C2A-B649-7FE0164C44E3` | 0 | 99 | `WorkingModelPlaceholderRoot` |
| 178 | `60F93DE2-6329-4598-A6AF-096AC63E627C` | 0 | 57 | |
| 184 | `AE9F7FB5-2798-4BE4-8905-F8FB42A07193` | 0 | 38 | `OGSSerializer` |
| 185 | `49B2AA69-7655-4C36-A14E-9582CCF1283C` | 0 | 202 | configuration-table serializer trigger; varying bytes DR-918 |
| 186 | `3185B924-6C84-4804-BE77-9105B09209DA` | 0 | 207 | configuration-rule serializer trigger; varying bytes DR-918 |
| 187 | `D3937028-C20C-4E65-B010-94AD418A5C20` | 19 | 869 + 2a | design body-reference record |
| 188 | `702b9cd2-537c-429e-8cc4-22beeeb98c37` | 1 | 133 | Scene node of the design body-reference record |
| 189 | `a9dcf6c1-617c-4f65-8302-c6f3a9ebbc4c` | 0 | 95 | |
| 190 | `2343b7ab-a2e0-4c66-8b74-99a05e4c670b` | 1 | 144 | Scene auxiliary record |
| 191 | `A2EDAFD4-B122-49CC-AF09-96BE5C57A89D` | 0 | 72 | bodies root |
| 192 | `E55D0457-898F-4A8E-B1A5-C85BDBA8794F` | 0 | variable | snapshot body-map companion |
| 193 | `CD57BC48-50EC-47DC-975A-FB6DEA72F4DA` | 4 | 93 | parameter `Body` owner |
| 194 | `FA21074E-32D2-4DC9-9E77-8F53D7E7D96B` | 0 | 60 | |
| 195 | `40DCC3F41D-E94F-B3B1-3E95-9B6ABE572C` | 1 | 158 | snapshot body map |
| 196 | `E55D0457-898F-4A8E-B1A5-C85BDBA8794F` | 0 | 39 | companion of the snapshot body map |
| 197 | `74CA4562-59F8-4C97-8AD1-F8297C21F9AA` | 0 | 149 | body map |
| 198 | `C3423E04-7E85-4B44-8E31-A5FA9C100052` | 2 | 203 | timeline context |
| 199 | `3A6D1E62-99F8-4E32-BAAA-DBA0A2CFB27C` | 0 | 88 | owner collection |
| 200 | `B65B5682-9355-44C7-8AFC-823058C4A36B` | 0 | 70 | |
| 201 | `B13113CC-031E-4F93-8240-C4C10728869F` | 0 | 161 | dependency table |
| 202 | `12D00AC0-B828-48C8-9740-80C4D992DB65` | 0 | 40 | |
| 203 | `5D89B935-3F04-4CAB-81F5-E7B309E7E13F` | 1 | 80 | persistent-id table |
| 204 | `016D8C93-144B-4352-9299-98FA738BD4FF` | 2 | 36 | |
| 205 | `5D15E992-1E93-4D79-A553-10D2624148AE` | 1 | 79 | component record |
| 206 | `6CCF41D5-40BE-48ED-A834-18F3EAED6C57` | 1 | 58 | record-timestamp table of the component record |
| 207 | `2F4C1849-1A5A-4F6C-A086-8DD445CBF94B` | 3 | 47 | feature timeline |
| 208 | `549FBB80-B890-473E-A5C0-415D3D9BF4E6` | 4 | 72 | |
| 209 | `D7015B81-AB4D-4C89-BED7-AA4411E1964A` | 4 | 353 | `Base Feature` scope |
| 210 | `6CCF41D5-40BE-48ED-A834-18F3EAED6C57` | 1 | 96 | record-timestamp table of the scope |
| 211 | `5FBE538E-139B-46D4-BCAF-CC796D1E1F78` | 0 | 33 | item-tail companion |
| 212 | `B7F34D7B-DAC4-41A5-B67D-D672537C3BFA` | 2 | 72 | tracked-results table |
| 213 | `493A89BA-E146-498D-9033-2783FE727AF4` | 3 | 120 | result owner |
| 214 | `6CCF41D5-40BE-48ED-A834-18F3EAED6C57` | 1 | 58 | parameter companion of the result owner |
| 215 | `D3937028-C20C-4E65-B010-94AD418A5C20` | 19 | 869 + 2a | parameter body-reference record |
| 219 | `E55D0457-898F-4A8E-B1A5-C85BDBA8794F` | 0 | variable | snapshot body-map companion |
| 220 | `702b9cd2-537c-429e-8cc4-22beeeb98c37` | 1 | 133 | Scene node of the parameter body-reference record |
| 221 | `a9dcf6c1-617c-4f65-8302-c6f3a9ebbc4c` | 0 | 95 | |
| 222 | `2343b7ab-a2e0-4c66-8b74-99a05e4c670b` | 1 | 144 | Scene auxiliary record |
| 223 | `5988EB6C-011B-4012-B500-089A713F57BF` | 2 | 197 | body tracking entry |
| 224 | `D26351F0-5940-4D23-AA20-2C35475A6D9E` | 2 | 151 | browser-node member |

The design `Body` owner is 107 bytes when it stores an empty attribute list, `u8 1` and u32 count `0`, in place of the zero byte that follows the nine zero bytes after its indexed header. The root instance is 252 bytes with an empty attribute list, and 384 bytes when its attribute list holds the three attributes `GatedByParent` (`IntrinsicMetaTypebool`), `ResolutionTime` (`IntrinsicMetaTypeHString`), and `SelfGated` (`IntrinsicMetaTypebool`). In a body-reference record with no appearance entry, `a` is the code-unit count of the appearance name ("**Body-reference records.**").

The archive of such a design also holds an ACT segment (segment ID `1`) and a Browser segment (segment ID `2`) next to the Design segment (segment ID `0`), a `.smb` stream beside the `.smbh` history stream, and the members `DesignConfigurationTable.BlobParts`, `OGS.BlobFolder`, and `ProteinAssets.BlobParts`. The three segments store the MetaStream generation words `1234, 8, 36, 708837440` and the zero asset GUID.

**Type table.** The type table registers each type of the record roster with a nonempty entity-ID run; the type tables of this subsection and of the previous subsection, and the mesh-body paragraph of §3.1, give the base type, version, and add-in of each. It also lists these rows with an empty entity-ID run, with these spellings. A design with a sheet result body also lists `A193F53F-86D7-4F45-A01C-51F5ECEEFC0E` (base `834C9DEF-4C39-4587-A08D-A5BD1267B7B4`, version `0`, `CommonData`).

| Type GUID | Base-type GUID | Version | Add-in |
|---|---|---|---|
| `03bc52c5-f13f-4f61-9e9f-e5c1e876c3ef` | `eb7847af-e60d-4ab0-a736-4ac00c1f1d21` | 0 | `Scene` |
| `130A0711-4E92-4FCD-AADE-B9C82238BB27` | `98542EB9-A4F2-4137-A808-DBB5B3CD6159` | 0 |  |
| `1666C0B1-46B3-45b7-8AA1-C618F7CFA703` |  | 1 |  |
| `199B8352-4C51-4cb3-9756-26722AE44E76` | `CB844AB6-240D-4fc9-9C9F-3679DC896D6F` | 0 | `CommonData` |
| `1E5F6CE7-7544-4DE1-8C7B-6BACF6DC8E40` | `8E9D588C-28EF-43C4-B9A6-AA5430A68D4B` | 5 | `Geometry` |
| `21F379C8-CAFD-4985-B461-767673A4C502` | `A7AEA631-985B-4DD1-8CE2-DE2C-14B54081` | 1 | `CommonData` |
| `2EDC2536-D95B-4469-8ACA-DC07124D9C43` | `666BFBBC-2150-4C5F-AAF7-09AB3C3D9E47` | 2 | `Fusion` |
| `2FCB0587-233E-449B-9724-9AAE5AA23647` | `2EDC2536-D95B-4469-8ACA-DC07124D9C43` | 0 | `Fusion` |
| `3928dd64-b6a2-41e1-b4c7-e2bfdaa4e53d` | `eb7847af-e60d-4ab0-a736-4ac00c1f1d21` | 0 | `Scene` |
| `3C822807-C6B1-4ffc-9AE4-769A487EC7B3` | `98542EB9-A4F2-4137-A808-DBB5B3CD6159` | 0 |  |
| `42054630-20A0-40E1-B969-CFE9E742F5C9` | `EAF14CD0-75FD-4770-9C01-ABF1A66C2BCA` | 16 | `Component` |
| `45BC3A57-B585-4245-A04C-130090F875CA` |  | 0 |  |
| `4C835764-5BAB-4421-B5D2-06015BEF6EB2` |  | 4 |  |
| `5852F708-9AA6-47F7-BD5A-2A5A6B56B327` |  | 0 |  |
| `5A484388-9F39-4745-80CE-FACDA0029438` |  | 0 |  |
| `5C069ACB-169F-4555-9792-815B4671DDA0` | `CB844AB6-240D-4fc9-9C9F-3679DC896D6F` | 1 | `EntityTracking` |
| `5EAF2F0F-4AEE-4f20-B569-119A7BD1F36D` | `E47053DB-8AF6-4521-81D6-523964C0C97A` | 1 | `CommonData` |
| `6370B480-4C9F-4AF3-A8DD-D364B7AF7275` | `A0A15D26-1F3B-4120-A3F1-9CDDA189AB74` | 0 | `Fusion` |
| `63D6AD42-466A-40B7-9CCD-EB21BC500EF6` | `CB844AB6-240D-4fc9-9C9F-3679DC896D6F` | 0 | `CommonData` |
| `666BFBBC-2150-4C5F-AAF7-09AB3C3D9E47` | `A2052F46-21B4-4AAA-9AF1-C371F0AB6CAB` | 0 | `Fusion` |
| `74d7fef9-44e9-494d-a25d-81ec33d2841e` | `3928dd64-b6a2-41e1-b4c7-e2bfdaa4e53d` | 0 | `Scene` |
| `834C9DEF-4C39-4587-A08D-A5BD1267B7B4` | `CB844AB6-240D-4fc9-9C9F-3679DC896D6F` | 2 | `DataModel` |
| `8E9D588C-28EF-43C4-B9A6-AA5430A68D4B` | `F405DA34-6952-47F3-9C43-ABE392459FFF` | 2 | `Geometry` |
| `8EB02C29-F2C0-477A-8FAF-1B764DCFA9E8` |  | 0 |  |
| `98542EB9-A4F2-4137-A808-DBB5B3CD6159` |  | 0 |  |
| `98F3955C-FE39-404A-8724-36D0C15A456C` |  | 0 |  |
| `A0A15D26-1F3B-4120-A3F1-9CDDA189AB74` | `CB844AB6-240D-4fc9-9C9F-3679DC896D6F` | 2 | `Fusion` |
| `A2052F46-21B4-4AAA-9AF1-C371F0AB6CAB` | `E8BDB9D4-2E39-405C-B05E-E2206AD3F125` | 4 | `Fusion` |
| `A62C82F6-7CF7-4FF3-9C12-D87FF3965C9C` |  | 3 |  |
| `A7AEA631-985B-4DD1-8CE2-DE2C-14B54081` | `834C9DEF-4C39-4587-A08D-A5BD1267B7B4` | 0 | `CommonData` |
| `B2D184F7-6B45-4327-9A4D-163646EE3377` |  | 0 |  |
| `B5B50E5B-EDC8-4309-82A3-C53B3E82033D` | `A7AEA631-985B-4DD1-8CE2-DE2C-14B54081` | 0 | `CommonData` |
| `B728301A-AB43-43A5-A612-8A1F6D5014E4` |  | 0 |  |
| `C9898782-7161-4519-8F36-6F7C317AEA29` |  | 0 |  |
| `CB844AB6-240D-4fc9-9C9F-3679DC896D6F` | `98542EB9-A4F2-4137-A808-DBB5B3CD6159` | 1 | `DataModel` |
| `CC33853A-069B-4292-BC1B-059FE3A08E09` | `130A0711-4E92-4FCD-AADE-B9C82238BB27` | 0 | `Scene` |
| `CDACB430-543C-40b2-A275-2070D34FCD66` | `4C835764-5BAB-4421-B5D2-06015BEF6EB2` | 1 |  |
| `D0D7E795-ECF7-48A8-A7A3-F983C5A29F8B` | `A0A15D26-1F3B-4120-A3F1-9CDDA189AB74` | 0 | `Fusion` |
| `d0edef7c-5879-45a4-9651-900659cc4fdd` | `03bc52c5-f13f-4f61-9e9f-e5c1e876c3ef` | 0 | `Scene` |
| `D4CBC599-0FFB-4d32-BF14-A7F0AFA25013` | `63D6AD42-466A-40B7-9CCD-EB21BC500EF6` | 10 | `CommonData` |
| `E47053DB-8AF6-4521-81D6-523964C0C97A` | `CB844AB6-240D-4fc9-9C9F-3679DC896D6F` | 0 | `DataModel` |
| `E8BDB9D4-2E39-405C-B05E-E2206AD3F125` | `6370B480-4C9F-4AF3-A8DD-D364B7AF7275` | 3 | `Fusion` |
| `E8DCB040-6A0E-4AD1-BCF3-1E1AEDD35EE4` | `130A0711-4E92-4FCD-AADE-B9C82238BB27` | 1 | `Body` |
| `E9F2168E-EB4D-4547-9B47-449B294FA81C` |  | 0 |  |
| `EA46307F-1FD6-4B11-9C97-353B74F5E413` |  | 1 |  |
| `EAF14CD0-75FD-4770-9C01-ABF1A66C2BCA` | `63D6AD42-466A-40B7-9CCD-EB21BC500EF6` | 8 | `CommonData` |
| `eb7847af-e60d-4ab0-a736-4ac00c1f1d21` | `98542EB9-A4F2-4137-A808-DBB5B3CD6159` | 0 | `Scene` |
| `F405DA34-6952-47F3-9C43-ABE392459FFF` | `A7AEA631-985B-4DD1-8CE2-DE2C-14B54081` | 2 | `Geometry` |
| `FCFA11CB-9D87-41D6-9FD8-92E23427386D` |  | 1 |  |

**Paired headers.** A paired indexed header carries the class tag of an ancestor type of the record's type, which the type table lists with an empty entity-ID run. Records of the other types of the roster store no paired header.

| Paired-header type | Records whose paired header carries it |
|---|---|
| `CB844AB6-240D-4fc9-9C9F-3679DC896D6F` | `D7015B81-AB4D-4C89-BED7-AA4411E1964A`, `493A89BA-E146-498D-9033-2783FE727AF4`, `5D15E992-1E93-4D79-A553-10D2624148AE`, `B7F34D7B-DAC4-41A5-B67D-D672537C3BFA`, `C3423E04-7E85-4B44-8E31-A5FA9C100052`, `D26351F0-5940-4D23-AA20-2C35475A6D9E`, `B4CDE096-07DE-4272-BA4A-B257EFE0B470` |
| `834C9DEF-4C39-4587-A08D-A5BD1267B7B4` | `3A6D1E62-99F8-4E32-BAAA-DBA0A2CFB27C`, `0FAF9824-8ECA-45ED-B199-589022ED5F6D`, `1E650EA7-07C5-4111-B639-7DEE3A659799`, `64435F6E-077A-4f6b-A7B6-537BF84BA414`, `878C70A7-15B8-4B0B-B1B7-C2A7A23CC45C`, `8EF00D65-F18D-4179-A644-FE0CA39943D6`, `BF7A6B8B-6E56-4C84-8882-1E8A1C1FE487`, `C170F594-38B1-4C2A-B649-7FE0164C44E3`, `F670456D-872C-4818-95E9-DE115B264ACA` |
| `A7AEA631-985B-4DD1-8CE2-DE2C-14B54081` | `3978701C-58EC-401A-8D24-A6FF4103DC24`, `60F93DE2-6329-4598-A6AF-096AC63E627C`, `7E84430B-74C7-4B67-92D0-4131A0B79109`, `FA21074E-32D2-4DC9-9E77-8F53D7E7D96B` |
| `5C069ACB-169F-4555-9792-815B4671DDA0` | `5988EB6C-011B-4012-B500-089A713F57BF` |
| `42054630-20A0-40E1-B969-CFE9E742F5C9` | `E03784ED-5E19-4E14-B9F2-3B07017018CD` |
| `63D6AD42-466A-40B7-9CCD-EB21BC500EF6` | `074F9459-89C2-4B7D-8AB4-DCE67AE944FE` |
| `B5B50E5B-EDC8-4309-82A3-C53B3E82033D` | `91461D14-4F77-44B2-9E79-8B052566D9CE` |

**Scope frame.** The `Base Feature` scope record stores its `N` result bodies in three parallel runs. Body `i`, for `0 ≤ i < N`, has a design body-reference record, a parameter body-reference record, and a browser-node member at position `i` of their runs. Each run element of the first two runs is a reference followed by a u32 member.

| Offset | Type | Field |
|---|---|---|
| 0 | header | indexed header |
| 11 | 8 × u8 | zero |
| 19 | u8 | `1` |
| 20 | u32 | `2N` |
| 24 + 15i | reference, u32 | design body-reference record of body `i` (type `D3937028-C20C-4E65-B010-94AD418A5C20`, property `BASEFEAT_DM_BODY_REF`); member `0` |
| 24 + 15(N + i) | reference, u32 | parameter body-reference record of body `i` (type `D3937028-C20C-4E65-B010-94AD418A5C20`, property `BASEFEAT_PM_BODY_REF`); member `0` |
| 24 + 30N | 11 × u8 | `01`, eight zero bytes, `00 00` |
| 35 + 30N | u32 | `N` |
| 39 + 30N + 11i | reference | parameter body-reference record of body `i` |
| 39 + 41N | u8 | `0` |
| 40 + 41N | reference, u32 | the result owner (type `493A89BA-E146-498D-9033-2783FE727AF4`); member `0` |
| 55 + 41N | u32 | `N` |
| 59 + 41N + 11i | reference | browser-node member of body `i` (type `D26351F0-5940-4D23-AA20-2C35475A6D9E`) |
| 59 + 52N | 8 × u8 | zero |
| 67 + 52N | LP-UTF16 | GUID of 36 code units, `00000000-0000-0000-0000-000000000000` |
| 143 + 52N | 3 × u8 | zero |
| 146 + 52N | u32 | `1`, the scope-reference count |
| 150 + 52N | reference | the result owner |
| 161 + 52N | u32 | current history-state identity |
| 165 + 52N | LP-UTF16 | family name `Base Feature` |
| 193 + 52N | 78 bytes | feature item tail |
| 271 + 52N | header | paired indexed header, followed by the paired scope record |

The item tail stores family ordinal `1`, label count `0`, state bytes `00 00 00`, the preceding history-state identity `2`, two equal evaluation epochs, `s0 = 0`, and `s1 = 0`. The current history-state identity is `3`. The tracked-results table has `N` entries; entry `i` references the body tracking entry of body `i` with key `i + 1`, and the next key is `N + 1`. The item-tail companion stores item word `0`. The scope's record-timestamp table lists the record of type `5D15E992-1E93-4D79-A553-10D2624148AE` and then the scope, and its owner entry names the scope.

The design body-reference record index of body `i` is its body entity suffix: the Design body map (type `74CA4562-59F8-4C97-8AD1-F8297C21F9AA`) stores the pair `(i, record index)` as its `i`-th pair, with ten reserved zero bytes.

A `Base Feature` scope that stores no result body and no property block uses the shifted wide zero-body form. It stores current and preceding history-state identity `2`, and its tracked-results table has `n = 0` and next key `1`.

**Feature timeline.** The feature timeline record (type `2F4C1849-1A5A-4F6C-A086-8DD445CBF94B`, type version `3`) of a `Base Feature` design is 47 bytes: the indexed header, ten zero bytes, the timeline context, u32 item count `1`, and the `Base Feature` scope. Its offsets are `base_feature_feature_timeline` in [the layout tables](../../layouts/f3d.md#base_feature_feature_timeline).

**Record timestamps and evaluation values.** Each entry of a record-timestamp table stores its timestamp as a u64 count of microseconds since 1970-01-01T00:00:00 UTC. A `Base Feature` design has three such tables:

| Table | Prefix | Entries | Owner entry |
|---|---|---|---|
| of the component record | `00 00` | none | the component record, `t_c` |
| of the `Base Feature` scope | `01 01` | the component record, `t_c`; the scope, `t_s` | the scope, `t_s` |
| the parameter companion of the result owner | `00 00` | none | the result owner, `t_r` |

The timestamps satisfy `t_c ≤ t_s ≤ t_r`. Eight zero bytes follow each owner entry. In a Design stream whose MetaStream generation words are `1234, 8, 36`, every timeline item stores epoch `252` in both epoch fields of its item tail. The `Base Feature` item stores a positive evaluation duration.

**Body-reference records.** The two body-reference records of a body are body-presentation owners of type version `19`. Each record names the other one:

| Offset | Type | Field |
|---|---|---|
| 0 | header | indexed header |
| 11 | 9 × u8 | zero |
| 20 | u8 | `1` |
| 21 | u32 | `1`, the property count |
| 25 | LP-ASCII | property name: `BASEFEAT_DM_BODY_REF` in the design body-reference record, `BASEFEAT_PM_BODY_REF` in the parameter body-reference record |
| — | LP-ASCII | `PassiveRefMetaType` |
| — | reference | the other body-reference record of the body |
| — | LP-UTF16 | `0_` followed by the decimal record index of this record |

The design body-reference record stores the body's node GUID, and the parameter body-reference record stores the body's parameter GUID, each as an LP-UTF16 GUID of 36 code units. In the 891-byte form of either record, that GUID is the second LP-UTF16 GUID and starts at offset 349. The node GUID, the parameter GUID, and the mass-block GUID are lowercase in every record that stores them; the physical-material and appearance instance GUIDs and the two library GUIDs are uppercase.

The form with no appearance entry continues after the LP-UTF16 name `0_<index>` with a cached mass-property block and two presentation envelopes. Lengths are in centimetres, and areas, volumes, and moments are in the matching powers of the centimetre. `base_feature_body_reference` in [the layout tables](../../layouts/f3d.md#base_feature_body_reference) gives the offsets of the record with a three-digit index and the appearance `PrismOpaque`.

| Type | Field |
|---|---|
| u32 | body kind: `2` for a solid body, `4` for a sheet body |
| f64 | area |
| f64 | relative accuracy of the area |
| 3 × f64 | centroid |
| f64 | relative accuracy of the volume and the centroid |
| 3 × f64 | `Ixx`, `Iyy`, `Izz`: second moments of the volume about the coordinate axes, `∫(y² + z²) dV` and its cyclic forms |
| 3 × f64 | the inertia-tensor entries `xy`, `xz`, `yz`: `-∫xy dV`, `-∫xz dV`, `-∫yz dV` |
| LP-UTF16 | mass-block GUID of 36 code units |
| f64 | volume |
| f64 | relative accuracy of the volume, equal to the relative accuracy of the volume and the centroid |
| u32 | body ordinal, from `1` |
| u8 | `1` |
| u32 | appearance-entry count `k`: `0` |
| u32 | `0x00236810` |
| u8 | `1` |
| u8 | `1` in the design body-reference record, `0` in the parameter body-reference record |
| 4 × f64 | `-1.0` |
| f32 | `1.0` |
| 10 × u8 | zero |
| LP-UTF16 | node GUID in the design body-reference record, parameter GUID in the parameter body-reference record |
| reference | the Protein asset manager |
| LP-UTF16 | physical-material instance GUID, 36 code units |
| LP-UTF16 | physical-material library `C1EEA57C-3F56-45FC-B8CB-A9EC46A9994C` |
| u32 | `0` |
| LP-UTF16 | physical material `PrismMaterial-022` |
| reference | the `Body` owner: the design `Body` owner in the design body-reference record, the parameter `Body` owner in the parameter body-reference record |
| u8 | `0`, a null reference |
| reference | the record's Scene node (type `702b9cd2-537c-429e-8cc4-22beeeb98c37`) |
| u32 | `0` |
| 4 × f32 | appearance colour: `0.9647059`, `0.9647059`, `0.9529412`, `1.0` |
| reference | the Protein asset manager |
| u8 | appearance flag `1`: the appearance is an appearance asset |
| LP-UTF16 | appearance instance GUID, 36 code units |
| LP-UTF16 | appearance library `BA5EE55E-9982-449B-9D66-9F036540E140` |
| u32 | `0` |
| LP-UTF16 | appearance `PrismOpaque` |
| u32 | `0` |
| f32 | `1.0` |
| u8 | `1` |
| u32 | `0` |
| reference | the `Body` owner of the first presentation envelope |

The mass properties use unit density. In the parameter body-reference record every value is `0` and every accuracy is `-1.0`. A design body-reference record stores either the computed values with nonnegative accuracies, or `0` in every value and every accuracy. In the design body-reference record, the mass-block GUID is the `Geometry` GUID of the ACT aspect entry whose key is `0_<index>` of that record. The mass-block GUID of the parameter body-reference record occurs in no other record. A record whose appearance is the appearance of its physical material stores appearance flag `0`, the physical-material library and the appearance name `PrismMaterial-022_physmat_aspects:Prism-374` in the second envelope, and the colour `(0, 0, 0, 1.0)`. With `a` the code-unit count of the appearance name, the record is `869 + 2a` bytes: 891 bytes for `PrismOpaque` and 955 bytes for the physical-material appearance. A record with `k > 0` stores `k` appearance entries after the count, and every later field moves by their length.

**Result owner.** The record of type `493A89BA-E146-498D-9033-2783FE727AF4` names the results that a scope stores. Its members in type versions `1`, `2`, and `3` are, in order:

1. The indexed header, nine zero bytes, and one byte `m`. Four zero bytes follow `m` where it is `1`, and none where it is `0`.
2. Four zero bytes for each type version: 4, 8, or 12 bytes.
3. The reference to the owning scope.
4. Five reference runs, each a u32 count and that many references. The fourth run lists the Sketch containers that are results of the scope.
5. The scope-member byte `1`, where the type table of the segment registers version `2` of the scope-member type ("**Scope-member byte.**").
6. One byte `0` or `1`, and one zero byte.
7. The reference to the companion record of type `6CCF41D5-40BE-48ED-A834-18F3EAED6C57`, one zero byte, and the reference to the owning scope again.

A paste of a Sketch stores the new Sketch in the fourth run. In a `Base Feature` design the record has type version `3`, `m = 0`, and empty runs, and it is 120 bytes:

| Offset | Type | Field |
|---|---|---|
| 0 | header | indexed header |
| 11 | 22 × u8 | zero |
| 33 | reference | the `Base Feature` scope |
| 44 | 20 × u8 | zero |
| 64 | u8 | `1` |
| 65 | 2 × u8 | zero |
| 67 | reference | its parameter companion: the 58-byte record of type `6CCF41D5-40BE-48ED-A834-18F3EAED6C57` whose owner entry names the result owner |
| 78 | u8 | `0` |
| 79 | reference | the `Base Feature` scope |
| 90 | header | paired indexed header |
| 101 | 8 × u8 | zero |
| 109 | reference | the owner collection |

**Browser-node member.** The browser-node member of body `i` is the 151-byte form of type `D26351F0-5940-4D23-AA20-2C35475A6D9E`:

| Offset | Type | Field |
|---|---|---|
| 0 | header | indexed header |
| 11 | 10 × u8 | zero |
| 21 | LP-UTF16 | the body's node GUID, 36 code units |
| 97 | u8 | hidden flag, `0` |
| 98 | u8 | `1` |
| 99 | reference | the design body-reference record of body `i` |
| 110 | reference | the `Base Feature` scope |
| 121 | header | paired indexed header |
| 132 | 8 × u8 | zero |
| 140 | reference | the timeline context |

**Body tracking entry.** The tracked-results entry of body `i` is a 197-byte record of type `5988EB6C-011B-4012-B500-089A713F57BF`:

| Offset | Type | Field |
|---|---|---|
| 0 | header | indexed header |
| 11 | 14 × u8 | zero |
| 25 | LP-UTF16 | the body's parameter GUID, 36 code units |
| 101 | LP-UTF16 | the body's node GUID, 36 code units |
| 177 | header | paired indexed header |
| 188 | 9 × u8 | zero |

**Records the timeline context names.** The timeline context stores one browser-node reference for each result body, in body order, one counter `DcBaseFeatureMetaType = 1`, context value `0`, and `K = 1` reference to a record of type `549FBB80-B890-473E-A5C0-415D3D9BF4E6`. The persistent-id table is the forward form with the scope entry `Base Feature → 300`, the pair `(300, scope)`, and no retired identity. The other records that the context names are:

| Record | Layout |
|---|---|
| `549FBB80-B890-473E-A5C0-415D3D9BF4E6`, version 4, 72 bytes | header; 22 zero bytes; u32 `3` at 33; zero byte at 37; a cross-segment reference to the ACT component record at 38; the component aggregate at 53; u32 `0xffffffff` at 64; u32 `0` at 68 |
| `12D00AC0-B828-48C8-9740-80C4D992DB65`, version 0, 40 bytes | the linked-scope table without items: header; 18 zero bytes; the timeline context at 29 |
| `016D8C93-144B-4352-9299-98FA738BD4FF`, version 2, 36 bytes | header; 14 zero bytes; the timeline context at 25 |
| `B65B5682-9355-44C7-8AFC-823058C4A36B`, version 0, 70 bytes | header; 10 zero bytes; the timeline context at 21; `u8 1` at 32; u32 member count `3` at 33; the members at 37 |
| `3A6D1E62-99F8-4E32-BAAA-DBA0A2CFB27C` (owner collection), version 0, 88 bytes | header; 10 zero bytes; paired header at 21; 8 zero bytes; u32 member count `3` at 40; the members at 44; the timeline context at 77 |
| `B13113CC-031E-4F93-8240-C4C10728869F`, version 0, 161 bytes | the dependency table below |

The members of `B65B5682-9355-44C7-8AFC-823058C4A36B` and of the owner collection are, in this order, the record of type `5D15E992-1E93-4D79-A553-10D2624148AE`, the `Base Feature` scope, and the result owner. The paired record of each member ends with a reference to the owner collection.

The dependency table of type `B13113CC-031E-4F93-8240-C4C10728869F` stores, after the indexed header, ten zero bytes at offsets 11 through 20, then `u8 1` at offset 21, or `u8 0` when it has no entry. Then follow two maps, the first map's u32 count at offset 22. Each map entry is a reference, u32 `m`, and `m` pairs of a reference and a u32 flag.

| Field | Type | Value in this design |
|---|---|---|
| input-map entry count | u32 | `2` |
| input map | entries | scope → (`5D15E992` record, `0x1000`); result owner → (scope, `1`) |
| the timeline context | reference | |
| dependent-map entry count | u32 | `2` |
| dependent map | entries | `5D15E992` record → (scope, `0x1000`); scope → (result owner, `1`) |

The input map lists the records that each record reads. The dependent map lists the same edges by the record read. Flag `0x1000` marks an edge to the record of type `5D15E992-1E93-4D79-A553-10D2624148AE`, and flag `1` marks the other edges.

**Component records.** The record of type `5D15E992-1E93-4D79-A553-10D2624148AE`, type version `1`, is 79 bytes:

| Offset | Type | Field |
|---|---|---|
| 0 | header | indexed header |
| 11 | 10 × u8 | zero |
| 21 | u8 | `1` |
| 22 | reference | the component aggregate |
| 33 | u8 | `1` |
| 34 | 2 × u8 | zero |
| 36 | reference | its record-timestamp table (type `6CCF41D5-40BE-48ED-A834-18F3EAED6C57`) |
| 47 | 2 × u8 | zero |
| 49 | header | paired indexed header |
| 60 | 8 × u8 | zero |
| 68 | reference | the owner collection |

The parameter collection of type `B0556F58-EE09-46A7-B18F-E296F48E5B13`, type version `4`, of a design with `n` parameters is `61 + 11n` bytes when the 19 bytes after its indexed header are zero:

| Type | Field |
|---|---|
| header | indexed header |
| 19 × u8 | zero |
| u32 | count `c`, at least `n` |
| reference | its record of type `E276745D-D84E-40D5-88BC-8C94DD4ACCDF` |
| u8 | `0` |
| u32 | parameter count `n` |
| `n` references | the parameters |
| reference | the component aggregate |

The record of type `E276745D-D84E-40D5-88BC-8C94DD4ACCDF`, type version `1`, is 44 bytes: the indexed header, eight zero bytes, `u8 1`, u32 `1`, the parameter collection, and nine zero bytes. `base_feature_parameter_collection` in [the layout tables](../../layouts/f3d.md#base_feature_parameter_collection) gives the offsets of the collection for `n = 0`, and each parameter reference adds eleven bytes before the component-aggregate reference. `base_feature_parameter_collection_companion` gives the offsets of the record of type `E276745D-D84E-40D5-88BC-8C94DD4ACCDF`.

**Component aggregate.** The component aggregate of type `E03784ED-5E19-4E14-B9F2-3B07017018CD`, type version `23`, stores these fields when its property-group count `G` is `0`. `L` is the code-unit count of the component name. `base_feature_component_aggregate_prefix` in [the layout tables](../../layouts/f3d.md#base_feature_component_aggregate_prefix) gives the offsets up to the code-unit count of the component name, and `base_feature_component_aggregate_tail` the offsets after its code units.

| Type | Field |
|---|---|
| header | indexed header |
| 8 × u8 | zero |
| u8 | `0` |
| u32 | `1` |
| u8 | `0` |
| u8 | `1` |
| f32 | `1.0` |
| 5 × reference | records of types `8EF00D65-F18D-4179-A644-FE0CA39943D6`, `878C70A7-15B8-4B0B-B1B7-C2A7A23CC45C`, `1E650EA7-07C5-4111-B639-7DEE3A659799`, `F670456D-872C-4818-95E9-DE115B264ACA`, `B4CDE096-07DE-4272-BA4A-B257EFE0B470` |
| reference | the origin container |
| 2 × reference | records of types `64435F6E-077A-4f6b-A7B6-537BF84BA414`, `BF7A6B8B-6E56-4C84-8882-1E8A1C1FE487` |
| u32 | property-group count `G` |
| u64 | next value of the persistent-identity counter: greater than every identity of the persistent-id table, `300` when the table holds none, and `301` in a `Base Feature` design |
| reference | record of type `AD3F9695-7FDF-4708-AE05-B21309CDE969` |
| reference | the parameter `Body` owner (type `CD57BC48-50EC-47DC-975A-FB6DEA72F4DA`) |
| reference | record of type `91461D14-4F77-44B2-9E79-8B052566D9CE` |
| u32 | `1` |
| LP-UTF16 | `arrangementsContainer` |
| 3 × reference | the record of type `60F93DE2-6329-4598-A6AF-096AC63E627C`, the timeline context, the record of type `7E84430B-74C7-4B67-92D0-4131A0B79109` |
| u8 | `0`, a null reference |
| reference | record of type `FA21074E-32D2-4DC9-9E77-8F53D7E7D96B` |
| u8 | `0`, a null reference |
| reference | record of type `3978701C-58EC-401A-8D24-A6FF4103DC24` |
| 6 × u8 | zero |
| header | paired indexed header |
| 8 × u8 | zero |
| 2 × reference | records of types `0C5DAB90-715E-49EA-A56E-E30F2328F43E`, `47C245A2-2DBE-4B1F-9C56-762F373BB0C8` |
| 4 × f64 | `-1.0` |
| 2 × reference | records of types `AC202226-A700-462A-BC41-13631C9E95D5`, `596C8B98-D176-4E40-B294-6404BAD566BC` |
| reference | the design `Body` owner (type `CD57BC48-50EC-47DC-975A-FB6DEA72F4DA`) |
| 3 × reference | records of types `0DBF95ED-82D2-4CC4-936D-642370679CBB`, `FCB17D75-8538-4E8E-BDBE-CB4FE2120DB7`, `77EF6384-409E-498D-8167-BCA537533B35` |
| reference | the parameter collection |
| u8 | `0`, a null reference |
| 4 × reference | the record of type `30DCFC57-8E13-405B-9295-5CF74AC1FB39`, the sketch collection, the records of types `372234A0-2A6C-4122-8047-E74DBA04F326` and `A8635B5F-1E2C-45FD-8BA9-0173B0FEB75E` |
| u8 | `0` |
| u32 | `0` in the root component |
| 4 × f32 | component colour: red, green, blue, and alpha `1.0` |
| reference | the Protein asset manager |
| LP-UTF16 | physical-material instance GUID, 36 code units |
| LP-UTF16 | physical-material library `C1EEA57C-3F56-45FC-B8CB-A9EC46A9994C` |
| u32 | `0` |
| LP-UTF16 | physical material `PrismMaterial-022` |
| u8 | `1` |
| reference | record of type `F9CB8717-EB86-47F2-AAA7-39E142C57A09` |
| LP-UTF16 | GUID of 36 lowercase code units |
| cross-segment reference | the ACT component record |
| reference | the component naming space (type `904F885E-D859-4755-A7EF-6EBED8732FAD`) |
| u8 | `0` |
| LP-UTF16 | GUID of 36 lowercase code units |
| LP-UTF16 | component name, `L` code units |
| u8 | `0` |
| reference | the root instance (type `CE2913AA-CFE0-4F04-9102-24424ED3BCFA`) |

The record is `904 + 2L` bytes. The two lowercase GUIDs occur in no other record or archive member. The physical-material instance GUID is also the material GUID of each body-reference record. The component name is the name of the ACT component record. The colour components are multiples of `0.01`. Each reference slot of the aggregate can hold a null reference of one byte. The u32 before `arrangementsContainer` counts named references, each an LP-UTF16 name and one reference. The aggregate of a component with mesh bodies stores a second one, `netfabb.mesh_body`, which names its mesh collection. The u32 before the component colour can be greater than `0` in a component that is not the root. The decoder reads the aggregate that owns a mesh collection in this form to its last byte. For another form, or a nonzero u32 before the colour, it reports `mesh.owner-bytes-uninterpreted`. Each property group is inserted between the property-group count and the counter value, and moves every later field by its length. §3.1 "**Component property groups.**" gives the form of a group.

**Origin records.** The origin point, the three origin axes, and the three origin planes share a head and a tail around their geometry. Every coordinate is a centimetre value. `base_feature_origin_point`, `base_feature_origin_axis`, and `base_feature_origin_plane` in [the layout tables](../../layouts/f3d.md#base_feature_origin_point) give the offsets.

| Type | Field |
|---|---|
| header | indexed header |
| 9 × u8 | zero |
| u8 | `1` |
| u32 | `1`, the property count |
| LP-ASCII | `EntityGenesis` |
| LP-ASCII | `IntrinsicMetaTypeuint64` |
| u64 | `0` |
| — | the geometry of the record |
| 5 × u8 | zero |
| u32 | `0xffffffff` |
| u8 | `1` |
| LP-UTF16 | name |
| 3 × u8 | `00 00 01` |
| 8 × u8 | zero |
| reference | the `AssetSettings` record (type `23FD63FB-4EBE-4c85-A42B-5D9809AA3499`) |
| 2 × u8 | zero |
| f32 | `1.0` |
| f32 | `1.0` for the point and the planes, `1.3` for the axes |
| 5 × u8 | zero |
| reference | the origin container |

| Record | Geometry | Names |
|---|---|---|
| origin point, type `0E18EEF2-0D6F-480C-997E-5EBC7369AE5F`, version `0`, 165 bytes | f64 point `(0, 0, 0)` | `O` |
| origin axis, type `19031004-3AB6-4D13-ABBF-C51EE214688D`, version `0`, 205 bytes | f64 origin `(0, 0, 0)`, f64 unit direction, f64 `0.175`, f64 `2.25` | `X`, `Y`, `Z`, with the directions `(1, 0, 0)`, `(0, 1, 0)`, `(0, 0, 1)` |
| origin plane, type `8D424E29-DE23-4B1F-A3AD-84C52A497D1A`, version `1`, 252 bytes | u32 `0`, f64 `0.25`, f64 `0.25`, u8 `0`, f64 origin `(0, 0, 0)`, f64 unit u direction, f64 unit v direction, f64 `2.0`, f64 `2.0` | `XY`, `XZ`, `YZ` |

The plane normal is the cross product of the u and v directions. The plane `XY` stores u `(1, 0, -0)` and v `(-0, 1, 0)`, the plane `XZ` stores u `(0, 0, 1)` and v `(1, 0, 0)`, and the plane `YZ` stores u `(-0, 1, 0)` and v `(0, -0, 1)`. A component number written `-0` is the f64 negative zero.

**ACT segment of a Base Feature design.** The ACT segment (`FusionACTSegmentType`, segment ID `1`, segment type code `5`) holds the component and instance records that the Design stream names across segments. Its type table registers these types:

| Type GUID | Base-type GUID | Version | Add-in | Role |
|---|---|---|---|---|
| `8EF12734-4D22-4F6A-8A80-1462E6B40A13` | `98542EB9-A4F2-4137-A808-DBB5B3CD6159` | 1 | `ACT` | ACT table |
| `596618BE-CD74-4BC9-A627-2DA799696C2D` | `5EAF2F0F-4AEE-4f20-B569-119A7BD1F36D` | 0 | `CommonData` | components root |
| `D956D02C-2806-4E57-8B2E-EFA323A5C2B8` | `63D6AD42-466A-40B7-9CCD-EB21BC500EF6` | 0 | `CommonData` | component record |
| `ABC8C0E3-50FB-4E8C-AFF3-116759A36073` | `19E286C3-1C58-4F13-8050-3F00EC2F1562` | 0 | `ACT` | aspect entry |
| `F01D16CF-95D5-4239-A488-00448AC88023` | `A7AEA631-985B-4DD1-8CE2-DE2C-14B54081` | 0 | `CommonData` | naming-space link |
| `F3E2665C-F3E1-4BA7-8676-8B90579B56D3` | `5EAF2F0F-4AEE-4f20-B569-119A7BD1F36D` | 1 | `CommonData` | instances root |
| `96E1B59A-1989-4493-AA92-67E6072135F6` | `63D6AD42-466A-40B7-9CCD-EB21BC500EF6` | 0 | `CommonData` | instance root |

The table also lists, with empty entity-ID runs, `98542EB9-A4F2-4137-A808-DBB5B3CD6159` (no base, version `0`, no add-in), `5EAF2F0F-4AEE-4f20-B569-119A7BD1F36D` (base `E47053DB-8AF6-4521-81D6-523964C0C97A`, `1`, `CommonData`), `E47053DB-8AF6-4521-81D6-523964C0C97A` (base `CB844AB6-240D-4fc9-9C9F-3679DC896D6F`, `0`, `DataModel`), `CB844AB6-240D-4fc9-9C9F-3679DC896D6F` (base `98542EB9-A4F2-4137-A808-DBB5B3CD6159`, `1`, `DataModel`), `63D6AD42-466A-40B7-9CCD-EB21BC500EF6` (base `CB844AB6-240D-4fc9-9C9F-3679DC896D6F`, `0`, `CommonData`), `A7AEA631-985B-4DD1-8CE2-DE2C-14B54081` (base `834C9DEF-4C39-4587-A08D-A5BD1267B7B4`, `0`, `CommonData`), `834C9DEF-4C39-4587-A08D-A5BD1267B7B4` (base `CB844AB6-240D-4fc9-9C9F-3679DC896D6F`, `2`, `DataModel`), `19E286C3-1C58-4F13-8050-3F00EC2F1562` (base `4624CDED-E181-493B-BC82-3372738D683C`, `0`, `ACT`), `4624CDED-E181-493B-BC82-3372738D683C` (base `98542EB9-A4F2-4137-A808-DBB5B3CD6159`, `1`, `ACT`), `3AFBE085-BFA1-4DA6-BE71-45A6C61ECB99` (no base, `1`, no add-in), and `70BD8285-AEDC-4E05-9632-B8B57FEA1E42` (no base, `0`, no add-in).

An ACT key `<s>_<r>` names record `r` of the segment with ID `s` of the same asset. The name `0_<index>` of a body-reference record is its ACT key. The records, for a design with one result body, are:

| Index | Record | Layout |
|---|---|---|
| 0 | ACT table, 741 bytes and its entries | header; 4 zero bytes; LP-ASCII `ACTTable`; 2 zero bytes; u32 entry count `E`; `E` entries of a reference to an aspect entry and its LP-UTF16 key, in ascending byte order of the key; LP-UTF16 the Design per-asset manifest's second asset GUID; LP-UTF16 GUID equal to one of the six aspect GUIDs that follow; u32 `0`; u32 `6`; six pairs of LP-ASCII aspect name and LP-UTF16 GUID |
| 1 | components root, 75 bytes | header; 4 zero bytes; LP-ASCII `ACTComponentsRoot`; 2 zero bytes; LP-ASCII `ACTComponentsRoot`; u32 `1`; the component record; `00` |
| 2 | component record, `73 + 2L` bytes | header; 10 zero bytes; the naming-space link; LP-UTF16 key `1_2`; a cross-segment reference to the Design component aggregate; LP-UTF16 component name of `L` code units; `00`; the instance root |
| 3 | aspect entry of the component record | the six-aspect form, key `1_2` |
| 4 | naming-space link, 56 bytes | header; 10 zero bytes; a cross-segment reference to the Design component naming space (type `904F885E-D859-4755-A7EF-6EBED8732FAD`); 9 zero bytes; the component record |
| 5 | instances root, 96 bytes | header; 4 zero bytes; LP-ASCII `ACTInstancesRoot`; bytes `00 00 01` and 7 zero bytes; the instance root; u32 `1`; LP-ASCII `ACTInstancesRoot`; u32 `1`; the instance root; `00` |
| 6 | instance root, 200 bytes | header; 4 zero bytes; LP-ASCII `ACTInstanceRoot`; 3 zero bytes; u32 `6`; the six aspect names as LP-ASCII; `00`; the instance root itself; `00`; the component record; LP-UTF16 key `1_6`; `00`; a cross-segment reference to the Design root instance (type `CE2913AA-CFE0-4F04-9102-24424ED3BCFA`); u32 `0`; the component record; 2 zero bytes |
| 7 | aspect entry of the instance root | the six-aspect form, key `1_6` |
| 8, 10 | aspect entries of the design and the parameter body-reference records | the four-aspect form, keys `0_<index>` |

`base_feature_act_table_prefix`, `base_feature_act_components_root`, `base_feature_act_component_record_prefix`, `base_feature_act_component_record_tail`, `base_feature_act_naming_space_link`, `base_feature_act_instances_root`, `base_feature_act_instance_root`, and `base_feature_act_aspect_entry_prefix` in [the layout tables](../../layouts/f3d.md#base_feature_act_table_prefix) give the offsets of these records.

An aspect entry of type `ABC8C0E3-50FB-4E8C-AFF3-116759A36073` is the header, ten zero bytes, a u32 aspect count `A`, `A` pairs of LP-ASCII aspect name and LP-UTF16 GUID of 36 code units, and its LP-UTF16 key. The six-aspect form (583 bytes) lists `Appearance`, `Geometry`, `PhysicalMaterial`, `Properties`, `StructureChange`, and `Transform`; the four-aspect form (403 bytes for a five-unit key) lists the first four. The ACT table lists the same six aspect names. In the entry with key `1_6`, the aspects other than `Properties` store one GUID. In the entry with key `1_2`, the `PhysicalMaterial` and `Transform` aspects store one GUID. Each further result body adds one four-aspect entry for each of its body-reference records. Every other aspect GUID occurs once in the archive.

Each record below holds one cross-segment reference. The cross-segment references between the Design segment and the ACT segment are:

| From | To |
|---|---|
| Design record of type `549FBB80-B890-473E-A5C0-415D3D9BF4E6` | ACT component record |
| Design component aggregate | ACT component record |
| Design component naming space | ACT naming-space link |
| Design root instance | ACT instance root |
| ACT component record | Design component aggregate |
| ACT naming-space link | Design component naming space |
| ACT instance root | Design root instance |

A cross-segment reference is 15 bytes: `01`, the u64 target record index, `00`, `01`, and the u32 target segment ID.

The MetaStream header of each of the three segments stores the segment type as both type names, add-in `Fusion`, and the segment type code `1` (Design), `5` (ACT), or `6` (Browser) followed by u32 `0`. The streams of a segment are in the archive folder `<segment type>1`: `FusionDesignSegmentType1`, `FusionACTSegmentType1`, and `FusionBrowserSegmentType1`. The ACT named-entity ID list holds records 0, 1, 5, and 6, and the ACT segment stores no paired header. In a design with one result body, the ACT next-entity-ID counter is `12`. Every GUID of the ACT segment is lowercase.

**Record indices of the roster.** The roster leaves the record indices 8, 9, 35, 179 to 183, and 216 to 218 unused. The MetaStream next-entity-ID counter is greater than every record index. The named-entity ID list holds the records that store an LP-ASCII name after four zero bytes: records 0, 1, 4, 43, 44, 45, 46, 161, 177, 184, 185, 186, and 191. The secondary index has one entry for each record that stores a paired header, with the BulkStream offset of that header.

**Fixed records of the roster.** Apart from their indexed headers, the records below up to record 184 other than record 19 have the same bytes in every `Base Feature` design. Record 19 has the bytes below, an empty alternate `Body` owner list, in every `Base Feature` design with no sheet result body; the paragraph on record 19 after "**`Body` owners.**" gives its form with a sheet result body. Records 191, 194, and 196 have the same bytes in every `Base Feature` design with one solid result body. Their forms in a design with a sheet result body or several result bodies are open item DR-915. [The layout tables](../../layouts/f3d.md) give their offsets and constant values under the named layout records. "Zero bytes" are runs of `00`. A reference to record 0 is the eleven bytes `01`, eight zero bytes, `00 00`.

| Index | Type, version, length | Content | Layout record |
|---|---|---|---|
| 2 | `3B9288E7-E1DE-414D-90BD-1C0CDAC77EB1`, 0, 22 | header and zero bytes | `base_feature_zero_record` |
| 4 | `BC84911E-A581-4E51-ABE4-B0F681CFED06`, 1, 77 | components root: LP-ASCII `ComponentsRoot` twice, count `1`, the component aggregate | `base_feature_components_root` |
| 5 | `F9CB8717-EB86-47F2-AAA7-39E142C57A09`, 1, 36 | the component aggregate | `base_feature_aggregate_link_25` |
| 6 | `904F885E-D859-4755-A7EF-6EBED8732FAD`, 1, 52 | component naming space: a cross-segment reference to the ACT naming-space link, the component aggregate | `base_feature_component_naming_space` |
| 10 | `5275CBA4-3D7D-40DC-A651-1DFF3FC8AFBF`, 4, 115 | sketch collection: one property `crv_tag_id_idx` of type `IntrinsicMetaTypeuint64` with value `100`, record 22, the component aggregate | `base_feature_sketch_collection` |
| 11 | `A8635B5F-1E2C-45FD-8BA9-0173B0FEB75E`, 3, 70 | two flag bytes `1`, record 21, the component aggregate | `base_feature_record_11` |
| 12, 37 | `FCB17D75-8538-4E8E-BDBE-CB4FE2120DB7`, 1, 42; `AD3F9695-7FDF-4708-AE05-B21309CDE969`, 1, 42 | a flag byte `1`, the component aggregate | `base_feature_flagged_aggregate_link_42` |
| 13 | `596C8B98-D176-4E40-B294-6404BAD566BC`, 3, 46 | a flag byte `1`, the component aggregate | `base_feature_flagged_aggregate_link_46` |
| 14, 16, 20, 21, 22 | `AC202226-A700-462A-BC41-13631C9E95D5`, `77EF6384-409E-498D-8167-BCA537533B35`, `30DCFC57-8E13-405B-9295-5CF74AC1FB39`, `47C245A2-2DBE-4B1F-9C56-762F373BB0C8`, `0C5DAB90-715E-49EA-A56E-E30F2328F43E`; each version 0, 41 | the component aggregate | `base_feature_aggregate_link_41` |
| 15 | `0DBF95ED-82D2-4CC4-936D-642370679CBB`, 0, 45 | the component aggregate | `base_feature_aggregate_link_45` |
| 19 | `372234A0-2A6C-4122-8047-E74DBA04F326`, 0, 42 | the alternate `Body` owner list, empty, and the component aggregate | `base_feature_alternate_owner_list_empty` |
| 23 | `F670456D-872C-4818-95E9-DE115B264ACA`, 0, 59 | count `1`, paired header, the component aggregate | `base_feature_paired_record_23` |
| 32, 33 | `64435F6E-077A-4f6b-A7B6-537BF84BA414`, `BF7A6B8B-6E56-4C84-8882-1E8A1C1FE487`; each version 0, 55 | paired header, the component aggregate | `base_feature_paired_aggregate_link_55` |
| 34 | `8EF00D65-F18D-4179-A644-FE0CA39943D6`, 5, 80 | record 39, two flag bytes `1`, f32 `1.0`, paired header, the component aggregate | `base_feature_record_34` |
| 36 | `878C70A7-15B8-4B0B-B1B7-C2A7A23CC45C`, 3, 60 | a flag byte `1`, f32 `1.0`, paired header, the component aggregate | `base_feature_record_36` |
| 38 | `3978701C-58EC-401A-8D24-A6FF4103DC24`, 0, 62 | two flag bytes `1`, paired header, the component aggregate | `base_feature_record_38` |
| 39 | `91461D14-4F77-44B2-9E79-8B052566D9CE`, 0, 60 | paired header, the component aggregate | `base_feature_record_39` |
| 40 | `1E650EA7-07C5-4111-B639-7DEE3A659799`, 0, 61 | two flag bytes `1`, paired header, the component aggregate | `base_feature_record_40` |
| 41 | `7E84430B-74C7-4B67-92D0-4131A0B79109`, 0, 72 | a flag byte `1`, paired header, count `1`, record 42, the component aggregate | `base_feature_record_41` |
| 42 | `074F9459-89C2-4B7D-8AB4-DCE67AE944FE`, 1, 67 | the Protein asset manager, paired header, record 41 | `base_feature_record_42` |
| 44 | `D50DCC35-42CC-4E7D-9B81-4EB8252712D0`, 0, 85 | component instances root: LP-ASCII `ComponentInstancesRoot` twice, count `1`, the root instance | `base_feature_component_instances_root` |
| 45 | `0FAF9824-8ECA-45ED-B199-589022ED5F6D`, 9, 114 | LP-ASCII `VisualAnalyses`, two references to record 0, paired header, LP-ASCII `VisualAnalyses` | `base_feature_visual_analyses` |
| 46 | `A1675506-5D2D-47a5-8AD2-8FD5CE946DA0`, 0, 103 | unit-system root: LP-ASCII `UnitSystems`, count `6`, the six unit-system records in roster order | `base_feature_unit_system_root` |
| 161 | `778FECF0-46E7-4EB8-A8D0-52C950CCEAAE`, 0, 48 | LP-ASCII `NamedTrackedEntitySet` | `base_feature_named_tracked_entity_set` |
| 162 | `B4CDE096-07DE-4272-BA4A-B257EFE0B470`, 0, 51 | paired header, the component aggregate | `base_feature_record_162` |
| 163 | `88A5C187-5E68-4318-8A33-3AAA72F9DDB1`, 0, 70 | named-view list: count `4`, the four view-name records | `base_feature_named_view_list` |
| 173 to 176 | `830A2A2B-0AA9-4D6A-ACA1-F7A2B2A06573`, 0, 25 | header and zero bytes | `base_feature_archive_entry_name` |
| 177 | `C170F594-38B1-4C2A-B649-7FE0164C44E3`, 0, 99 | LP-ASCII `WorkingModelPlaceholderRoot`, paired header, LP-ASCII `WorkingModelPlaceholderRoot` | `base_feature_working_model_placeholder_root` |
| 178 | `60F93DE2-6329-4598-A6AF-096AC63E627C`, 0, 57 | a flag byte `1`, paired header, the component aggregate | `base_feature_record_178` |
| 184 | `AE9F7FB5-2798-4BE4-8905-F8FB42A07193`, 0, 38 | LP-ASCII `OGSSerializer` | `base_feature_ogs_serializer` |
| 191 | `A2EDAFD4-B122-49CC-AF09-96BE5C57A89D`, 0, `50 + 22N` | bodies root: LP-ASCII `BodiesRoot` twice, count `2N`, the `N` design body-reference records and then the `N` parameter body-reference records | `base_feature_bodies_root` |
| 194 | `FA21074E-32D2-4DC9-9E77-8F53D7E7D96B`, 0, 60 | paired header, the component aggregate | `base_feature_record_194` |
| 196 | `E55D0457-898F-4A8E-B1A5-C85BDBA8794F`, 0, 39 | header and zero bytes: the companion of the snapshot body map | `base_feature_snapshot_map_companion` |

The configuration-table and configuration-rule serializer triggers (records 185 and 186, layout records `base_feature_configuration_table_trigger` and `base_feature_configuration_rule_trigger`) store the LP-ASCII keys `DesignConfigurationTableSerializerTrigger` and `DesignConfigurationRuleSerializerTrigger` and the LP-UTF16 basenames `DesignConfigurationTable.<uuid>.dsgcfg` and `DesignConfigurationRule.<uuid>.dsgcfgrule` of members of `DesignConfigurationTable.BlobParts/`. Each `<uuid>` is a fresh lowercase GUID.

**`Body` owners.** The design `Body` owner (record 7) and the parameter `Body` owner (record 193) are records of type `CD57BC48-50EC-47DC-975A-FB6DEA72F4DA`, type version `4`. With `N` result bodies, each stores, after ten zero bytes and byte `0`, the count `N` twice; a run of `N` references to its body-reference records (design or parameter); byte `1`; its snapshot body-map companion (record 192 or 219); its body map (record 197 in the design owner, the snapshot body map record 195 in the parameter owner); byte `1`; a slot that names record 19 in the design owner and holds a null reference in the parameter owner; byte `0`; the count `N`; the same run of body-reference records; and the component aggregate. The design owner is `81 + 22N` bytes and the parameter owner `71 + 22N` bytes. Layout records `base_feature_design_body_owner` and `base_feature_parameter_body_owner` give the one-body forms. Other forms of the design owner are open item DR-900.

Record 19 lists the alternate `Body` owners: a slot, a set count, byte `0`, a run count, the run of alternate owners, and the component aggregate. With no sheet body, the slot is a null reference and both counts are `0` (layout record `base_feature_alternate_owner_list_empty`). With one sheet body, the slot and the one-element run name the alternate owner of type `3A8E00DC-E342-4C03-8521-846BD9F7513E`, type version `3`, which names the design body-reference record, the design `Body` owner, and record 19.

**Snapshot body-map companions.** The companions of the two `Body` owners (records 192 and 219) are records of type `E55D0457-898F-4A8E-B1A5-C85BDBA8794F`, type version `0`, of `49 + 8n` bytes: a next value, the owning `Body` owner, and a count `n` followed by `n` u64 values (layout record `base_feature_body_map_companion_prefix`). `n` is `F + E`, the sum of the face and edge counts of the owner's result bodies. With one result body, the parameter companion lists `0` to `n - 1`. The values of a parameter companion of several result bodies are open item DR-915. The design companion lists `n` consecutive values, and its next value is its first value plus `n`. With solid result bodies, the design companion's first value is the parameter companion's next value. Each next value is greater than the last listed value; the value of the parameter companion's next value is open item DR-900.

**Body maps of a Base Feature design.** The body map (record 197) stores one pair `(i, design body-reference record index)` for each result body, the design `Body` owner, and the basename `BREP.<uuid>.smbh` of the history stream. The snapshot body map (record 195, type version `1`) stores its companion (record 196), one pair `(i, parameter body-reference record index)` for each result body, the parameter `Body` owner, and the basename `BREP.<uuid>.smb` of the snapshot stream. Each pair is a u64 `i` and a u64 record index, after a u32 pair count `N`; layout records `base_feature_body_map` and `base_feature_snapshot_body_map` give the one-body forms. Both basenames name members of `Breps.BlobParts/`, and their `<uuid>` values are fresh lowercase GUIDs.

**Scene records of a body-reference record.** Each body-reference record names a Scene node, and the Scene node names one record of type `a9dcf6c1-617c-4f65-8302-c6f3a9ebbc4c` and one Scene auxiliary record of type `2343b7ab-a2e0-4c66-8b74-99a05e4c670b`, which also names record 0. Each of the three records stores `u8 1`, the six f64 values `(xmax, ymax, zmax, xmin, ymin, zmin)` in centimetres, and `u8 1` (layout records `base_feature_scene_node`, `base_feature_scene_box`, and `base_feature_scene_auxiliary`). The three records of a design body-reference record store the axis-aligned bounding box of the body. The three records of a parameter body-reference record store the empty box: `-1.7976931348623157e308` in each maximum and `1.7976931348623157e308` in each minimum.

**Root instance.** The root instance (record 43, type `CE2913AA-CFE0-4F04-9102-24424ED3BCFA`, type version `2`, 252 bytes, layout record `base_feature_root_instance`) stores LP-ASCII `rootInstance`, two flag bytes `1`, the component aggregate, an empty property list (byte `1` and count `0`), two LP-UTF16 GUIDs of 36 lowercase code units, a cross-segment reference to the ACT instance root, the component aggregate again, and a reference to record 0. The two GUIDs occur in no other record or archive member. A root instance with a property list is open item DR-900.

**Protein asset manager.** The Protein asset manager (record 1, type `2C54F6D6-5C2B-4C4A-89A2-2AB486EF152D`, type version `0`) lists the asset instances of the Protein package and their reference counts: LP-ASCII `ProteinAssetManager`; the physical-material count `1`; the physical-material instance GUID; `1` and the reference count `2N + 1` of the physical material; the appearance count `a`; `a` appearance instance GUIDs; `a` again and `a` reference counts; and the LP-UTF16 basename `ProteinAsset.<uuid>.protein` of the Protein package. Each GUID is LP-UTF16 of 36 uppercase code units. The record is `254 + 80a` bytes for a basename of 57 code units, and layout record `base_feature_protein_asset_manager` gives the form with `a = 1`. The physical-material GUID is the physical-material instance GUID of the component aggregate and of each body-reference record. With `a = 1`, the appearance GUID is the appearance instance GUID of each body-reference record, and its reference count is `2N`. Both GUIDs are instance GUIDs of the package's `AssetData/AssetTableOfContents.bin` and `AssetData/InstanceProperties.bin`. The basename names the member of `ProteinAssets.BlobParts/`.

**Named views.** The named-view list (record 163) names four view-name records. Records 164 to 171 alternate a camera and a view-name record, and each camera precedes its view-name record. A view-name record (type `1787C882-91E2-4363-9C18-80C98EBE4C77`, type version `0`, layout record `base_feature_view_name_prefix`) stores the LP-UTF16 view name, its camera, and the named-view list. The names are `TOP`, `FRONT`, `RIGHT`, and `HOME`.

A camera (type `736DEAAF-2425-405E-B871-003AAB726295`, type version `5`, 153 bytes, layout record `base_feature_camera`) stores two view extents `w0` and `w1`, the field of view `0.39479111969976155` (`2 atan(0.2)`), the eye point, the target point, and the up direction, in centimetres, among constant words.

| View | Extents | Eye | Target | Up |
|---|---|---|---|---|
| `TOP` | `0.4`, `0.4` | `(0, 0, 0)` | `(-0, -0, -1)` | `(0, 1, 0)` |
| `FRONT` | `0.4`, `0.4` | `(0, 0, 0)` | `(0, 1, 0)` | `(0, 0, 1)` |
| `RIGHT` | `0.4`, `0.4` | `(0, 0, 0)` | `(-1, 0, 0)` | `(0, 0, 1)` |
| `HOME` | `17.744145180927614`, `15.366880495122542` | `d (1, -1, 1) / √3` | `(0, 0, 0)` | `(0, 0, 1)` |

The table gives the default form in a Z-up document.

In each camera, the distance from the eye to the target is `d = 2.5 max(w0, w1)`, so the larger extent fills the field of view. Each camera has a default form, which the table gives, and a fitted form. A fitted camera has the target `c` and fitted extents. The fitted `TOP`, `FRONT`, and `RIGHT` eyes are `c + d (0, 0, 1)`, `c + d (0, -1, 0)`, and `c + d (1, 0, 0)`, and the fitted `HOME` eye is `c + d (1, -1, 1) / √3`. In a design with one result body, the target `c` of a fitted camera is the centre of the axis-aligned bounding box of the body. The extents of the fitted form, and the rule that selects the form of each camera, are open item DR-896.

**`AssetSettings`.** The `AssetSettings` record (record 0, type `23FD63FB-4EBE-4c85-A42B-5D9809AA3499`, type version `17` or `18`; layout record `base_feature_asset_settings` gives the 494-byte form, layout record `asset_settings_v18` gives the 515-byte form, and "**`AssetSettings` forms.**" gives the other forms) stores LP-ASCII `AssetSettings`; two zero bytes; the viewport list; a reference to the document unit system, one of the records 47, 67, 87, 107, 124, and 141; two copies of a view block; a direction pair, the front direction and then the up direction (record offsets 246 and 270); the value `1.8`; the client-type name list; the named-view list; the separator; the lighting environment; the scene centre; the values `1.8`, `1.8`, `1.8`; the scene radius; the same direction pair again (record offsets 434 and 458 in the 494-byte form, and 455 and 479 in the 515-byte form); and record 2. A view block is the camera's two extents, eye point, u32 `1`, target point, and up direction. The view blocks and the scene have a default form and a fitted form. The default form stores the view block of the default `HOME` camera, the scene centre `(0, 0, 0)`, and the scene radius `0`. The fitted form stores the view block of the fitted `HOME` camera, its target `c` as the scene centre, and a scene radius of at least half the diagonal of the bounding box. A design with a fitted `HOME` camera can store the default form. The direction pair is the view direction and the up direction of the `FRONT` named view. It has two forms. A Z-up document stores front `(0, 1, 0)` and up `(0, 0, 1)`. A Y-up document stores front `(0, 0, -1)` and up `(0, 1, 0)`. The second vector of each recognised pair gives an up-axis candidate. When the two pairs differ, the decoder reads the up axis from the first recognised pair, or from the second pair when only the second is recognised, and charges `settings.up-axis-copy-assumed` (DR-1278). A Y-up document stores the eye, target, and up of each default named-view camera (`TOP`, `FRONT`, `RIGHT`, `HOME`) and of the default `HOME` view blocks turned by `(x, y, z) -> (x, z, -y)` from the Z-up form that the table above gives, except that the `HOME` target is the same point in both forms. A fitted `HOME` camera and the fitted `HOME` view blocks of a Y-up document keep the target `c` and turn the eye offset `eye - c` and the up direction in the same way. The `HOME` eye direction of the Y-up form is `(1, 1, 1)`, the form of `(1, -1, 1)` in the table above, and its up direction is `(0, 1, 0)`; the up direction of the `HOME` view blocks equals the stored up direction. The up direction of the pair is the document up axis.

**`AssetSettings` forms.** The viewport list is a u32 count and one viewport for each count: the four i32 values left, top, right, and bottom, with left at most right and top at most bottom. The client-type name list is a u32 count and that many LP-UTF16 names; it stores `JointClientType`. Both counts are `0` in the 494-byte and the 515-byte form. The reference to the document unit system is a null reference of one zero byte, an eleven-byte plain reference, or a 51-byte typed reference. The named-view list and the lighting environment are reference slots: each stores a null reference of one zero byte, a plain reference, or a typed reference. A separator lies between the two slots. It starts with a flag byte `0` or `1` and has three forms: the flag byte alone; the flag byte and five zero bytes, as in the 494-byte form; or the long run: the flag byte, a null or plain reference, a zero u32, and a second null or plain reference. The long run has 27 bytes with two plain references. The six-byte separator and the long run occur only in a record without a typed unit-system reference and without a typed slot. The 515-byte form, whose offsets the layout record `asset_settings_v18` gives, has a plain unit-system reference, two plain slots, and the long run. A design that registers `AssetSettings` at type version `18` stores the long run. The lists and the reference, slot, and separator forms select the offsets. The first reference of the long run names a record of type `D572415C-6C2C-460B-8C84-265C52D89EDF`, and the second a record of type `CC039B2C-C546-4F97-B1EA-2EFF4470D3E6`. The 494-byte form, whose offsets the layout record `base_feature_asset_settings` gives, has a plain unit-system reference and two plain slots. Every other field keeps its width, so each field after a list, a reference, or the separator moves by the width differences before it. The three scene-scale values are `1.8` in every form.

A design that registers `AssetSettings` at type version `0` stores a 393-byte form, whose offsets the layout record `asset_settings_v0` gives. It has no viewport list, no client-type name list, and no separator: the reference to the document unit system follows the two zero bytes after the key, the two view blocks follow that reference without bytes between them, and the first direction pair follows the second view block. The value `1.8`, two zero bytes, the scene centre, the scene scale, the scene radius, and the second direction pair follow. The direction pairs have the two forms of the later versions, and the up direction of each default `HOME` view block equals the stored up direction.

**`AssetSettings` record index.** When the `MetaStream` type table of a Design stream has exactly one row of type `23FD63FB-4EBE-4c85-A42B-5D9809AA3499` and that row lists exactly one entity, the `AssetSettings` record is the record with that index. Otherwise the decoder reads record 0 as the `AssetSettings` record. When the registered record is missing or holds no readable direction pair and record 0 stores a Z-up or Y-up pair, the decoder reads the up axis from record 0 and charges `settings.up-axis-record-zero-assumed` (DR-1265). When only one of the two pairs of record 0 is recognised, or the two pairs are recognised and differ, the decoder reads the recognised pair as for a readable record and charges `settings.up-axis-copy-assumed`.

**Lighting environment.** The lighting environment (record 172, type `d9554b4f-2333-42c2-9495-2148d96f7437`, type version `11`, 261 bytes, layout record `base_feature_lighting_environment`) stores the LP-UTF16 name `Sharp Highlights`; the f32 colour `0.69803923` (`178 / 255`) three times and `1.0`; f32 `1000.0`; u32 `2`; the f32 values `-2.3561945` (`-3π/4`), `9.5`, and `1.0`; a reference to record 0; the LP-UTF16 environment `Studio1`; f32 `1.6973956`; the archive-entry name records 175, 176, 173, and 174; f64 `150.0`; and f32 `0.1`.

**Unit systems.** Records 46 to 160 have the same bytes in every `Base Feature` design. Each of the six groups is one unit-system record of type `21086CE0-C398-4b1b-9CD6-86F092429833`, type version `2`, followed by its members. The unit-system record stores, after ten zero bytes, the LP-ASCII name, the LP-ASCII description, u8 `1`, the LP-ASCII key `<name>UnitSystemName`, LP-ASCII `NaFusion`, u32 `0`, u32 member count `k`, the `k` member records, and the unit-system root (record 46).

The first two members are records of type `B61F1D39-4984-47b0-9248-3A1113E86FC1`, type version `0`: after ten zero bytes, LP-ASCII `ModelingLength` or `ModelingMass`, LP-ASCII `Modeling Length` or `Modeling Mass`, u8 `1`, LP-ASCII `modelingLengthName` or `modelingMassName`, LP-ASCII `NsCommonData`, u32 `0`, the LP-UTF16 unit name, and the unit-system record. The other members are unit-type records of type `C6EE7300-667E-4ea5-9F61-71F98412DE8B`, type version `0`: after ten zero bytes, the u32 unit-type code, LP-ASCII unit-type name `<T>`, u8 `1`, LP-ASCII `UnitType<T>`, LP-ASCII `NsCommonData`, u32 `0`, the LP-UTF16 unit name, and the unit-system record.

| Records | Name | Description | Modelling length, mass |
|---|---|---|---|
| 47 to 66 | `CmMKS` | `cm modeling length with MKS (m, kg, second, Celsius) units` | `centimeter`, `gram` |
| 67 to 86 | `MmMKS` | `mm modeling length with MKS (m, kg, second, Celsius) units` | `millimeter`, `gram` |
| 87 to 106 | `MMKS` | `standard MKS (m, kg, second, Celsius) units` | `meter`, `kilogram` |
| 107 to 123 | `InchImperial` | `inch modeling length with imperial (foot, lbmass, second, Fahrenheit) units` | `inch`, `ouncemass` |
| 124 to 140 | `Imperial` | `Imperial (foot, lbmass, second, Fahrenheit) units` | `foot`, `lbmass` |
| 141 to 160 | `Custom` | `Custom units` | `millimeter`, `gram` |

The metric groups (`CmMKS`, `MmMKS`, `MMKS`, `Custom`) list 17 unit types, in this order, as code `T` unit: `0 Length meter`, `1 Mass kilogram`, `2 Time second`, `3 Temperature celsius`, `10 Speed MetersPerSecond`, `12 Volume liter`, `13 Pressure pascal`, `14 Force newton`, `15 Power watt`, `16 Energy joule`, `4 Current ampere`, `5 Substance Mole`, `6 Luminosity candela`, `7 Angle degree`, `8 Currency dollar`, `31 Percentage percent`, `33 Pieces pieces`. The imperial groups (`InchImperial`, `Imperial`) list 14: `0 Length foot`, `1 Mass lbmass`, `2 Time second`, `3 Temperature farenheit`, `10 Speed FeetPerSecond`, `13 Pressure PoundsPerSquareInch`, `14 Force lbforce`, `4 Current ampere`, `5 Substance Mole`, `6 Luminosity candela`, `7 Angle degree`, `8 Currency dollar`, `31 Percentage percent`, `33 Pieces pieces`. The member count `k` is 19 or 16.

**Browser segment of a Base Feature design.** The Browser segment (`FusionBrowserSegmentType`, segment ID `2`, segment type code `6`, add-in `Fusion`) holds 31 records, whatever the number of result bodies, and its next-entity-ID counter is at least `31`. Its type table lists the rows below; the last column gives the record indices of a nonempty entity-ID run. The row order varies between designs. Each row with a nonempty entity-ID run is followed by the rows of its ancestor types that no earlier row lists, from the nearest ancestor up. The class tags of the Browser records follow the row order. The table gives the rows in one such order.

| Type GUID | Base-type GUID | Version | Add-in | Records |
|---|---|---|---|---|
| `42A5CADA-9BA3-46AB-800F-E1D821F1836A` | `6AE9DE8C-A6F6-40CB-B13D-4091AEA4968D` | 0 | `BrowserAddInIdentifier` | 3 |
| `6AE9DE8C-A6F6-40CB-B13D-4091AEA4968D` | `01CAE6B2-DF44-4569-A7E8-70486A17F4BD` | 0 | `BrowserAddInIdentifier` | |
| `01CAE6B2-DF44-4569-A7E8-70486A17F4BD` | `98542EB9-A4F2-4137-A808-DBB5B3CD6159` | 1 | `BrowserAddInIdentifier` | |
| `98542EB9-A4F2-4137-A808-DBB5B3CD6159` | | 0 | | |
| `EE6D333C-314E-4825-9FE0-FBEA4018BD0D` | `6AE9DE8C-A6F6-40CB-B13D-4091AEA4968D` | 1 | `Fusion` | 2 |
| `AD60A48F-855F-44F4-94F3-809F40CD4DAA` | `6AE9DE8C-A6F6-40CB-B13D-4091AEA4968D` | 0 | `BrowserAddInIdentifier` | 4 |
| `5BB3CC2D-15CD-406F-BEB4-2506D3250FA1` | `6AE9DE8C-A6F6-40CB-B13D-4091AEA4968D` | 0 | `BrowserAddInIdentifier` | 5 |
| `E165F0A1-0A0B-4E55-BE9F-C53AC3DBA409` | `6AE9DE8C-A6F6-40CB-B13D-4091AEA4968D` | 0 | `Fusion` | 6 |
| `75CB256B-FDDE-44D6-AE08-4DB583875AB7` | `6AE9DE8C-A6F6-40CB-B13D-4091AEA4968D` | 0 | `Fusion` | 7 |
| `192BB6B4-DA9B-4FD4-98C5-6BC67F4C67C4` | `6AE9DE8C-A6F6-40CB-B13D-4091AEA4968D` | 0 | `BrowserAddInIdentifier` | 8 |
| `B3B2A88D-4CDD-4C17-B769-713E339D80A4` | `6AE9DE8C-A6F6-40CB-B13D-4091AEA4968D` | 0 | `BrowserAddInIdentifier` | 9 |
| `ACA1DF11-A07B-4004-A07C-7ACFF54BDA7E` | `6AE9DE8C-A6F6-40CB-B13D-4091AEA4968D` | 0 | `BrowserAddInIdentifier` | 10 |
| `4C26A3DB-5071-4E35-AACE-547B55BFE707` | `F4EEA2F1-81A8-4171-A828-D7940E1B525E` | 0 | `BrowserAddInIdentifier` | 11 |
| `F4EEA2F1-81A8-4171-A828-D7940E1B525E` | `6AE9DE8C-A6F6-40CB-B13D-4091AEA4968D` | 0 | `BrowserAddInIdentifier` | |
| `5137338A-EEB8-489D-BF3A-6708BF003909` | `F4EEA2F1-81A8-4171-A828-D7940E1B525E` | 0 | `BrowserAddInIdentifier` | 12 |
| `0DDFD0D0-9109-4164-B307-068BCF8FE0A5` | `F4EEA2F1-81A8-4171-A828-D7940E1B525E` | 0 | `BrowserAddInIdentifier` | 13 |
| `9200EB53-D06E-4811-953A-9094AD3818E7` | `F4EEA2F1-81A8-4171-A828-D7940E1B525E` | 0 | `BrowserAddInIdentifier` | 14 |
| `80DD69FA-8942-4D8B-9E6C-F7F9D730EA80` | `FEE3F7C7-CEBE-4ED4-9946-453E6298C64E` | 0 | `Fusion` | 15, 16 |
| `FEE3F7C7-CEBE-4ED4-9946-453E6298C64E` | `6AE9DE8C-A6F6-40CB-B13D-4091AEA4968D` | 0 | `BrowserAddInIdentifier` | |
| `21042350-3D57-4270-B0EC-BB9125633E6B` | `6AE9DE8C-A6F6-40CB-B13D-4091AEA4968D` | 0 | `Fusion` | 17 |
| `82167150-660F-4308-89D7-836E444C404B` | `6AE9DE8C-A6F6-40CB-B13D-4091AEA4968D` | 0 | `Fusion` | 18 |
| `2B7BBC49-FCFC-4958-BAC2-7B09D1C9B98C` | `6AE9DE8C-A6F6-40CB-B13D-4091AEA4968D` | 0 | `Fusion` | 19 |
| `2688AD35-7069-4806-B8F0-9BA7462D77A3` | `E483BFF5-54AB-43A2-8032-1E296D254BBF` | 0 | `Fusion` | 20 |
| `E483BFF5-54AB-43A2-8032-1E296D254BBF` | `6AE9DE8C-A6F6-40CB-B13D-4091AEA4968D` | 0 | `BrowserAddInIdentifier` | |
| `DA174979-046B-4658-833D-5F5B8EAA9665` | `802C57C2-EA37-4FAC-A94E-422726AA01FC` | 0 | `Fusion` | 21 |
| `802C57C2-EA37-4FAC-A94E-422726AA01FC` | `6AE9DE8C-A6F6-40CB-B13D-4091AEA4968D` | 0 | `BrowserAddInIdentifier` | |
| `5DFC9F26-73BD-4B58-9BC7-51207A348BD1` | `6AE9DE8C-A6F6-40CB-B13D-4091AEA4968D` | 0 | `Fusion` | 22 |
| `C619506D-F0AF-47DB-8BB8-54E52A2107E3` | `6AE9DE8C-A6F6-40CB-B13D-4091AEA4968D` | 0 | `BrowserAddInIdentifier` | 23 |
| `1BDA73B0-EEFF-41DF-B575-58B448934FF8` | `6AE9DE8C-A6F6-40CB-B13D-4091AEA4968D` | 0 | `BrowserAddInIdentifier` | 24 |
| `2C50B57E-96DC-415E-AB7A-46FC2F7F378D` | `6AE9DE8C-A6F6-40CB-B13D-4091AEA4968D` | 0 | `BrowserAddInIdentifier` | 25 |
| `8F27D836-CBEE-4E17-ABA6-4E2FDBAB3FC4` | `6AE9DE8C-A6F6-40CB-B13D-4091AEA4968D` | 0 | `Fusion` | 26 |
| `E650F5D6-7846-49CC-BDE8-C817111BC32F` | `6AE9DE8C-A6F6-40CB-B13D-4091AEA4968D` | 0 | `Fusion` | 27 |
| `D6CCC7E7-C73C-4A4A-8681-FF6A397CF8F7` | `6AE9DE8C-A6F6-40CB-B13D-4091AEA4968D` | 0 | `Fusion` | 28 |
| `97E7C313-78ED-4711-B12C-50CCF0FF8E1E` | `6AE9DE8C-A6F6-40CB-B13D-4091AEA4968D` | 0 | `Fusion` | 29 |
| `3B7744B1-B605-4BAA-B1DF-E7535A6E9DBE` | `6AE9DE8C-A6F6-40CB-B13D-4091AEA4968D` | 0 | `Fusion` | 30 |
| `33F72249-4935-47EB-8282-B2C3D93546CE` | `A510106D-7CDB-4FC7-9504-6C4137A8A917` | 0 | `Fusion` | 0 |
| `A510106D-7CDB-4FC7-9504-6C4137A8A917` | `155685E8-D562-4A1A-9302-A80F34CEC3C3` | 0 | `BrowserAddInIdentifier` | |
| `155685E8-D562-4A1A-9302-A80F34CEC3C3` | `CB844AB6-240D-4fc9-9C9F-3679DC896D6F` | 1 | `BrowserAddInIdentifier` | |
| `CB844AB6-240D-4fc9-9C9F-3679DC896D6F` | `98542EB9-A4F2-4137-A808-DBB5B3CD6159` | 1 | `DataModel` | |
| `DBD7EE26-FC31-4777-A1D2-A72EB3C65DB9` | `CA22AE6F-CCEF-42D6-91E1-487F6A4EEC3B` | 0 | `Fusion` | 1 |
| `CA22AE6F-CCEF-42D6-91E1-487F6A4EEC3B` | `6AE9DE8C-A6F6-40CB-B13D-4091AEA4968D` | 1 | `BrowserAddInIdentifier` | |

Record 0 is the browser root, record 1 the component node, and record 2 the document-settings folder. Records 3 to 30 are browser entries. A cross-segment reference with segment ID `0` names a Design record. Apart from their indexed headers, the Browser records have the same bytes in every `Base Feature` design with one solid result body, except the order of the browser root's map entries. Browser record 16 and the browser root of a design with a sheet result body or several result bodies are open item DR-915.

A browser entry with `c` children and a kind name of `K` bytes is `115 + 11c + K` bytes (layout record `base_feature_browser_entry` for `c = 0` and `K = 0`). It stores a cross-segment reference to the Design record that the entry shows; its position among the entries of that Design record, from `0`; the child count `c` and the `c` child entries; the Design record again; its parent (the component node, the document-settings folder, or record 10); the browser root; the LP-ASCII kind name, empty for most entries; and u32 `0`, among constant words. Record 29 (layout record `base_feature_browser_document_structure_entry`, 153 bytes) also stores a second reference to its Design record, stores position `2`, and holds a null reference in place of the repeated Design record.

| Records | Design record shown | Parent | Kind name |
|---|---|---|---|
| 2 | 0, `AssetSettings` | component node | |
| 3 | 163, named-view list | component node | |
| 4, 5, 8, 9 | 20, 15, 16, 12 | component node | |
| 6 | 24, origin container | component node | |
| 7 | 45, `VisualAnalyses` | component node | |
| 10 | 13 | component node | `Ns::Comp::RelationshipsBrowserEntry` |
| 11 to 14 | 13 | record 10 | `JointsBrowserEntry`, `Ns::Comp::RigidGroupsBrowserEntry`, `TangentRelationshipsBrowserEntry`, `Ns::Comp::ConstraintsBrowserEntry` |
| 15, 16 | 7 and 193, the `Body` owners | component node | |
| 17, 18, 19 | 34, 37, 36 | component node | |
| 20 | 10, sketch collection | component node | |
| 21 to 26 | 11, 41, 19, 21, 22, 33 | component node | |
| 27 | 178 | component node | |
| 28 | 46, unit systems | document-settings folder | |
| 29 | 6, component naming space | document-settings folder | `Na::DocumentStructureTypeBrowserEntry` |
| 30 | 2 | document-settings folder | |

Records 10 to 14 store positions 0 to 4; record 2 has the children 28, 29, 30 and record 10 the children 11 to 14. Records 15 and 16 have type `80DD69FA-8942-4D8B-9E6C-F7F9D730EA80`. Every other entry has its own type.

The component node (record 1, 464 bytes, layout record `base_feature_browser_component_node`) stores four pairs of a cross-segment reference to a Design record and a u32: (component aggregate, `1`), (component naming space, `0`), (record 23, `0`), (root instance, `0`); a cross-segment reference to the ACT instance root; cross-segment references to the component aggregate, the component naming space, and record 23; the 22 entries 2 to 10 and 15 to 27; a cross-segment reference to the root instance; and the browser root twice.

The browser root (record 0, type `33F72249-4935-47EB-8282-B2C3D93546CE`, 1042 bytes) stores LP-ASCII `PersistBrowserRootId`, a cross-segment reference to the root instance, and two maps (layout record `base_feature_browser_root_prefix` gives the fixed part through the component-node reference):

- the entry map: count `24` and 24 pairs of a cross-segment reference to a Design record and the Browser entry that shows it, one pair for each of the records 1 to 9, 15 to 28, and 30;
- after a reference to the component node, the named-entry map: u32 `2`, and two keys, each a key reference, u32 `m`, and `m` pairs of an LP-ASCII kind name and the entry with that kind name. The key Design record 13 has the five entries 10 to 14. A null reference keys the one entry 29.

The pair of record 1 names the root instance. The pairs of each map and the two keys are in any order. A paired header with the class tag of `CB844AB6-240D-4fc9-9C9F-3679DC896D6F`, 4 zero bytes, LP-ASCII `PersistBrowserRootId`, and `00` close the record. The Browser named-entity ID list holds record 0, and the secondary index holds this paired header.

**Archive members of a Base Feature design.** The archive holds these members besides the three segments and the manifests:

| Member | Content |
|---|---|
| `Breps.BlobParts/BREP.<uuid>.smbh` | the history stream ([`asm.md`](../asm.md)) named by the body map |
| `Breps.BlobParts/BREP.<uuid>.smb` | the snapshot stream named by the snapshot body map |
| `DesignConfigurationTable.BlobParts/DesignConfigurationTable.<uuid>.dsgcfg`, `DesignConfigurationTable.BlobParts/DesignConfigurationRule.<uuid>.dsgcfgrule` | the two bytes `{}` each: an empty table and an empty rule set |
| `ProteinAssets.BlobParts/ProteinAsset.<uuid>.protein` | the Protein package ([`protein.md`](../protein.md)) named by the Protein asset manager |
| `OGS.BlobFolder/OGS/DefaultScene/world` and `stream_mesh_<n>` | the display scene (open item DR-914); `Fusion_mesh_<n>` members can follow |
| `Previews/small.png` | the document thumbnail, when present |
| `Images.BlobParts/` | an empty directory |
| `Properties.dat` (archive root) | four zero bytes |

In a design with one result body, the snapshot stream stores the solved part of the history stream. Its records are the records of the history stream before the history partition, in the same order and with the same topology and geometry, with these differences: the flags word is `2` (bit 0 clear), `scale` is `10.0` where the history stream stores `40.0`, the `body` record stores entity-id integer `-1` where the history stream stores `0`, the body carries no generic-tag attribute (each face keeps its own) and can also omit its timestamp attribute, and the stream ends at `End-of-ASM-data` with no history partition. Each omitted attribute renumbers the later records.

**Names in the B-rep of a Base Feature.** Let `I` be the persistent identity of the `Base Feature` scope. Each result body carries a generic-tag attribute of envelope version `3` with one body group: the length of the decimal text of `I`, the decimal Design id `I`, the body ordinal from `1`, and `0`, `0`. Each face of a result body carries a generic-tag attribute of envelope version `3` with one face group: the number of decimal digits of the token, the decimal token, token integer `0`, one Design reference `-I`, and discriminator `0`. In each body, the face tokens increase by one along the body's lump, shell, and face chains. The first face of the first body has token `0`. The faces of a body with `F` faces that is the only result body therefore have the tokens `0` to `F - 1`.

**History of a Base Feature.** When the `Base Feature` is the only item that commits a state, the `.smbh` history is two `delta_state` records. The root state has identity `2`, previous reference `0`, next reference `-1`, node index `1`, and no bulletin board. The head state has identity `3`, previous reference `-1`, next reference `1`, and node index `0`. It has one bulletin board with owner reference `0` and number `2`. Every change of that board is an insertion, and the insertions name every entity slot of the solved model except slot `0` once each. The `history_stream` preamble stores `stream_size` `3`, its duplicate `3`, `0`, `history_entry_count` (asm-open-items.md HS-02), and the references `-1`, `0`, `1`, `-1`.

**History chain.** The `.smbh` history stores one `delta_state` record for its root state and one for each later state. A later state is a state that a timeline item commits, or a state between the states that two items commit, which no item stores as its current identity ("**History states.**" in "Records of a design with several sketch-driven Extrudes"). The state identities increase from the root state to the head state. A head can store the identity `0` instead: its links put it after the state with the largest identity, and no timeline item stores its identity. The node indices alternate between the two ends of the chain: the head state has node index `0`, the root state `1`, the state before the head `2`, the state after the root `3`, and so on until the two runs meet. The `delta_state` records stand in node-index order. Thus the record of the head state is the first record and the record of the root state is the second record. In a chain of two states, the record of the root state is also the last record. In a chain of three or more states, the last record is the record of a state between the head state and the root state. The previous reference of a state is the node index of the state after it, `-1` for the head state, and its next reference is the node index of the state before it, `-1` for the root state. The root state has no bulletin board. Each other state has one bulletin board with owner reference equal to its own node index and number `2`. The board of a state whose item makes a new body and leaves the bodies of the state before it unchanged holds only insertions, and they insert the entity slots of the records of the new body that the state before it does not hold. A record that the new body shares with a body of an earlier state, such as a surface, is in the state that inserts that earlier body. Each item that commits a state stores the identity of that state as its current history-state identity and the identity of the state before it as its preceding identity ("**History states.**" in "Records of a design with several sketch-driven Extrudes"). Open item DR-1054 holds the board of a state that changes a body of the state before it. The `history_stream` preamble stores `stream_size`, which is usually the identity of the head state, or of the state before a head of identity `0` (asm-open-items.md HS-01), then a value equal to `stream_size` or larger, `0`, `history_entry_count` (asm-open-items.md HS-02), and the references `-1`, `0`, `1`, `-1`. The third reference, `1`, is the node index of the root state.

A bounded-face extent group retains its selected historical face slots in the selected history state, retains its native member identity and the face witness from that state, and anchors at the timeline position after the item that commits that state (`Pinned`), or at `Input` when no item of the document commits it. Its picks resolve only against the stored evaluation at that anchor, keeping no resolved entity when that anchor state is absent. The group selection retains its native rule, member seeds, and face witnesses.

A selected-face Extrude start whose bounded-face recipe resolves to one face slot selects that face in the preceding history state. The preceding state supplies the face witness. The selection keeps its native operand name and preceding-state witness. The selection anchors at the timeline position after the item that commits the preceding state. A missing preceding-state face, or a preceding state that no item of the document commits, keeps the native selection and the entering-state anchor.

**Faces of a consumed body.** The ASM state before a feature still holds a body that an earlier item consumed, and the state of the document at that place omits it ("**States of a document.**"). The body, face, edge, or vertex slots that one operand selects in the ASM state can thus include slots of such a body. The operand selects the entities of its other slots, and an operand without another slot keeps its native identity. The stored topology gives the body that owns a slot through its edge, loop, face, shell, and region records. When it gives one body, the slot is a slot of a consumed body only if that body is consumed and the input state omits it. When it gives no single body, the owner of the slot is open (DR-4445). The decoder then assumes that the slot belongs to a consumed body of the same BREP when the input state omits both, and either the topology of a stored state gives the body as an owner or every stored state that holds the slot also holds the body. It reports `feature.consumed-body-slot-assumed`. The ASM state before a feature also holds the working bodies of the modeling kernel, which every state of the document omits ("**States of a document.**"). A working body can carry the persistent names of a body of the Design, so the names of an operand can select a slot of each. When no state of the document holds a slot of an operand, and the head of the same BREP has a working body, the decoder assumes that the slot belongs to it (DR-4445). It leaves the slot out of the pick and reports `feature.working-body-slot-assumed`. In every other case, a slot that the input state omits keeps the pick at its native identity.

An `Extrude` start face and each geometry limit of its span anchor at the state before the feature. A face operand with one selected face slot selects the one face of the stored input state at that slot. The pick keeps its native operand name and gets the face witness of the preceding state. A limit can also name a whole-body recipe operand. That operand selects the one body of the stored input state at its body slot. When a pick selects no entity, it keeps its native identity and charges `feature.extrude-limit-face-unresolved`. A geometry limit whose face slot lies outside the stored input state, on a face that lacks a Design reference of prefix operand zero of its recipe, gets no witness, and a second loss of this code reports it (DR-4704A). The plane of this face gives no travel direction to the `Extrude`. A nonzero target offset still runs along the outward normal of this plane, as an assumption that `feature.extrude-target-offset-assumed` reports (DR-4704A). The loss for the missing entity gives one of these reasons:

- The decoded design holds no input state for the feature.
- The selected slot matches no entity, or more than one entity, of the input state.
- The bounded-face recipe of the operand binds no complete face boundary of the state before the feature, and has no own face there.
- The bounded-face recipe binds more than one complete face boundary. The loss names the face slots of these boundaries.
- The face operand selects no face slot.
- The native record is not a face operand that the decoder reads.

A `Shell` removed-face selection anchors at the state before the feature. Each removed-face pick resolves against that stored input state through the face slot selected by its face operand or, when the group's recipes do not resolve and the transition wall comparison yields one face slot, through that slot. The pick keeps its native operand name and gets the face witness of the input state. When the wall comparison yields several face slots, the group selects these faces together, and each face is one pick that its face witness identifies in the input state. When a `Shell` removed-face pick selects no unique face of the input state, it stays native and charges `feature.shell-removed-face-unresolved` with the same diagnostic reason rules as `Extrude`.

**States of a document.** Each `.smbh` history numbers its states on a counter of its own, and two histories of one document can store states with equal identities. The state after a timeline item is the stored state whose identity is the item's current history-state identity. It lies in the history that stores a state with that identity. Where several histories store one, it lies in the ASM history that the item's parameter scope selects through its persistent identities ("**Persistent-id table.**"), or else through its body-map entity suffix, whole-body recipe, or edge-selection recipe (§3.1, "A body-map entity suffix between a history-bearing parameter scope"). An item to which the linked-scope table ("**Linked-scope table.**") links scopes that are parts of the item commits the states of these scopes too. Where linked scopes follow the item as features and the item stores a state, one of the item and these features commits the state of a part: the last one that changes the history of the part from a state below the state of the part, or the first one that changes this history where none does so. The item commits it where none of them changes this history. The state after the item is, in each of their histories, the highest of these states, and the state before it is the state before the lowest. The state before the item is the state of that history whose identity is the item's preceding identity; where that history stores no such state at or below the current identity, it is the stored state of that history with the largest identity below the current identity. An item whose preceding identity equals its current identity changes no state of its history: the state before it is the state after it. Where no one history is found for the identity of such an item, and the item is stored geometry without a body and without a mesh, such as a zero-body derived base or `Base Feature` scope, the decoder states the state that each history holds at it, and reports `history.state-held` where the stored identities do not prove that state. Each other state of a history is the state after at most one item. The states of the items of one history tile its chain: the state after each item of the history other than the last is the state before the next later item of the history, or a state below it. At each timeline position before the first item of the history, the history holds the state before that item. That state can hold a body; which timeline item makes that body is open (DR-1071), and the decoder keeps the body in each earlier state that holds that history state. It reports `history.state-inferred` for the earlier states that hold such a body where the state after the nearest earlier item that changes a state is read. Where that state is unread, the states before the unread item can hold a body that the unread item makes, and the decoder reports `history.state-unread`, which names the history. A history can store states between the states of two of its items and after the state of its last item that no item stores as its current identity; open item DR-1071 holds their relation to the timeline. Where no timeline item after the last item of the history can hold such a state (each later item stores a state of another history, changes no state, or is stateless) and the records of the head of the history equal the current geometry, the head is the state after that last item, as a pattern of several instances stores a state for each instance and one above the state of its scope tail; the decoder evaluates that item at the head, so the evaluation includes those states, and charges no loss for them. No loss names the states after the last item where they change no geometry: each entity slot that one of them changes holds, in the head and in the state of the last item, a record of equal content apart from its attribute pointer, or an attribute record or no record in each. The geometry of the current state is then the same for each reading of these states. A `RemoveBody` timeline item whose scope tail stores no state id is the one item that takes the head, like an item with no scope tail, where it is the only such item after the last item of the history of the deleted bodies and the history stores a state above that item. A head of identity `0` is the state of no item: where the history has one, such an item takes the state before that head, if that state is above the last item. The history of the deleted bodies is the history that the parameter scope of the item selects; where the scope selects none, the item takes no state and the decoder charges `history.state-unread`. After an item, each other history holds the state that this tiling reaches at the item, and a history whose last item is earlier holds the state after that last item. A timeline item whose scope tail stores no current identity commits no state to a history. An item that stores no current identity and creates, moves, or re-owns occurrences (a new component, a paste, a joint, or a position capture) changes no ASM history: the state after it is the state that each history holds at that point of the timeline, the state before the next later item that commits a state. The stored identities prove this for a history in three cases: the last earlier item of the history stores the current identity `N` and the next later item stores the preceding identity `N`; no later item of the history follows, and the head of the history has the current identity of the last earlier item; or no earlier item of the history precedes, the next later item stores the identity of the first state of the history as its preceding identity, and the decoder reads that state to hold no body. Of an item with several scopes, the scope with the highest state in the history gives the current identity, and the scope with the lowest gives the preceding identity. The next later item proves nothing when it stores no preceding identity. An earlier or later item proves something only where stored data names the history of its scope: no other history stores a state with the current identity of the scope, or the persistent identities, the stored result bodies, or the body-map entity suffix of the scope select the history (§3.1). A preceding identity that the item itself stores must be the state of one history at the item. A document with a BREP blob that the decoder cannot open, or whose history it does not read, proves nothing. When the identities do not prove it for each history, the decoder reports `history.state-held`. The operation tables state the occurrence poses before and after it (§1.4, "Occurrence poses through the timeline"). Where the tables do not state all that such an item changes, or the item gives an occurrence another owner, the decoder charges `history.state-poses-assumed` for it: the states before the item take the current membership, and the current pose of each occurrence whose poses no table states. An item that only creates the occurrences that it places, where no earlier item places one of them, raises no such loss: it moves no other occurrence, and each occurrence that it creates exists only in the states from the item on, so the states before the item hold no pose of it. In a standalone document, the states take the poses of a table that states the pose of an occurrence after every item since its creation, or since the cut-and-paste that made its path. Where the entry of the table at the cursor differs from the current placement, the decoder assumes that the occurrence moved after the last item without a captured position, and `history.state-poses-assumed` names each state from the creation of the occurrence on other than the current state. A table is not used where no table states the poses of a containing occurrence, so that the two cannot be compared. Each state from the creation of the occurrence on then takes the current placement, and `history.state-poses-assumed` names each such state other than the current state, with the reason. DR-1253 names the forms that keep the current placement without a loss. A `RemoveBody` item that stores no current identity, and that consumes each body it selects, changes no ASM history where the stored states meet at it: in each history of its bodies, the state after the last earlier item of the history is the state before the next later item, or, where no later item commits a state, the head or a state whose records every later state holds. A later state holds the records of the state before it where each change of its board is an update to a record of equal name and fields, as where it stores a timestamp attribute again. A history of its bodies that no earlier item changes holds the state before its first item, or its head where it has no item, at the `RemoveBody` item, if no item before that first item has a state that is not read, and no further `RemoveBody` item without a current identity that can change the history stands between the two. The state after the item is the state that each history holds at that point of the timeline, without the bodies that the item consumes. The `Remove` of a component, a mesh import, and the context of a derive whose plain-reference tail links no scope ("**Items without a history state.**") store no current identity. The decoder takes such an item to change no ASM history and to move no occurrence, states the state after it in the same way, and reports `history.state-held` when the stored identities do not prove it in the same way. It reads another item that makes or changes bodies in the same way where the item was never computed: its scope tail stores neither a current nor a preceding identity, sets the no-result flag `s0`, and leaves state bytes 0 and 1 and the rolled-back flag `s1` clear ([DR-1032](../f3d-open-items/1-container-header-and-design-records/DR-1032.md)). A `Form` that holds T-spline bodies can store the same tail, so a `Form` without a history state has no evaluation and carries `history.state-unread`. A `Remove` ends the existence of an occurrence. The decoder gives every state the current occurrence membership, and `history.state-poses-assumed` names each `Remove`. Where one `Remove` or derive context is the only item with no read scope tail between two items of a history whose stored states do not meet, or after the last item of a history that stores a state above it, the decoder takes the item to store that state and reports `history.state-inferred`. Where several items with no read scope tail lie there, a `Remove` or derive context among them has no evaluation, and the decoder reports `history.state-unread` for it. Which item stores such a state is open (DR-1071). Any other item with no current identity has no evaluation and the decoder reports `history.state-unread`. When the saved rollback marker stands before a timeline item, the history stores no state with an identity above the current identity of the last item before the marker that commits a state. The head state of each history holds the records of the current geometry of its blob, the bodies that a `Combine` consumed-body list, an `Extrude` or `SurfaceStitch` consumed run, a `RemoveBody` companion selection, a `Remove` scope, or a `MeshTessellate` scope names as consumed, and hidden bodies. A consumed body belongs to each state before the item that consumes it. When several items consume one body, the first of these items in timeline order ends it. The item that consumes the bodies of an unlisted `RemoveBody` scope is the one item that owns the scope (§3.1). A PCB item consumes the bodies that the scopes it owns name. A body that these scopes make and consume is in no state before or after a timeline item. The decoder reports `history.state-body-omitted` for it where the item takes the states of the component. Where only scopes that are no timeline item (§3.1) name a body, that item is open (DR-4490). A paste or body-to-component object stands in the timeline as the `Base Feature` scope that it owns. The body-map pair of a consumed body is history-only: it stores no solved body, and no Body-container list names its entity. The container reference that ends the body's own record gives its owner (§3.1). Where the body has no such reference, or the model does not state the component that it gives, the entity-cluster grouping of §3.1 puts the body in the component naming space bound to its entity cluster, with the live bodies that §3.1 puts there, or, for an unbound cluster, in the stored-frame group of its Design stream; the body takes the owner of those live bodies, or the component of that naming space where the group has no live body, and the decoder charges `assembly.component-body-owner-fallback`. The model states a root component that holds no current body as the root definition of the document, which owns the consumed bodies of that component. In a document where one Design stream binds component definitions, the root component is the one component that the root instances of the stream name, or, where they name none or several, the only component that the stream binds. Where the root instances name none or several, and the model states other definitions but not that only component, the entity-cluster grouping gives the owner of a consumed body whose container names that component. In a document where several Design streams bind component definitions, the root definition owns the consumed bodies whose container reference gives the root component of their stream, while the model states no other definition. In a document that binds no component definition, the root definition owns each consumed body that has a container reference, while the model states no other definition. Where neither the container reference nor a group without live bodies gives a component that the model states, the body takes the one owner of the current bodies of its history, and the decoder charges `history.state-owner-assumed`. The states omit a body with no owner by these rules, and, where no container reference gives its owner, one whose group has live bodies of several owners, with `history.state-body-omitted`. Where the parameter scopes of two items that change a history select that history for one current identity, the selection of neither item holds: each item lies in that history or in another history that stores the identity and that no other item selects for it. A hidden body is a body of the head that the current geometry omits and that no timeline item consumes: its history-only body-map pair names no timeline item as its consumer, or no body-map pair names it. A hidden body belongs to each state of its history that stores its records. A body of the head that stores a null ASM body key ([`asm.md`](../asm.md)), that the current geometry omits, and that no body-map pair names is read as a working body of the modeling kernel where another body of the head stores a nonnegative key (DR-4777). An example is the source body that the history of a `CutPasteBodies` scope with a null source reference stores beside the result body. The states after the timeline items omit a working body, and the decoder reports `history.kernel-working-body-omitted` with it. Where an earlier state stores a nonnegative key for the body, the reading is less certain, and the decoder reports `history.state-body-omitted` instead. The body stays a hidden body in two cases: the body maps of the blob select bodies by ordinal, or the history stores the state after a `Base Feature` whose only body entity suffix no body-map pair names, because that suffix can name it (DR-4190). Where a consuming scope (§3.1) selects a hidden body, the timeline item at which the body leaves the states is open (DR-4490). The decoder keeps a body whose owner is known in each of these states and reports `history.state-body-consumer-unresolved`. Where no evaluated state holds the body, it reports `history.state-body-omitted`. The entity-cluster grouping puts a hidden body with a body-map pair in a naming space as it puts a consumed body. Open item DR-1070 holds the history of the state after a timeline item where several histories store its identity and its parameter scope selects none of them or a selection that does not hold. The timeline items, histories, and body maps of the root document of a `.f3z` archive (§1.5) lie in its member, and its states are the states of that member as a document.

**Items without a history state.** The `Remove` of a component has type GUID `D3DC9613-9714-4DBE-99C4-0A76DB3327F1` and the kind `RemoveInstance` or `DeleteInstance`. The context of a derive has type GUID `428956BD-1956-4BAF-A4F8-D01D0C465FF1` and the kind `DerivedContext`. In both records, the history-state word before the LP-UTF16 kind and the preceding history-state identity in the item tail are null. The Remove keeps its native operation and states the declared occurrences selected by its source relation in `f3d:occurrence` ([Removed occurrences](04-presentation-and-occurrences.md)). This selection is independent of the item state; the Remove still has no ASM history state. The associated-reference list in the tail of a derive context is empty, or it holds the context and a `Derived Base Feature` scope. That scope stores the history states of the derive, and it gives the feature of the timeline item. Where the list names a scope that gives no feature to the item, or the tail of the context stores typed references, the item has no evaluation and carries `history.state-unread`. A `Base Mesh Feature` scope stores null current and preceding identities: it adds mesh bodies, which no ASM history holds. A `GenerateFaceGroups`, `CombineFaceGroups`, `MeshCombine`, `MeshPlaneCut`, `MeshReduce`, `MeshRemesh`, `MeshRemove`, `MeshRepair`, `MeshReverseNormals`, `MeshSection`, `MeshSeparate`, `MeshShell` or `MeshSmooth` scope takes mesh bodies and makes mesh bodies, face groups or section curves alone, so with null identities it changes no ASM history: the decoder states the state after it, and reports `history.state-held` where the stored identities do not prove that state. An item whose tail does not read and that lies in no gap of a history is read in the same way. A `Convert Mesh` scope makes a BREP body, and a `MeshTessellate` scope takes one: with null identities, their items have no evaluation and carry `history.state-unread`.

Where the state before a later item of a history is below the state of an earlier item of that history, or is none, the two items contradict the state order of that history, and its states before the later item are not established. A history that shares a body with it loses its states before that item also. Two histories share a body where a timeline item whose state lies in one consumes a body of the other, or where the body maps of both hold one entity suffix, directly or through other histories. The other histories keep their states. The cluster that gives a body-map pair its owner (§3.1) does not join histories: the owner comes from the current state. The state after an earlier item holds no body of a history so stopped, and the decoder charges `history.state-body-omitted` with that history, its bodies, and the two states that do not meet. An item of a stopped history before the later item has no evaluation. The states that a PCB item or a component-mirror item takes from the scopes it owns, other than the state of a scope that takes the timeline position of the item, stop no history. Where such a state lies in a history that a contradiction stops, also through a shared body, the item takes no state of that component and the decoder reports `history.state-unread` for the item; that history and the histories that share a body with it then follow the states of their other items, and stop where these contradict each other. An item that stores no state id and moves, creates, or re-owns occurrences, or removes bodies, takes the state of each history, so it has no evaluation where one history is not established. The decoder reports `history.state-unread` for these items. Where a contradicted history and other histories store the state id of an item, the item lies in one of the others only where the walk stands at that state in it. The stored states do not establish the cause of a contradiction.

**Hidden bodies without a body-map pair.** A hidden body that no body-map pair names takes the one owner of the current bodies of its history. Where the history has no current body of a component, as where later items consume all its bodies, it takes the one owner of the consumed bodies of the history. Both readings charge `history.state-owner-assumed`. The file states no component for the body of a saved free edge: this body gives the owner only where the history has no other current body and no consumed body with an owner. A timeline item that deletes the last face of a body leaves the body record, with a null lump reference, in the later states. A hidden body that no body-map pair names is no body of a state in which its record has no region.

A `CoordinateSystem` item defines construction geometry. An item whose scope tail stores a state id has that state after it. An item that stores no state id changes no ASM body state. Like a joint origin, it forwards the preceding stored evaluation when that evaluation is available. It does not create a body or supply a missing history boundary. Its native construction data stays attached to the feature.

**Picks in a state that is not stored.** Each evaluation of the state after a timeline item applies its delta to the state after the next later item that has an evaluation. Thus the records of the entering state of an item can lie only in the delta of the evaluation of a later timeline item, and the entering state holds them through its base. A pick can name a historical slot of a state that has no evaluation, for example the entering state of an item after an item whose state the walk does not place. Such a pick keeps its native operand name and its witness and states no resolved entity, except for a body selection that the whole-body reference tail rules anchor at the position after a creating feature. They anchor it when each of its picks is a browser node of that one creating feature and each node binds its body slot with no assumption in the entering state of the scope, or binds in the state after that feature. The decoder reports `feature.pick-state-unstored` with the number of such picks of each feature.

A hole-linked `Thread` scope whose preceding state is the `Hole` result extends that hole operation to the thread result state. This relation holds when exactly one thread names the hole in the same Design stream, that thread has no timeline item of its own, both scopes bind the same history, and both scopes have the same nonempty result-body list. The list holds the current bodies, and a consumed body beside a current one is not compared. Where a later item consumes each of these bodies, the list holds the entity slots of the bodies in the history, and the relation holds only where the history of neither scope is inferred. Where no entry of the linked-scope table ("**Linked-scope table.**") that the decoder reads links the `Thread` of such a pair, this is an assumed reading (DR-5824), and the decoder reports `history.hole-thread-state-assumed`. The combined operation starts at the preceding state of the hole.

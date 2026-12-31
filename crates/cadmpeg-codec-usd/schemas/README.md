<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# cadmpeg USD schemas

Five codeless schema libraries state CAD design data in OpenUSD. They are prototypes of the cadmpeg project. They are not OpenUSD or AOUSD schemas, and their names have the prefix `Cadmpeg` and the namespace `cadmpeg:`.

| Library | Content |
| --- | --- |
| [`cadmpegSource`](cadmpegSource/schema.usda) | Source identifiers, user attributes, and attached source files |
| [`cadmpegBrep`](cadmpegBrep/schema.usda) | Names, tolerances, exact carriers, and constructions on `PrelimBrep` |
| [`cadmpegDesign`](cadmpegDesign/schema.usda) | Parameters, sketches, features, selections, persistent names, configurations, stored states, records, and material data |
| [`cadmpegMate`](cadmpegMate/schema.usda) | Component data, mates on UsdPhysics joints, and the links of joint chains |
| [`cadmpegPmi`](cadmpegPmi/schema.usda) | Dimensions, datums, geometric tolerances, and notes |

[The proposal](../../../docs/usd/design-intent-proposal.md) gives the design and its reasons. [The coverage table](../../../docs/usd/coverage.md) gives the USD form of each CADIR arena and SolidCraft record, and [its section 10](../../../docs/usd/coverage.md#10-codec-status) gives the schemas that the cadmpeg codec reads and writes.

## Check

`check.py` compiles each library with `usdGenSchema`, registers it with the schema of the [preliminary UsdSolid proposal](https://github.com/PixarAnimationStudios/OpenUSD-proposals/pull/109), and checks each configuration of the examples. It needs an OpenUSD installation.

```sh
python3 check.py PATH/TO/UsdSolid/schema.usda
usdchecker examples/plate.usda
usdchecker examples/hinge.usda
```

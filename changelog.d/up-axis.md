### Breaking

- A CADIR 11 document can hold a root `up_axis` (`"y"` or `"z"`), the axis that points up in the source document. A Fusion or OpenUSD decode writes it (`"y"` when a USD layer states none). A Fusion write stores it, and a USD write orients the scene from it. An earlier build does not know the key. A document whose source states no up axis writes no key, except for the OpenUSD default.

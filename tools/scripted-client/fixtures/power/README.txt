A GameData directory shaped like stock KSP's, for `nova-scripted-client
--flight power` with no KSP: the PART configs of the power craft's seven
parts, hand-written with stock's part names and titles (as
tools/stock-census/README.md lists them). Nothing here is a copy of a stock file.

The server takes two things from a PART: that the part exists, and its
title. What the parts are to the simulation is in Nova's definition files
(data/Parts/Stock in the repository): run the server with
`--gamedata <this directory>/GameData --definitions <repository>/data`.
Parts of data/ that are not here are warned about and not used.

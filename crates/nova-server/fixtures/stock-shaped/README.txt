A GameData directory shaped like stock KSP's, for tests without KSP.

The PART configs of the slice craft's seven parts (and one more, a strut
with no Nova definition), hand-written in stock's format with stock's part
names. Nothing here is a copy of a stock file: models, textures and most
fields are left out, and KSP could not load these parts.

The server takes two things from a PART: that the part exists, until a KSP
reports what it loaded, and its title, through the localisation dictionary.
Everything else in these files (mass, attach nodes, MODULE and RESOURCE
nodes) is there because stock's files have it, and is not read: what the
parts are to the simulation is in Nova's definition files (data/Parts/Stock
in the repository), and their attach nodes come from KSP (extracted to
../extracted for running without one).

The files also carry some of the format's quirks: a byte-order mark, CRLF
line endings, braces on the node's own line, localisation tags with their
English text in a comment.

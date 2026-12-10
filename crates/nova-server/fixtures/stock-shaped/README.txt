A GameData directory shaped like stock KSP's, for tests without KSP.

The seven parts of the slice craft, hand-written in stock's format with
stock's part names and the numbers the simulation reads from them (mass,
attach nodes, resources, engine and decoupler modules). Nothing here is a
copy of a stock file: models, textures and every field the server does not
read are left out, and KSP could not load these parts.

They exercise the server's STAND-IN mapping from stock MODULE and RESOURCE
nodes (crates/nova-server/src/defs.rs), and some of the format's quirks: a
byte-order mark, CRLF line endings, braces on the node's own line,
localisation tags with their English text in a comment.

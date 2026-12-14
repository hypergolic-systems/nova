//! KSP's ConfigNode text format, parsed the way stock KSP 1.12.5 parses it
//! (`ConfigNode.PreFormatConfig` and `ConfigNode.RecurseFormat`), so that
//! this reads from a `.cfg` file exactly the tree KSP builds from it.
//!
//! The format, as that code defines it:
//!
//! - A line is cut at the first `//`, wherever it is, and trimmed. Empty
//!   lines are dropped.
//! - `{` and `}` are tokens on their own wherever they appear: `PART {`,
//!   `}}` and `a = b }` are split around them. (So a value cannot contain a
//!   brace: `key = a{b` is the value `a`, an anonymous node holding the
//!   stray token `b`.)
//! - A line with `=` is a value: key and value are the two sides of the
//!   *first* `=`, trimmed. Values are text; nothing is interpreted here, and
//!   localisation tags (`#autoLOC_500448`) are left as they are.
//! - A line without `=` is a node name if the next token is `{`, and is
//!   otherwise ignored.
//! - `{` with no name before it opens a node whose name is empty.
//! - `}` closes the current node. At the top level it ends the file: stock
//!   stops reading there. A node still open at the end of the file is
//!   closed there.
//!
//! Stock never rejects a file, and neither does [`parse`]. What stock
//! silently tolerates is returned as [`Diagnostic`]s, so that "this file
//! does not mean what it looks like" is visible.
//!
//! Stock's loader goes on to translate every value through the localiser
//! when one is running; this does not.

use std::path::{Path, PathBuf};

/// One node: its values and child nodes, each in file order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Node {
    pub name: String,
    pub values: Vec<(String, String)>,
    pub nodes: Vec<Node>,
}

impl Node {
    /// The first value with this key, as stock's `GetValue`.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    /// Every value with this key, in order.
    pub fn get_all<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.values.iter().filter(move |(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    /// The first child node with this name.
    pub fn node(&self, name: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.name == name)
    }

    /// Every child node with this name, in order.
    pub fn nodes_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
        self.nodes.iter().filter(move |n| n.name == name)
    }

    /// The first value with this key as a number, parsed as stock parses
    /// floats (surrounding space allowed). `None` if absent or not a number.
    pub fn number(&self, key: &str) -> Option<f64> {
        number(self.get(key)?)
    }

    /// Values and nodes in this node and below it.
    pub fn size(&self) -> (usize, usize) {
        let mut values = self.values.len();
        let mut nodes = self.nodes.len();
        for n in &self.nodes {
            let (v, c) = n.size();
            values += v;
            nodes += c;
        }
        (values, nodes)
    }
}

/// A finite number from a config value.
pub fn number(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok().filter(|x| x.is_finite())
}

/// A comma-separated list of numbers (`node_stack_top = 0, 1, 0, 0, 1, 0`).
/// `None` if any field is not a number.
pub fn numbers(text: &str) -> Option<Vec<f64>> {
    text.split(',').map(number).collect()
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Problem {
    /// A `}` at the top level. Stock stops reading the file there; whatever
    /// follows is not loaded.
    CloseAtTopLevel,
    /// The file ended inside a node. Stock closes it there.
    Unclosed,
    /// A line with no `=` that is not followed by `{`. Stock drops it.
    StrayToken,
    /// A `{` with no name before it: a node with an empty name.
    UnnamedNode,
    /// The bytes are not UTF-8; invalid sequences were replaced.
    NotUtf8,
    /// The file holds no values and no nodes.
    Empty,
    /// Nodes nested deeper than [`MAX_DEPTH`]. Reading stops there. (Stock
    /// recurses per level and would fail in its own way far beyond any real
    /// file.)
    TooDeep,
}

/// The deepest nesting read. Stock part files reach about ten.
pub const MAX_DEPTH: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub problem: Problem,
    /// 1-based line in the source the token came from.
    pub line: usize,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parsed {
    /// The file: a node named `root`, as stock names it.
    pub root: Node,
    pub diagnostics: Vec<Diagnostic>,
}

enum Token {
    Open,
    Close,
    Value(String, String),
    Word(String),
}

fn tokens(text: &str) -> Vec<(usize, Token)> {
    let mut out = Vec::new();
    // Stock reads with File.ReadAllLines, which splits on \n, \r and \r\n.
    for (i, raw) in text.split(['\n', '\r']).enumerate() {
        let line = match raw.find("//") {
            Some(at) => &raw[..at],
            None => raw,
        };
        let mut rest = line;
        loop {
            let (piece, brace) = match rest.find(['{', '}']) {
                Some(at) => (&rest[..at], Some((rest.as_bytes()[at], &rest[at + 1..]))),
                None => (rest, None),
            };
            let piece = piece.trim();
            if !piece.is_empty() {
                out.push((
                    i + 1,
                    match piece.split_once('=') {
                        Some((key, value)) => Token::Value(key.trim().to_string(), value.trim().to_string()),
                        None => Token::Word(piece.to_string()),
                    },
                ));
            }
            match brace {
                Some((b'{', after)) => {
                    out.push((i + 1, Token::Open));
                    rest = after;
                }
                Some((_, after)) => {
                    out.push((i + 1, Token::Close));
                    rest = after;
                }
                None => break,
            }
        }
    }
    out
}

/// Parse the text of a config file. Never fails; see the module
/// documentation for what the diagnostics mean.
pub fn parse(text: &str) -> Parsed {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let tokens = tokens(text);
    let mut diagnostics = Vec::new();
    let mut note = |problem: Problem, line: usize, text: &str| {
        diagnostics.push(Diagnostic { problem, line, text: text.to_string() });
    };
    // The open nodes, outermost first, with the line each was opened on.
    let mut stack: Vec<(Node, usize)> = vec![(Node { name: "root".into(), ..Default::default() }, 0)];
    let mut i = 0;
    while i < tokens.len() {
        let (line, token) = &tokens[i];
        match token {
            Token::Value(key, value) => {
                stack.last_mut().expect("the root is never popped").0.values.push((key.clone(), value.clone()));
                i += 1;
            }
            Token::Open | Token::Word(_) if stack.len() > MAX_DEPTH => {
                note(Problem::TooDeep, *line, "");
                break;
            }
            Token::Open => {
                note(Problem::UnnamedNode, *line, "{");
                stack.push((Node::default(), *line));
                i += 1;
            }
            Token::Close => {
                if stack.len() == 1 {
                    note(Problem::CloseAtTopLevel, *line, "}");
                    break;
                }
                let (node, _) = stack.pop().expect("checked above");
                stack.last_mut().expect("the root is never popped").0.nodes.push(node);
                i += 1;
            }
            Token::Word(word) => {
                if matches!(tokens.get(i + 1), Some((_, Token::Open))) {
                    stack.push((Node { name: word.clone(), ..Default::default() }, *line));
                    i += 2;
                } else {
                    note(Problem::StrayToken, *line, word);
                    i += 1;
                }
            }
        }
    }
    while stack.len() > 1 {
        let (node, line) = stack.pop().expect("checked above");
        note(Problem::Unclosed, line, &node.name);
        stack.last_mut().expect("the root is never popped").0.nodes.push(node);
    }
    let (root, _) = stack.pop().expect("the root");
    if root.values.is_empty() && root.nodes.is_empty() {
        note(Problem::Empty, 0, "");
    }
    Parsed { root, diagnostics }
}

/// Parse a file's bytes: UTF-8, with or without a byte-order mark. Bytes
/// that are not UTF-8 are replaced and reported.
pub fn parse_bytes(bytes: &[u8]) -> Parsed {
    match std::str::from_utf8(bytes) {
        Ok(text) => parse(text),
        Err(_) => {
            let mut parsed = parse(&String::from_utf8_lossy(bytes));
            parsed.diagnostics.insert(0, Diagnostic { problem: Problem::NotUtf8, line: 0, text: String::new() });
            parsed
        }
    }
}

/// One `.cfg` file of a GameData directory.
#[derive(Clone, Debug)]
pub struct File {
    /// Path below the GameData directory, with `/` separators: what KSP
    /// calls the file's URL, with its extension.
    pub path: String,
    pub bytes: Vec<u8>,
    pub parsed: Parsed,
}

fn walk(dir: &Path, found: &mut Vec<PathBuf>) -> std::io::Result<()> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)?.map(|e| e.map(|e| e.path())).collect::<Result<_, _>>()?;
    entries.sort();
    for path in entries {
        // Follows symbolic links, as KSP does.
        if path.is_dir() {
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if !SKIPPED_DIRECTORIES.contains(&name.as_str()) {
                walk(&path, found)?;
            }
        } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("cfg")) {
            found.push(path);
        }
    }
    Ok(())
}

/// Directories KSP does not look into (`UrlDir.Create`). `zDeprecated`
/// matters: stock's holds 49 superseded parts under the names of their
/// replacements.
pub const SKIPPED_DIRECTORIES: &[&str] = &[".svn", "PluginData", "zDeprecated"];

/// Every `.cfg` file below `gamedata` that KSP would load, read and parsed,
/// in path order. (KSP's own order is the file system's.)
pub fn read_gamedata(gamedata: &Path) -> std::io::Result<Vec<File>> {
    let mut paths = Vec::new();
    walk(gamedata, &mut paths)?;
    let mut files = Vec::with_capacity(paths.len());
    for path in paths {
        let bytes = std::fs::read(&path)?;
        let relative = path.strip_prefix(gamedata).unwrap_or(&path);
        let url = relative.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
        let parsed = parse_bytes(&bytes);
        files.push(File { path: url, bytes, parsed });
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn problems(p: &Parsed) -> Vec<Problem> {
        p.diagnostics.iter().map(|d| d.problem).collect()
    }

    #[test]
    fn nested_nodes_values_and_comments() {
        let p = parse(
            "// a part\nPART\n{\n\tname = fuelTank // trailing\n\tmass = 0.25\n\tMODULE\n\t{\n\t\tname = ModuleEngines\n\t\tPROPELLANT\n\t\t{\n\t\t\tname = LiquidFuel\n\t\t}\n\t}\n\tRESOURCE { name = Oxidizer }\n}\n",
        );
        assert_eq!(problems(&p), vec![]);
        let part = p.root.node("PART").unwrap();
        assert_eq!((part.get("name"), part.number("mass")), (Some("fuelTank"), Some(0.25)));
        assert_eq!(part.node("MODULE").unwrap().node("PROPELLANT").unwrap().get("name"), Some("LiquidFuel"));
        assert_eq!(part.node("RESOURCE").unwrap().get("name"), Some("Oxidizer"));
        assert_eq!(p.root.size(), (5, 4));
    }

    #[test]
    fn braces_are_tokens_wherever_they_are() {
        let p = parse("A{b=1}C {\n d = 2 }\nE\n{ F { g = 3 }}");
        assert_eq!(problems(&p), vec![]);
        let names: Vec<&str> = p.root.nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, vec!["A", "C", "E"]);
        assert_eq!(p.root.nodes[0].get("b"), Some("1"));
        assert_eq!(p.root.nodes[1].get("d"), Some("2"));
        assert_eq!(p.root.nodes[2].node("F").unwrap().get("g"), Some("3"));
    }

    #[test]
    fn a_value_is_split_at_the_first_equals_and_keeps_the_rest() {
        let p = parse("N\n{\n  key = a = b\n  title = #autoLOC_500448 //#autoLOC_500448 = FL-T400\n  empty =\n  = orphan\n  curve = 0 345\tx\n  spaced key  =  spaced value  \n}");
        let n = p.root.node("N").unwrap();
        assert_eq!(n.get("key"), Some("a = b"));
        assert_eq!(n.get("title"), Some("#autoLOC_500448"), "localisation tags are left as they are");
        assert_eq!(n.get("empty"), Some(""));
        assert_eq!(n.get(""), Some("orphan"));
        assert_eq!(n.get("curve"), Some("0 345\tx"));
        assert_eq!(n.get("spaced key"), Some("spaced value"));
    }

    #[test]
    fn repeated_keys_and_nodes_keep_their_order() {
        let p = parse("C\n{\n key = 0 345\n key = 1 85\n K { v = 1 }\n K { v = 2 }\n}");
        let c = p.root.node("C").unwrap();
        assert_eq!(c.get_all("key").collect::<Vec<_>>(), vec!["0 345", "1 85"]);
        assert_eq!(c.nodes_named("K").map(|k| k.get("v").unwrap()).collect::<Vec<_>>(), vec!["1", "2"]);
        assert_eq!(c.get("key"), Some("0 345"), "the first wins, as stock's GetValue");
    }

    #[test]
    fn a_comment_cuts_the_line_even_inside_a_value() {
        let p = parse("N\n{\n url = http://example.com/x\n //whole = line\n a = 1 // { not a brace\n}");
        let n = p.root.node("N").unwrap();
        assert_eq!(n.get("url"), Some("http:"), "stock's quirk: // is a comment anywhere");
        assert_eq!(n.get("whole"), None);
        assert_eq!(n.get("a"), Some("1"));
        assert_eq!(problems(&p), vec![]);
    }

    #[test]
    fn line_endings_byte_order_mark_and_blank_lines() {
        let unix = parse("A\n{\n b = 1\n}\n");
        assert_eq!(parse("\u{feff}A\r\n{\r\n b = 1\r\n}\r\n"), unix);
        assert_eq!(parse("A\r{\r b = 1\r}"), unix);
        assert_eq!(parse("\n\n   \nA\n\n{\n\n b = 1\n\n}\n\n"), unix);
        assert_eq!(parse_bytes(b"\xef\xbb\xbfA\n{\n b = 1\n}\n"), unix);
    }

    #[test]
    fn what_stock_tolerates_is_reported() {
        // A word that names nothing is dropped.
        let p = parse("A\n{\n stray\n b = 1\n}");
        assert_eq!(problems(&p), vec![Problem::StrayToken]);
        assert_eq!((p.diagnostics[0].line, p.diagnostics[0].text.as_str()), (3, "stray"));
        assert_eq!(p.root.node("A").unwrap().values.len(), 1);

        // A close brace at the top level ends the file.
        let p = parse("A { b = 1 }\n}\nLOST { c = 2 }");
        assert_eq!(problems(&p), vec![Problem::CloseAtTopLevel]);
        assert_eq!(p.root.nodes.len(), 1);

        // The end of the file closes what is open.
        let p = parse("A\n{\n B\n {\n  c = 1\n");
        assert_eq!(problems(&p), vec![Problem::Unclosed, Problem::Unclosed]);
        assert_eq!(p.root.node("A").unwrap().node("B").unwrap().get("c"), Some("1"));

        // A brace with no name before it.
        let p = parse("{\n a = 1\n}");
        assert_eq!(problems(&p), vec![Problem::UnnamedNode]);
        assert_eq!(p.root.node("").unwrap().get("a"), Some("1"));

        // A brace in a value is still a brace.
        let p = parse("N\n{\n key = a{b\n}\n}");
        assert_eq!(p.root.node("N").unwrap().get("key"), Some("a"));
        assert_eq!(problems(&p), vec![Problem::UnnamedNode, Problem::StrayToken]);
        assert_eq!(p.root.node("N").unwrap().nodes.len(), 1);

        assert_eq!(problems(&parse("")), vec![Problem::Empty]);
        assert_eq!(problems(&parse("// only a comment\n")), vec![Problem::Empty]);
        let p = parse_bytes(b"A\n{\n b = caf\xe9\n}");
        assert_eq!(problems(&p), vec![Problem::NotUtf8]);
        assert_eq!(p.root.node("A").unwrap().get("b"), Some("caf\u{fffd}"));
    }

    #[test]
    fn top_level_values_are_kept_on_the_root() {
        let p = parse("name = legacy\nmass = 1\nMODULE { name = X }");
        assert_eq!(p.root.name, "root");
        assert_eq!(p.root.get("name"), Some("legacy"));
        assert_eq!(p.root.nodes.len(), 1);
    }

    #[test]
    fn numbers_are_strict() {
        assert_eq!(number(" 1.5e3 "), Some(1500.0));
        assert_eq!(number("0.0625"), Some(0.0625));
        assert_eq!(number("1,5"), None);
        assert_eq!(number("NaN"), None);
        assert_eq!(number("inf"), None);
        assert_eq!(number(""), None);
        assert_eq!(numbers("0.0, -0.9125, 0.0, 0.0, -1.0, 0.0"), Some(vec![0.0, -0.9125, 0.0, 0.0, -1.0, 0.0]));
        assert_eq!(numbers("0, x, 0"), None);
    }

    #[test]
    fn no_input_makes_it_panic_or_loop() {
        for text in ["}", "{", "{{{{", "}}}}", "=", "==", "a\n{\n}\n}\n{", "a{b{c{d", "\0\0{\0}", "a = {", "{ = }", "//{", "x//\n{"] {
            let _ = parse(text);
        }
        let deep = "N {".repeat(100_000);
        let p = parse(&deep);
        assert_eq!(p.diagnostics[0].problem, Problem::TooDeep);
        assert_eq!(p.diagnostics.len(), 1 + MAX_DEPTH);
    }
}

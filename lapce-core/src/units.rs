//! Where the functions and the types of a text begin and end, by its syntax tree.

use std::ops::Range;

use tree_sitter::{Node, Tree};

use crate::language::Units;

/// Where a function or a type begins, or the one above ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Cut {
    /// The first line below it.
    pub line: usize,
    /// Whether no function or type begins here.
    pub is_end: bool,
}

/// Those between two lines of one of `runs`, which are in order. What stands right above a
/// function or a type and belongs to it, as its comment, is of it. What is within a function is
/// left out.
pub fn cuts(units: &Units, tree: &Tree, runs: &[Range<usize>]) -> Vec<Cut> {
    if units.functions.is_empty() && units.types.is_empty() && units.wraps.is_empty()
    {
        return Vec::new();
    }
    let run_at = |line: usize| {
        let after = runs.partition_point(|run| run.end <= line);
        runs.get(after).cloned()
    };
    let is_in_a_run = |lines: &Lines| {
        run_at(lines.first).is_some_and(|run| run.start <= lines.last)
    };
    let end = runs.last().map_or(0, |run| run.end);
    let mut cuts = Vec::new();
    // By a list and not by a call for each: an expression can be thousands of nodes deep.
    let mut to_look_at = vec![(tree.root_node(), None)];
    while let Some((parent, above)) = to_look_at.pop() {
        let first = Lines::from(parent).first;
        // The comments and attributes right above the next child.
        let mut above: Option<Lines> = above;
        let mut last_code = None;
        let mut cursor = parent.walk();
        for child in parent.children(&mut cursor) {
            let lines = Lines::from(child);
            let above_it =
                above.take().filter(|above| above.last + 1 >= lines.first);
            if belongs_to_the_next(child) {
                let is_after_code = last_code == Some(lines.first);
                above = match above_it {
                    Some(above) => Some(Lines {
                        last: lines.last,
                        ..above
                    }),
                    None => (!is_after_code).then_some(lines),
                };
                continue;
            }
            if !child.is_named() && above_it.is_some() {
                // A keyword beside the node that it is of, as Zig's "pub".
                above = above_it;
                continue;
            }
            last_code = Some(lines.last);
            if let Some((is_type, unit)) = unit_of(units, child, 0) {
                cuts.push(Cut {
                    line: above_it.map_or(lines.first, |above| above.first),
                    is_end: false,
                });
                cuts.push(Cut {
                    line: lines.last + 1,
                    is_end: true,
                });
                if is_type && is_in_a_run(&lines) {
                    to_look_at.push((unit, None));
                }
            } else if is_in_a_run(&lines)
                // Within a line there are the most nodes by far, and next to no function.
                && (lines.first < lines.last || lines.first > first)
            {
                to_look_at.push((child, above_it));
            }
            if lines.first >= end {
                break;
            }
        }
    }
    cuts.retain(|cut| run_at(cut.line).is_some_and(|run| run.start < cut.line));
    cuts.sort_unstable();
    cuts.dedup_by_key(|cut| cut.line);
    cuts
}

/// A function, with what stands right above it and belongs to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Function {
    pub lines: Range<usize>,
    /// The bytes of its name, if it has one.
    pub name: Option<Range<usize>>,
}

/// The functions that `line` is in, the innermost last.
pub fn functions_around(units: &Units, tree: &Tree, line: usize) -> Vec<Function> {
    let mut functions = Vec::new();
    let mut to_look_at = vec![(tree.root_node(), None)];
    while let Some((parent, above)) = to_look_at.pop() {
        let mut above: Option<Lines> = above;
        let mut cursor = parent.walk();
        for child in parent.children(&mut cursor) {
            let lines = Lines::from(child);
            if lines.first > line && above.is_none_or(|above| above.first > line) {
                break;
            }
            let above_it =
                above.take().filter(|above| above.last + 1 >= lines.first);
            if belongs_to_the_next(child) {
                above = Some(Lines {
                    first: above_it.map_or(lines.first, |above| above.first),
                    last: lines.last,
                });
                continue;
            }
            if !child.is_named() && above_it.is_some() {
                above = above_it;
                continue;
            }
            if lines.last < line {
                continue;
            }
            let Some((is_type, unit)) = unit_of(units, child, 0) else {
                to_look_at.push((child, above_it));
                continue;
            };
            if !is_type {
                let first = above_it.map_or(lines.first, |above| above.first);
                functions.push(Function {
                    lines: first..lines.last + 1,
                    name: name_of(unit, child),
                });
            }
            to_look_at.push((unit, None));
        }
    }
    functions.sort_by_key(|of| std::cmp::Reverse(of.lines.len()));
    functions
}

/// The name of a function, which is on the function itself, or on what it is assigned to within
/// `whole`.
fn name_of(function: Node, whole: Node) -> Option<Range<usize>> {
    let of = |node: Node| {
        let fields = ["name", "left", "key", "property"];
        let mut fields = fields.into_iter();
        if let Some(name) = fields.find_map(|field| node.child_by_field_name(field))
        {
            return Some(name.byte_range());
        }
        // C has it within what is declared.
        let mut declared = node.child_by_field_name("declarator");
        while let Some(within) =
            declared.and_then(|of| of.child_by_field_name("declarator"))
        {
            declared = Some(within);
        }
        let mut cursor = node.walk();
        let mut children = node.named_children(&mut cursor);
        let is_name =
            |of: &Node| of.kind().to_ascii_lowercase().ends_with("identifier");
        let name = declared.or_else(|| children.find(is_name));
        name.map(|name| name.byte_range())
    };
    let mut node = function;
    loop {
        if let Some(name) = of(node) {
            return Some(name);
        }
        if node == whole {
            return None;
        }
        node = node.parent()?;
    }
}

#[derive(Clone, Copy)]
struct Lines {
    first: usize,
    last: usize,
}

impl From<Node<'_>> for Lines {
    fn from(node: Node) -> Lines {
        let (start, end) = (node.start_position(), node.end_position());
        // Some comments have their line break in them.
        let is_past_it = end.column == 0 && end.row > start.row;
        Lines {
            first: start.row,
            last: end.row - is_past_it as usize,
        }
    }
}

fn belongs_to_the_next(node: Node) -> bool {
    let kind = node.kind();
    if matches!(kind, "attribute_item" | "decorator") {
        return true;
    }
    let is_of_the_file = |node: Node| {
        let mut cursor = node.walk();
        node.named_children(&mut cursor)
            .any(|child| child.kind() == "inner_doc_comment_marker")
    };
    kind.contains("comment") && !is_of_the_file(node)
}

/// Whether a function has no body, as in an interface, or C++'s `= default`.
fn is_only_declared(node: Node) -> bool {
    let mut cursor = node.walk();
    match node.kind() {
        "method_declaration" => node.child_by_field_name("body").is_none(),
        "function_definition" => node
            .named_children(&mut cursor)
            .any(|child| child.kind().ends_with("_method_clause")),
        // Zig has the body beside it.
        "FnProto" => {
            node.next_named_sibling().map(|next| next.kind()) != Some("Block")
        }
        _ => false,
    }
}

/// The most nodes around a function or a type that is still found in them. A chain of assignments
/// can have thousands.
const MOST_WRAPS: usize = 8;

/// The function or the type that a node is, within `wraps` others, and whether it is a type.
fn unit_of<'a>(
    units: &Units,
    node: Node<'a>,
    wraps: usize,
) -> Option<(bool, Node<'a>)> {
    // A keyword can have the name of the node that it begins.
    if !node.is_named() {
        return None;
    }
    let kind = node.kind();
    let is_one = |named: &[&str], unnamed: &[&str]| {
        named.contains(&kind) || wraps > 0 && unnamed.contains(&kind)
    };
    if is_one(units.functions, units.unnamed_functions) {
        return (!is_only_declared(node)).then_some((false, node));
    }
    if is_one(units.types, units.unnamed_types) {
        // C names a type in the same way where it uses it.
        let is_used = kind.ends_with("_specifier")
            && node.child_by_field_name("body").is_none();
        return (!is_used).then_some((true, node));
    }
    if wraps == MOST_WRAPS || !units.wraps.contains(&kind) {
        return None;
    }
    let mut cursor = node.walk();
    let mut within = node
        .named_children(&mut cursor)
        .filter_map(|child| unit_of(units, child, wraps + 1));
    let unit = within.next()?;
    within.next().is_none().then_some(unit)
}

#[cfg(test)]
mod tests {
    use tree_sitter::{Language, Parser};

    use super::*;
    use crate::language::LapceLanguage;

    fn cuts_of(
        of: LapceLanguage,
        grammar: Language,
        text: &str,
        runs: &[Range<usize>],
    ) -> Vec<Cut> {
        let mut parser = Parser::new();
        parser.set_language(&grammar).unwrap();
        let tree = parser.parse(text, None).unwrap();
        assert!(!tree.root_node().has_error(), "{}", tree.root_node());
        cuts(of.units(), &tree, runs)
    }

    /// `marked` has a `>` before each line of a new file that begins a function or a type, and a `<`
    /// before one that comes after its end.
    #[track_caller]
    fn check(of: LapceLanguage, grammar: Language, marked: &str) {
        let lines = marked.trim_matches('\n').lines();
        let text: String = lines
            .clone()
            .map(|line| line[1..].to_string() + "\n")
            .collect();
        let whole = 0..text.lines().count();
        let found = cuts_of(of, grammar, &text, std::slice::from_ref(&whole));
        let shown = text.lines().enumerate().map(|(n, line)| {
            let mark = match found.iter().find(|cut| cut.line == n) {
                Some(Cut { is_end: true, .. }) => "<",
                Some(_) => ">",
                None => " ",
            };
            format!("{mark}{line}")
        });
        let lines: Vec<_> = lines.collect();
        assert_eq!(shown.collect::<Vec<_>>(), lines, "{of:?}");
    }

    const RUST: &str = r#"
 //! Of the file.
 use std::fmt;
 
>/// A comment
 /// of two lines.
 #[derive(Debug)]
 struct A {
     a: u8,
 }
<
 // Of nothing.
 
>impl A {
>    // Right above.
     #[inline]
     fn a() {
         // Within.
         fn b() {
             c();
         }
     }
<
>    fn d() {}
<}
<mod tests {
     //! Of the module.
>    macro_rules! c { () => {} }
<    use super::*; // Beside code.
>    #[test]
     fn e() {
         struct B;
     }
<}
 type C = A;
 const D: u8 = 1;
 /// Of nothing, by the empty line.
 
>/* Of two
 lines */ fn f() {}
>fn g() {}
>trait E {
     fn h();
>    fn i() {}
<}
"#;

    fn rust() -> Language {
        tree_sitter_rust::language()
    }

    #[test]
    fn rust_is_cut_at_its_functions_and_types() {
        check(LapceLanguage::Rust, rust(), RUST);
    }

    #[test]
    fn python_is_cut_at_its_functions_and_types() {
        let text = r#"
 import a
 
>@a.b
 @a.c
 def d(e):
     def f():
         pass
     return f
<
>class G:  # Beside code.
>    # Right above.
     def h(self): pass
<
>    @property
     def i(self):
         return 1
<
     j = 1
<if a:
>    def k():
         pass
>class M:
>    def n(self): pass
"#;
        check(LapceLanguage::Python, tree_sitter_python::language(), text);
    }

    #[test]
    fn typescript_is_cut_at_its_functions_and_types() {
        let text = r#"
 import a from "a";
>// Right above.
 export const b = (c: number) => {
   const d = () => c;
   return d;
 };
<
 const e = 1;
>export default function f() {
   return 1;
 }
<
>@g
 export class H {
   i = 1;
>  j = () => 1;
>  @g
   k() {
     return 1;
   }
<}
>interface L {
   m(): void;
 }
<const n = 1,
   o = 2;
 a.on(() => {
   e();
 });
>// It belongs to what is below.
 exports.p = function () {
   return 1;
 };
>q.r = q.s = () => 1;
<
 // It is of the whole.
 export default {
>  t() {
     return 1;
   },
<  u: 1,
 };
"#;
        let grammar = tree_sitter_typescript::language_typescript();
        check(LapceLanguage::Typescript, grammar, text);
    }

    #[test]
    fn go_is_cut_at_its_functions_and_types() {
        let text = r#"
 package a
 
 import "b"
 
>// C is right above.
 // So is this.
 type C struct {
 	d int
 }
<
>func (c C) E() int {
 	f := func() int { return 1 }
 	return f()
 }
<
 type G = C
 func (c C) M() int
 
 type (
>	H struct{}
>	I interface {
 		J()
 	}
<)
 var k struct{ l int }
"#;
        check(LapceLanguage::Go, tree_sitter_go::language(), text);
    }

    /// Its keywords have the names of the nodes that they begin.
    #[test]
    fn ruby_is_cut_at_its_functions_and_types() {
        let text = r#"
 a = 1
>module B
>  # Right above.
   class C
     attr_reader :d
>    def e
       1
     end
<
>    private def f
       2
     end
<  end
<end
"#;
        check(LapceLanguage::Ruby, tree_sitter_ruby::language(), text);
    }

    #[test]
    fn cpp_is_cut_at_its_functions_and_types() {
        let text = r#"
 #include <a>
 namespace b {
>/* Right above. */
 template <typename T>
 class C {
  public:
   C() = default;
   C(const C &) = delete;
>  int d() const {
     return 1;
   }
<  struct e *f;
 };
<struct e g;
>typedef struct {
   int h;
 } i;
<int j();
>int j() {
   return 1;
 }
<}
"#;
        check(LapceLanguage::Cpp, tree_sitter_cpp::language(), text);
    }

    #[test]
    fn only_cuts_within_the_runs_are_told() {
        let text: String = RUST
            .trim_matches('\n')
            .lines()
            .map(|line| line[1..].to_string() + "\n")
            .collect();
        let of = |runs: &[Range<usize>]| {
            cuts_of(LapceLanguage::Rust, rust(), &text, runs)
        };
        let lines = text.lines().count();
        let all = of(std::slice::from_ref(&(0..lines)));
        for start in 0..lines {
            for end in start + 1..=lines {
                let within = |cut: &Cut| cut.line > start && cut.line < end;
                let wanted: Vec<_> = all.iter().copied().filter(within).collect();
                assert_eq!(of(std::slice::from_ref(&(start..end))), wanted);
                let second = (end + 2).min(lines)..lines;
                let is_second = |cut: &Cut| cut.line > second.start;
                let wanted = all
                    .iter()
                    .copied()
                    .filter(|cut| within(cut) || is_second(cut));
                let wanted: Vec<_> = wanted.collect();
                assert_eq!(of(&[start..end, second.clone()]), wanted);
            }
        }
        assert!(of(&[]).is_empty());
    }

    #[test]
    fn a_deep_tree_is_walked() {
        let text =
            format!("const A: u8 = {}1;\nfn b() {{}}\n", "1 +\n".repeat(50_000));
        let lines = text.lines().count();
        let found = cuts_of(
            LapceLanguage::Rust,
            rust(),
            &text,
            std::slice::from_ref(&(0..lines)),
        );
        let line = lines - 1;
        assert_eq!(
            found,
            [Cut {
                line,
                is_end: false
            }]
        );
    }

    /// Of the functions around a line, each with its lines and its name.
    fn around(
        of: LapceLanguage,
        grammar: Language,
        text: &str,
        line: usize,
    ) -> Vec<(Range<usize>, &str)> {
        let mut parser = Parser::new();
        parser.set_language(&grammar).unwrap();
        let tree = parser.parse(text, None).unwrap();
        let functions = functions_around(of.units(), &tree, line);
        let named = functions.into_iter();
        named
            .map(|of| (of.lines, of.name.map_or("", |name| &text[name])))
            .collect()
    }

    #[test]
    fn the_functions_around_a_line_are_told_with_their_names() {
        let text = "\
use a;

/// It has one in it.
#[b]
fn c() {
    // Of d.
    fn d() {
        e();
    }
    let f = 1;
}

impl G {
    fn h(&self) {}
}
";
        let at = |line| around(LapceLanguage::Rust, rust(), text, line);
        assert_eq!(at(0), []);
        for line in [2, 3, 4, 9, 10] {
            assert_eq!(at(line), [(2..11, "c")], "{line}");
        }
        for line in 5..9 {
            assert_eq!(at(line), [(2..11, "c"), (5..9, "d")], "{line}");
        }
        assert_eq!(at(11), []);
        assert_eq!(at(12), []);
        assert_eq!(at(13), [(13..14, "h")]);

        let text = "\
const a = () => {
  b();
};
c.d = function () {
  e(() => {
    f();
  });
};
export default function () {
  g();
}
class H {
  i = () => {
    j();
  };
}
";
        let typescript = tree_sitter_typescript::language_typescript();
        let at =
            |line| around(LapceLanguage::Typescript, typescript.clone(), text, line);
        assert_eq!(at(1), [(0..3, "a")]);
        // One that is passed on is none by itself.
        assert_eq!(at(5), [(3..8, "c.d")]);
        assert_eq!(at(9), [(8..11, "")]);
        assert_eq!(at(13), [(12..15, "i")]);

        let text = "int *A::b(int c) {\n  return 0;\n}\n";
        let cpp = tree_sitter_cpp::language();
        assert_eq!(around(LapceLanguage::Cpp, cpp, text, 1), [(0..3, "A::b")]);
    }

    #[test]
    fn a_long_chain_of_assignments_is_walked() {
        for between in ["", "\n"] {
            let chain = format!("a ={between} ").repeat(50_000);
            let text = format!("{chain}1;\nfunction b() {{}}\n");
            let lines = text.lines().count();
            let found = cuts_of(
                LapceLanguage::Typescript,
                tree_sitter_typescript::language_typescript(),
                &text,
                std::slice::from_ref(&(0..lines)),
            );
            let line = lines - 1;
            assert_eq!(
                found,
                [Cut {
                    line,
                    is_end: false
                }]
            );
        }
    }
}

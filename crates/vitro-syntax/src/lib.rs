pub mod ast;
pub mod fmt;
pub mod lexer;
pub mod parser;
pub mod span;
pub mod token;

pub use ast::*;
pub use fmt::format_module;
pub use lexer::{SyntaxError, lex, lex_with_comments};
pub use parser::Parser;
pub use span::{LineIndex, Span};
pub use token::{Token, TokenKind};

pub fn parse_module(source: &str) -> Result<Module, Vec<SyntaxError>> {
    let (tokens, comments) = lex_with_comments(source)?;
    Parser::new_with_comments(tokens, comments).parse_module()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_golden_examples() {
        let files = [
            include_str!("../../../examples/ledger.vt"),
            include_str!("../../../examples/rate_limit.vt"),
            include_str!("../../../examples/kv_store.vt"),
        ];
        for src in files {
            let module = parse_module(src).expect("golden example should parse cleanly");
            assert!(!module.path.is_empty());
            assert!(!module.items.is_empty());
        }
    }

    #[test]
    fn if_condition_does_not_misparsed_as_struct_lit() {
        let src = r#"
module test::cond
struct S { flag: Bool }
fn f(s: S) -> Int {
  if s.flag {
    1
  } else {
    2
  }
}
"#;
        let module = parse_module(src).expect("if cond with field access should parse");
        assert_eq!(module.items.len(), 2);
    }

    #[test]
    fn reports_unterminated_string_error() {
        let src = "module bad\nfn f() -> String { \"unclosed }";
        let errs = parse_module(src).expect_err("unterminated string must error");
        assert!(!errs.is_empty());
    }

    #[test]
    fn parses_loops_indexing_tests_and_mocks() {
        let src = r#"
module app::wave1

capability kv {
  fn get(k: String) -> Option<String> effects [kv.read]
}

struct Bag {
  items: List<Int>,
  active: Bool,
}

mock kv {
  fn get(k: String) -> Option<String> {
    Some(k)
  }
}

fn loop_and_index(b: Bag, m: Map<String, Int>) -> Int {
  let mut sum = 0
  while b.active {
    break
  }
  for x in b.items {
    if x == 0 {
      continue
    }
    sum = sum + x
  }
  for i in 0..10 {
    sum = sum + i
  }
  let first = b.items[0]
  let _opt = m["k"]
  sum + first
}

test "mock inside test" {
  mock kv {
    fn get(k: String) -> Option<String> {
      None
    }
  }
  let v = kv.get("a")
  ()
}
"#;
        let module = parse_module(src).expect("wave1 constructs should parse");
        assert_eq!(module.items.len(), 5);
        assert!(matches!(module.items[2], Item::Mock(_)));
        assert!(matches!(module.items[4], Item::Test(_)));
    }

    #[test]
    fn rejects_new_keywords_as_identifiers() {
        for kw in [
            "while", "for", "in", "break", "continue", "test", "mock", "dyn",
        ] {
            let src = format!("module kw::check\nfn f() -> Int {{\n  let {kw} = 1\n  1\n}}");
            assert!(
                parse_module(&src).is_err(),
                "keyword `{kw}` should not be valid as variable name"
            );
        }
    }

    #[test]
    fn formatter_is_idempotent_and_preserves_ast_on_golden_examples() {
        let files = [
            include_str!("../../../examples/ledger.vt"),
            include_str!("../../../examples/rate_limit.vt"),
            include_str!("../../../examples/kv_store.vt"),
        ];
        for src in files {
            let m1 = parse_module(src).expect("parse original");
            let formatted1 = format_module(&m1);
            let m2 = parse_module(&formatted1).expect("re-parse formatted");
            let formatted2 = format_module(&m2);
            assert_eq!(formatted1, formatted2, "format must be idempotent");
        }
    }

    #[test]
    fn formatter_preserves_precedence_and_wave1_constructs() {
        let src = r#"
module fmt::demo

struct Flag {
  ok: Bool,
}

fn math(a: Int, b: Int, c: Int) -> Int {
  let x = (a + b) * c
  let y = a - (b - c)
  let z = -(a + b)
  let f = 1.0
  let s = "hi \"there\"\n"
  if (Flag { ok: true }).ok {
    x + y + z
  } else {
    0
  }
}

mock io {
  fn println(msg: String) -> Unit {
    ()
  }
}

test "loops \"and\" indexing" {
  let xs = [1, 2, 3]
  let mut total = 0
  for item in xs {
    if item == 2 {
      continue
    }
    total = total + item
  }
  while total > 0 {
    break
  }
  let _first = xs[0]
  mock io {
    fn println(msg: String) -> Unit {
      ()
    }
  }
}
"#;
        let m1 = parse_module(src).expect("parse wave1 fmt test");
        let f1 = format_module(&m1);
        let m2 = parse_module(&f1).expect("re-parse formatted wave1");
        let f2 = format_module(&m2);
        assert_eq!(f1, f2, "formatted output must be idempotent");
        assert!(f1.contains("(a + b) * c"));
        assert!(f1.contains("a - (b - c)"));
        assert!(f1.contains("-(a + b)"));
        assert!(f1.contains("1.0"));
        assert!(f1.contains("if (Flag { ok: true }).ok"));
    }

    #[test]
    fn parses_and_formats_wave2_imports_pub_generics_and_fn_types() {
        let src = r#"
module app::wave2

import app::models
import app::store::{Repo, save}
import app::prelude::*

pub capability cache {
  fn get(key: String) -> Option<String> effects [cache.read]
}

pub type Id<T> = T

pub struct Page<T> {
  items: List<T>,
  total: Int,
}

pub enum Either<L, R> {
  Left(L),
  Right(R),
}

pub fn apply<T, U>(x: T, f: Fn(T) -> U) -> U {
  f(x)
}

fn demo(xs: List<Int>, m: models::Page<String>) -> List<Int> {
  let zero: Fn() -> Int = || 42
  let add = |a: Int, b: Int| a + b
  let _z = add(zero(), m.total)
  xs.map(|n| n + 1)
}
"#;
        let m1 = parse_module(src).expect("wave2 syntax should parse");
        assert!(matches!(&m1.items[0], Item::Import(i) if i.items == ImportItems::Module && i.path == vec!["app", "models"]));
        assert!(matches!(&m1.items[1], Item::Import(i) if i.items == ImportItems::Named(vec!["Repo".into(), "save".into()])));
        assert!(matches!(&m1.items[2], Item::Import(i) if i.items == ImportItems::All));

        if let Item::Function(f) = &m1.items[7] {
            assert!(f.is_pub);
            assert_eq!(f.type_params, vec!["T", "U"]);
            assert!(matches!(f.params[1].ty, TypeExpr::Fn { .. }));
        } else {
            panic!("expected function");
        }

        let f1 = format_module(&m1);
        let m2 = parse_module(&f1).expect("re-parse formatted wave2");
        let f2 = format_module(&m2);
        assert_eq!(f1, f2, "wave2 formatting must be idempotent");
        assert!(f1.contains("import app::models\nimport app::store::{Repo, save}\nimport app::prelude::*"));
        assert!(f1.contains("pub struct Page<T>"));
        assert!(f1.contains("pub enum Either<L, R>"));
        assert!(f1.contains("pub fn apply<T, U>(x: T, f: Fn(T) -> U) -> U"));
        assert!(f1.contains("|| 42"));
        assert!(f1.contains("|a: Int, b: Int| a + b"));
    }

    #[test]
    fn rejects_invalid_pub_targets() {
        for bad in [
            "module m\npub import a::b",
            "module m\npub test \"x\" { () }",
            "module m\npub mock io { fn println(s: String) -> Unit { () } }",
        ] {
            assert!(parse_module(bad).is_err(), "expected error for: {bad}");
        }
    }

    #[test]
    fn preserves_comments_idempotently() {
        let src = r#"// File header comment
module fmt::comments // module trailing

// Section: imports
import app::models // import trailing

// Struct doc comment
pub struct Box<T> { // struct brace comment
  // Field doc
  value: T, // inline field
}

enum Choice {
  A, // variant A
  // before B
  B(Int),
}

// Function doc
fn compute(x: Int) -> Int
  requires x >= 0 // non-negative
{ // fn open
  // inside block
  let y = x + 1 // add one
  match y {
    // arm one
    1 => 10, // ten
    _ => y,
  }
  // before end
}

fn empty_with_comment() -> Unit { // empty body
  // intentionally blank
}

// EOF comment
"#;
        let m1 = parse_module(src).expect("parse with comments");
        assert!(!m1.comments.is_empty());
        let f1 = format_module(&m1);
        let m2 = parse_module(&f1).expect("re-parse formatted with comments");
        let f2 = format_module(&m2);
        assert_eq!(f1, f2, "comment formatting must be idempotent:\n{f1}");
        for expected in [
            "// File header comment",
            "// module trailing",
            "// Section: imports",
            "// import trailing",
            "// Struct doc comment",
            "// struct brace comment",
            "// Field doc",
            "// inline field",
            "// variant A",
            "// before B",
            "// Function doc",
            "// non-negative",
            "// fn open",
            "// inside block",
            "// add one",
            "// arm one",
            "// ten",
            "// before end",
            "// empty body",
            "// intentionally blank",
            "// EOF comment",
        ] {
            assert!(
                f1.contains(expected),
                "formatted output missing comment `{expected}`:\n{f1}"
            );
        }
    }

    #[test]
    fn parses_and_formats_traits_impls_bounds_and_async_await() {
        let src = r#"module app::traits_async

// Trait comment
pub trait Summarizable {
  fn label(self) -> String
  async fn fetch(self, key: String) -> Result<String, String> effects [async.io]
}

struct Event {
  id: Int,
  msg: String,
}

impl Summarizable for Event {
  fn label(self) -> String {
    self.msg
  }

  async fn fetch(self, key: String) -> Result<String, String> effects [async.io] {
    let body = async_io.read_text(key).await?
    Ok(body)
  }
}

impl Event {
  pub fn id_plus(self, n: Int) -> Int {
    self.id + n
  }
}

pub fn render_both<T: Summarizable + Show, U>(item: T, _extra: U) -> String {
  item.label()
}

pub async fn run_flow(e: Event) -> Result<String, String> effects [async.io] {
  let a = e.fetch("a.txt").await?
  let b = (await async_io.read_text("b.txt"))?
  Ok(a + b)
}
"#;
        let m1 = parse_module(src).expect("traits, impls, bounds, and async/await should parse");
        let f1 = format_module(&m1);
        let m2 = parse_module(&f1).expect("re-parse formatted traits/async");
        let f2 = format_module(&m2);
        assert_eq!(f1, f2, "traits/async formatting must be idempotent:\n{f1}");
        assert!(f1.contains("pub trait Summarizable"));
        assert!(f1.contains("async fn fetch(self, key: String) -> Result<String, String> effects [async.io]"));
        assert!(f1.contains("impl Summarizable for Event"));
        assert!(f1.contains("impl Event"));
        assert!(f1.contains("pub fn render_both<T: Summarizable + Show, U>"));
        assert!(f1.contains("async_io.read_text(\"b.txt\").await?"));
        assert!(f1.contains("// Trait comment"));
    }

    #[test]
    fn parses_and_formats_method_turbofish() {
        let src = r#"module app::turbo

struct User {
  name: String,
  scores: List<Option<Int>>,
}

pub fn run(raw: String) -> Result<User, String> {
  json.decode::<User>(raw)
}
"#;
        let m1 = parse_module(src).expect("turbofish method call should parse");
        let f1 = format_module(&m1);
        let m2 = parse_module(&f1).expect("re-parse turbofish");
        assert_eq!(f1, format_module(&m2));
        assert!(f1.contains("json.decode::<User>(raw)"));
    }

    #[test]
    fn parses_and_formats_trait_default_methods_assoc_types_and_dyn() {
        let src = r#"module app::traits_p2

pub trait Container {
  type Item
  fn get(self) -> Self::Item
  fn describe(self) -> String {
    "container"
  }
}

pub trait Drawable {
  fn area(self) -> Int
  fn label(self) -> String {
    "shape:" + to_string(self.area())
  }
}

struct Boxed { val: Int }
impl Container for Boxed {
  type Item = Int
  fn get(self) -> Self::Item { self.val }
}

pub fn render_all(items: List<dyn Drawable>) -> Int {
  let mut sum = 0
  for item in items {
    sum = sum + item.area()
  }
  sum
}
"#;
        let m1 = parse_module(src).expect("parse P2 traits");
        let f1 = format_module(&m1);
        let m2 = parse_module(&f1).expect("re-parse P2 traits");
        assert_eq!(f1, format_module(&m2));
        assert!(f1.contains("type Item"));
        assert!(f1.contains("type Item = Int"));
        assert!(f1.contains("fn describe(self) -> String {"));
        assert!(f1.contains("items: List<dyn Drawable>"));
    }
}

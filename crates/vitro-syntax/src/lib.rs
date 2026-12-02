pub mod ast;
pub mod lexer;
pub mod parser;
pub mod span;
pub mod token;

pub use ast::*;
pub use lexer::{SyntaxError, lex};
pub use parser::Parser;
pub use span::{LineIndex, Span};
pub use token::{Token, TokenKind};

pub fn parse_module(source: &str) -> Result<Module, Vec<SyntaxError>> {
    let tokens = lex(source)?;
    Parser::new(tokens).parse_module()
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
}

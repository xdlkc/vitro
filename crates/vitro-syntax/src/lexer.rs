use crate::ast::Comment;
use crate::span::{LineIndex, Span};
use crate::token::{Token, TokenKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxError {
    pub message: String,
    pub span: Span,
    pub hint: Option<String>,
}

pub fn lex(source: &str) -> Result<Vec<Token>, Vec<SyntaxError>> {
    lex_with_comments(source).map(|(tokens, _)| tokens)
}

pub fn lex_with_comments(source: &str) -> Result<(Vec<Token>, Vec<Comment>), Vec<SyntaxError>> {
    let index = LineIndex::new(source);
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut tokens = Vec::new();
    let mut comments = Vec::new();
    let mut errors = Vec::new();

    while i < len {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }

        // Line comment
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            let start = i;
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            let raw = source[start..i].trim_end_matches('\r');
            comments.push(Comment {
                text: raw.to_string(),
                span: index.span(start, start + raw.len()),
            });
            continue;
        }

        let start = i;

        // String literal
        if b == b'"' {
            i += 1;
            let mut value = String::new();
            let mut closed = false;
            while i < len {
                let ch = source[i..].chars().next().unwrap();
                if ch == '"' {
                    i += 1;
                    closed = true;
                    break;
                }
                if ch == '\\' {
                    i += 1;
                    if i >= len {
                        break;
                    }
                    let esc = source[i..].chars().next().unwrap();
                    i += esc.len_utf8();
                    match esc {
                        'n' => value.push('\n'),
                        'r' => value.push('\r'),
                        't' => value.push('\t'),
                        '\\' => value.push('\\'),
                        '"' => value.push('"'),
                        other => {
                            errors.push(SyntaxError {
                                message: format!("unknown string escape `\\{other}`"),
                                span: index.span(i - esc.len_utf8() - 1, i),
                                hint: Some("Supported escapes are \\n, \\r, \\t, \\\\, and \\\".".into()),
                            });
                            value.push(other);
                        }
                    }
                } else {
                    value.push(ch);
                    i += ch.len_utf8();
                }
            }
            if !closed {
                errors.push(SyntaxError {
                    message: "unterminated string literal".into(),
                    span: index.span(start, i),
                    hint: Some("Add a closing `\"`.".into()),
                });
            }
            tokens.push(Token {
                kind: TokenKind::StringLit(value),
                span: index.span(start, i),
            });
            continue;
        }

        // Number literal (int or float)
        if b.is_ascii_digit() {
            while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                i += 1;
            }
            let is_float =
                i + 1 < len && bytes[i] == b'.' && bytes[i + 1].is_ascii_digit();
            if is_float {
                i += 1; // '.'
                while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                    i += 1;
                }
                let raw: String = source[start..i].chars().filter(|&c| c != '_').collect();
                match raw.parse::<f64>() {
                    Ok(v) => tokens.push(Token {
                        kind: TokenKind::FloatLit(v),
                        span: index.span(start, i),
                    }),
                    Err(_) => errors.push(SyntaxError {
                        message: format!("invalid float literal `{}`", &source[start..i]),
                        span: index.span(start, i),
                        hint: None,
                    }),
                }
            } else {
                let raw: String = source[start..i].chars().filter(|&c| c != '_').collect();
                match raw.parse::<i64>() {
                    Ok(v) => tokens.push(Token {
                        kind: TokenKind::IntLit(v),
                        span: index.span(start, i),
                    }),
                    Err(_) => errors.push(SyntaxError {
                        message: format!("invalid integer literal `{}`", &source[start..i]),
                        span: index.span(start, i),
                        hint: None,
                    }),
                }
            }
            continue;
        }

        // Identifier or keyword
        if b.is_ascii_alphabetic() || b == b'_' {
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &source[start..i];
            let kind = match word {
                "module" => TokenKind::KwModule,
                "import" => TokenKind::KwImport,
                "pub" => TokenKind::KwPub,
                "capability" => TokenKind::KwCapability,
                "type" => TokenKind::KwType,
                "struct" => TokenKind::KwStruct,
                "enum" => TokenKind::KwEnum,
                "trait" => TokenKind::KwTrait,
                "dyn" => TokenKind::KwDyn,
                "impl" => TokenKind::KwImpl,
                "async" => TokenKind::KwAsync,
                "await" => TokenKind::KwAwait,
                "fn" => TokenKind::KwFn,
                "effects" => TokenKind::KwEffects,
                "requires" => TokenKind::KwRequires,
                "ensures" => TokenKind::KwEnsures,
                "let" => TokenKind::KwLet,
                "mut" => TokenKind::KwMut,
                "if" => TokenKind::KwIf,
                "else" => TokenKind::KwElse,
                "match" => TokenKind::KwMatch,
                "while" => TokenKind::KwWhile,
                "for" => TokenKind::KwFor,
                "in" => TokenKind::KwIn,
                "break" => TokenKind::KwBreak,
                "continue" => TokenKind::KwContinue,
                "return" => TokenKind::KwReturn,
                "test" => TokenKind::KwTest,
                "mock" => TokenKind::KwMock,
                "true" => TokenKind::KwTrue,
                "false" => TokenKind::KwFalse,
                _ => TokenKind::Ident(word.to_string()),
            };
            tokens.push(Token {
                kind,
                span: index.span(start, i),
            });
            continue;
        }

        // Multi-char and single-char punctuation
        let next = if i + 1 < len { Some(bytes[i + 1]) } else { None };
        let next2 = if i + 2 < len { Some(bytes[i + 2]) } else { None };

        let kind = match (b, next, next2) {
            (b'.', Some(b'.'), Some(b'=')) => {
                i += 3;
                TokenKind::DotDotEq
            }
            (b'.', Some(b'.'), _) => {
                i += 2;
                TokenKind::DotDot
            }
            (b':', Some(b':'), _) => {
                i += 2;
                TokenKind::ColonColon
            }
            (b'-', Some(b'>'), _) => {
                i += 2;
                TokenKind::Arrow
            }
            (b'=', Some(b'>'), _) => {
                i += 2;
                TokenKind::FatArrow
            }
            (b'=', Some(b'='), _) => {
                i += 2;
                TokenKind::EqEq
            }
            (b'!', Some(b'='), _) => {
                i += 2;
                TokenKind::NotEq
            }
            (b'<', Some(b'='), _) => {
                i += 2;
                TokenKind::LtEq
            }
            (b'>', Some(b'='), _) => {
                i += 2;
                TokenKind::GtEq
            }
            (b'&', Some(b'&'), _) => {
                i += 2;
                TokenKind::AndAnd
            }
            (b'|', Some(b'|'), _) => {
                i += 2;
                TokenKind::OrOr
            }
            (b'{', _, _) => {
                i += 1;
                TokenKind::LBrace
            }
            (b'}', _, _) => {
                i += 1;
                TokenKind::RBrace
            }
            (b'(', _, _) => {
                i += 1;
                TokenKind::LParen
            }
            (b')', _, _) => {
                i += 1;
                TokenKind::RParen
            }
            (b'[', _, _) => {
                i += 1;
                TokenKind::LBracket
            }
            (b']', _, _) => {
                i += 1;
                TokenKind::RBracket
            }
            (b',', _, _) => {
                i += 1;
                TokenKind::Comma
            }
            (b':', _, _) => {
                i += 1;
                TokenKind::Colon
            }
            (b';', _, _) => {
                i += 1;
                TokenKind::Semi
            }
            (b'.', _, _) => {
                i += 1;
                TokenKind::Dot
            }
            (b'?', _, _) => {
                i += 1;
                TokenKind::Question
            }
            (b'|', _, _) => {
                i += 1;
                TokenKind::Pipe
            }
            (b'=', _, _) => {
                i += 1;
                TokenKind::Eq
            }
            (b'<', _, _) => {
                i += 1;
                TokenKind::Lt
            }
            (b'>', _, _) => {
                i += 1;
                TokenKind::Gt
            }
            (b'+', _, _) => {
                i += 1;
                TokenKind::Plus
            }
            (b'-', _, _) => {
                i += 1;
                TokenKind::Minus
            }
            (b'*', _, _) => {
                i += 1;
                TokenKind::Star
            }
            (b'/', _, _) => {
                i += 1;
                TokenKind::Slash
            }
            (b'%', _, _) => {
                i += 1;
                TokenKind::Percent
            }
            (b'!', _, _) => {
                i += 1;
                TokenKind::Bang
            }
            _ => {
                let ch = source[i..].chars().next().unwrap();
                i += ch.len_utf8();
                errors.push(SyntaxError {
                    message: format!("unexpected character `{ch}`"),
                    span: index.span(start, i),
                    hint: None,
                });
                continue;
            }
        };

        tokens.push(Token {
            kind,
            span: index.span(start, i),
        });
    }

    tokens.push(Token {
        kind: TokenKind::Eof,
        span: index.span(len, len),
    });

    if errors.is_empty() {
        Ok((tokens, comments))
    } else {
        Err(errors)
    }
}

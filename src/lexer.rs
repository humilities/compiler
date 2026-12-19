//! Turn source text into tokens. `//` comments are skipped.

use crate::error::Error;
use crate::token::{Token, TokenKind};

pub(crate) fn tokenize(source: &str) -> Result<Vec<Token>, Error> {
    Lexer::new(source).tokenize()
}

struct Lexer<'a> {
    source: &'a str,
    pos: usize,
    line: usize,
}

impl<'a> Lexer<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            source,
            pos: 0,
            line: 1,
        }
    }

    fn tokenize(mut self) -> Result<Vec<Token>, Error> {
        let mut tokens = Vec::new();
        loop {
            self.skip_trivia();
            let line = self.line;
            let Some(ch) = self.peek() else {
                break;
            };
            let kind = match ch {
                '(' => self.symbol(TokenKind::LParen),
                ')' => self.symbol(TokenKind::RParen),
                '{' => self.symbol(TokenKind::LBrace),
                '}' => self.symbol(TokenKind::RBrace),
                ',' => self.symbol(TokenKind::Comma),
                ';' => self.symbol(TokenKind::Semicolon),
                '+' => self.symbol(TokenKind::Plus),
                '-' => self.symbol(TokenKind::Minus),
                '*' => self.symbol(TokenKind::Star),
                '/' => self.symbol(TokenKind::Slash),
                '=' => self.choice('=', TokenKind::EqEq, TokenKind::Eq),
                '!' => self.choice('=', TokenKind::BangEq, TokenKind::Bang),
                '<' => self.choice('=', TokenKind::LtEq, TokenKind::Lt),
                '>' => self.choice('=', TokenKind::GtEq, TokenKind::Gt),
                '&' => self.both('&', TokenKind::And)?,
                '|' => self.both('|', TokenKind::Or)?,
                '"' => self.string()?,
                c if c.is_ascii_digit() => self.number()?,
                c if is_ident_start(c) => self.identifier(),
                c => {
                    return Err(Error::at(line, format!("unexpected character '{c}'")));
                }
            };
            tokens.push(Token { kind, line });
        }
        tokens.push(Token {
            kind: TokenKind::Eof,
            line: self.eof_line(),
        });
        Ok(tokens)
    }

    fn symbol(&mut self, kind: TokenKind) -> TokenKind {
        self.advance();
        kind
    }

    fn choice(&mut self, second: char, yes: TokenKind, no: TokenKind) -> TokenKind {
        self.advance();
        if self.peek() == Some(second) {
            self.advance();
            yes
        } else {
            no
        }
    }

    /// `&&` and `||` only. A single `&` or `|` is still an unexpected character.
    fn both(&mut self, second: char, kind: TokenKind) -> Result<TokenKind, Error> {
        let line = self.line;
        let Some(first) = self.advance() else {
            return Err(Error::at(line, "unexpected character".to_string()));
        };
        if self.peek() == Some(second) {
            self.advance();
            Ok(kind)
        } else {
            Err(Error::at(line, format!("unexpected character '{first}'")))
        }
    }

    fn string(&mut self) -> Result<TokenKind, Error> {
        let line = self.line;
        self.advance();
        let mut value = String::new();
        let mut chunk_start = self.pos;
        loop {
            let pos = self.pos;
            match self.advance() {
                None | Some('\n' | '\r') => {
                    return Err(Error::at(line, "unterminated string"));
                }
                Some('"') => {
                    value.push_str(&self.source[chunk_start..pos]);
                    return Ok(TokenKind::Str(value));
                }
                Some('\\') => {
                    value.push_str(&self.source[chunk_start..pos]);
                    match self.advance() {
                        None | Some('\n' | '\r') => {
                            return Err(Error::at(line, "unterminated string"));
                        }
                        Some('n') => value.push('\n'),
                        Some('t') => value.push('\t'),
                        Some('r') => value.push('\r'),
                        Some('\\') => value.push('\\'),
                        Some('"') => value.push('"'),
                        Some(other) => {
                            return Err(Error::at(line, format!("unknown escape '\\{other}'")));
                        }
                    }
                    chunk_start = self.pos;
                }
                Some(_) => {}
            }
        }
    }

    fn number(&mut self) -> Result<TokenKind, Error> {
        let line = self.line;
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.advance();
        }
        if self.peek().is_some_and(is_ident_continue) {
            return Err(Error::at(line, "invalid number".to_string()));
        }
        let text = &self.source[start..self.pos];
        match text.parse::<i64>() {
            Ok(value) => Ok(TokenKind::Int(value)),
            Err(_) => Err(Error::at(line, "integer literal is too large".to_string())),
        }
    }

    fn identifier(&mut self) -> TokenKind {
        let start = self.pos;
        self.advance();
        while self.peek().is_some_and(is_ident_continue) {
            self.advance();
        }
        let text = &self.source[start..self.pos];
        keyword(text).unwrap_or_else(|| TokenKind::Ident(text.to_string()))
    }

    fn skip_trivia(&mut self) {
        loop {
            match self.peek() {
                Some(' ' | '\t' | '\r') => {
                    self.advance();
                }
                Some('\n') => {
                    self.line += 1;
                    self.advance();
                }
                Some('/') if self.peek_next() == Some('/') => {
                    self.advance();
                    self.advance();
                    while self.peek().is_some_and(|c| c != '\n') {
                        self.advance();
                    }
                }
                _ => break,
            }
        }
    }

    fn eof_line(&self) -> usize {
        // A trailing newline has already moved `line` onto an empty line.
        // Point EOF at the last line that contains source instead.
        if self.source.ends_with('\n') && self.line > 1 {
            self.line - 1
        } else {
            self.line
        }
    }

    fn peek(&self) -> Option<char> {
        self.source[self.pos..].chars().next()
    }

    fn peek_next(&self) -> Option<char> {
        let mut chars = self.source[self.pos..].chars();
        chars.next()?;
        chars.next()
    }

    fn advance(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }
}

fn is_ident_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_'
}

fn is_ident_continue(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn keyword(text: &str) -> Option<TokenKind> {
    Some(match text {
        "fn" => TokenKind::Fn,
        "let" => TokenKind::Let,
        "if" => TokenKind::If,
        "else" => TokenKind::Else,
        "while" => TokenKind::While,
        "return" => TokenKind::Return,
        "print" => TokenKind::Print,
        "true" => TokenKind::True,
        "false" => TokenKind::False,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(source: &str) -> Vec<TokenKind> {
        tokenize(source)
            .unwrap()
            .into_iter()
            .map(|token| token.kind)
            .collect()
    }

    #[test]
    fn tokens_keywords_operators_and_comments() {
        let source = "let // hidden\nx = 1; // tail\nfn f(n) { if n <= 2 { return true; } }\n";
        let tokens = tokenize(source).unwrap();
        let lines: Vec<usize> = tokens.iter().map(|token| token.line).collect();
        assert_eq!(
            tokens
                .into_iter()
                .map(|token| token.kind)
                .collect::<Vec<_>>(),
            vec![
                TokenKind::Let,
                TokenKind::Ident("x".to_string()),
                TokenKind::Eq,
                TokenKind::Int(1),
                TokenKind::Semicolon,
                TokenKind::Fn,
                TokenKind::Ident("f".to_string()),
                TokenKind::LParen,
                TokenKind::Ident("n".to_string()),
                TokenKind::RParen,
                TokenKind::LBrace,
                TokenKind::If,
                TokenKind::Ident("n".to_string()),
                TokenKind::LtEq,
                TokenKind::Int(2),
                TokenKind::LBrace,
                TokenKind::Return,
                TokenKind::True,
                TokenKind::Semicolon,
                TokenKind::RBrace,
                TokenKind::RBrace,
                TokenKind::Eof,
            ]
        );
        assert_eq!(lines[0], 1);
        assert_eq!(lines[1], 2);
        assert_eq!(*lines.last().unwrap(), 3);
    }

    #[test]
    fn two_character_operators() {
        assert_eq!(
            kinds("== != <= >= < > ! ="),
            vec![
                TokenKind::EqEq,
                TokenKind::BangEq,
                TokenKind::LtEq,
                TokenKind::GtEq,
                TokenKind::Lt,
                TokenKind::Gt,
                TokenKind::Bang,
                TokenKind::Eq,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn logical_and_and_or() {
        assert_eq!(
            kinds("a && b || c"),
            vec![
                TokenKind::Ident("a".to_string()),
                TokenKind::And,
                TokenKind::Ident("b".to_string()),
                TokenKind::Or,
                TokenKind::Ident("c".to_string()),
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn single_ampersand_or_bar_is_unexpected() {
        assert_eq!(
            tokenize("let x = &;\n").unwrap_err().to_string(),
            "line 1: unexpected character '&'"
        );
        assert_eq!(
            tokenize("let x = 1;\nlet y = |;\n")
                .unwrap_err()
                .to_string(),
            "line 2: unexpected character '|'"
        );
        assert_eq!(
            tokenize("&& &").unwrap_err().to_string(),
            "line 1: unexpected character '&'"
        );
        assert_eq!(
            tokenize("|| |").unwrap_err().to_string(),
            "line 1: unexpected character '|'"
        );
    }

    #[test]
    fn string_literals() {
        assert_eq!(TokenKind::Str("hi".to_string()).label(), "string");
        assert_eq!(
            kinds("\"\""),
            vec![TokenKind::Str(String::new()), TokenKind::Eof]
        );
        assert_eq!(
            kinds("\"hello\""),
            vec![TokenKind::Str("hello".to_string()), TokenKind::Eof]
        );
        assert_eq!(
            kinds("\"\\n\\t\\r\\\\\\\"\""),
            vec![TokenKind::Str("\n\t\r\\\"".to_string()), TokenKind::Eof]
        );
    }

    #[test]
    fn unknown_string_escape_names_the_line() {
        let err = tokenize("let s = \"ok\";\nlet t = \"\\q\";\n").unwrap_err();
        assert_eq!(err.to_string(), "line 2: unknown escape '\\q'");
    }

    #[test]
    fn unterminated_string_names_the_line() {
        assert_eq!(
            tokenize("\"abc").unwrap_err().to_string(),
            "line 1: unterminated string"
        );
        assert_eq!(
            tokenize("let s = 1;\nlet t = \"abc\n\";\n")
                .unwrap_err()
                .to_string(),
            "line 2: unterminated string"
        );
        assert_eq!(
            tokenize("\"abc\rdef\"").unwrap_err().to_string(),
            "line 1: unterminated string"
        );
    }

    #[test]
    fn unexpected_character_names_the_line() {
        let err = tokenize("let x = 1;\nlet y = $;\n").unwrap_err();
        assert_eq!(err.to_string(), "line 2: unexpected character '$'");
    }

    #[test]
    fn integer_that_does_not_fit_in_i64() {
        let err = tokenize("let x = 9999999999999999999;\n").unwrap_err();
        assert_eq!(err.to_string(), "line 1: integer literal is too large");
    }

    #[test]
    fn invalid_number() {
        let err = tokenize("let x = 1a;\n").unwrap_err();
        assert_eq!(err.to_string(), "line 1: invalid number");
    }

    #[test]
    fn handles_utf8_in_strings_comments_and_errors() {
        assert_eq!(
            kinds("// 你好\n\"风筝\\n🚀\";"),
            vec![
                TokenKind::Str("风筝\n🚀".to_string()),
                TokenKind::Semicolon,
                TokenKind::Eof,
            ]
        );
        let err = tokenize("let x = 1;\n€\n").unwrap_err();
        assert_eq!(err.to_string(), "line 2: unexpected character '€'");
    }
}

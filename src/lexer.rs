//! Turn source text into tokens. `//` comments are skipped.

use crate::error::Error;
use crate::token::{Token, TokenKind};

pub(crate) fn tokenize(source: &str) -> Result<Vec<Token>, Error> {
    Lexer::new(source).tokenize()
}

struct Lexer<'a> {
    source: &'a str,
    chars: Vec<char>,
    pos: usize,
    line: usize,
}

impl<'a> Lexer<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            source,
            chars: source.chars().collect(),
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

    fn number(&mut self) -> Result<TokenKind, Error> {
        let line = self.line;
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.advance();
        }
        if self.peek().is_some_and(is_ident_continue) {
            return Err(Error::at(line, "invalid number".to_string()));
        }
        let text: String = self.chars[start..self.pos].iter().collect();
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
        let text: String = self.chars[start..self.pos].iter().collect();
        keyword(&text).unwrap_or(TokenKind::Ident(text))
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
        self.chars.get(self.pos).copied()
    }

    fn peek_next(&self) -> Option<char> {
        self.chars.get(self.pos + 1).copied()
    }

    fn advance(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += 1;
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
            tokenize("let x = 1;\nlet y = |;\n").unwrap_err().to_string(),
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
}

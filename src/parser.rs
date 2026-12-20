//! Recursive-descent parser.
//!
//! ```text
//! program     = { function | statement } ;
//! function    = "fn" ident "(" [ ident { "," ident } ] ")" block ;
//! block       = "{" { statement } "}" ;
//! statement   = "let" ident "=" expression ";"
//!             | ident "=" expression ";"
//!             | "if" expression block { "else" "if" expression block } [ "else" block ]
//!             | "while" expression block
//!             | "return" expression ";"
//!             | "print" "(" expression ")" ";"
//!             | expression ";" ;
//! expression  = or ;
//! or          = and { "||" and } ;
//! and         = equality { "&&" equality } ;
//! equality    = comparison [ ( "==" | "!=" ) comparison ] ;
//! comparison  = term [ ( "<" | "<=" | ">" | ">=" ) term ] ;
//! term        = factor { ( "+" | "-" ) factor } ;
//! factor      = unary { ( "*" | "/" ) unary } ;
//! unary       = ( "-" | "!" ) unary | call ;
//! call        = primary [ "(" [ expression { "," expression } ] ")" ] ;
//! primary     = integer | string | "true" | "false" | ident | "(" expression ")" ;
//! ```
//!
//! A second operator at the equality or comparison level is a syntax error.
//! `||` and `&&` associate to the left. A single `&` or `|` is not an operator.

use crate::ast::{
    BinaryOp, Expr, ExprId, ExprKind, Function, Param, Program, Stmt, StmtKind, UnaryOp,
};
use crate::error::Error;
use crate::token::{Token, TokenKind};

pub(crate) fn parse(tokens: &[Token]) -> Result<Program, Error> {
    if tokens.is_empty() || !matches!(tokens.last().map(|token| &token.kind), Some(TokenKind::Eof))
    {
        return Err(Error::plain(
            "internal error: token stream is missing the end marker",
        ));
    }
    Parser {
        tokens,
        current: 0,
        next_expr_id: 0,
    }
    .parse_program()
}

struct Parser<'a> {
    tokens: &'a [Token],
    current: usize,
    next_expr_id: usize,
}

impl Parser<'_> {
    fn parse_program(&mut self) -> Result<Program, Error> {
        let mut functions = Vec::new();
        let mut statements = Vec::new();
        while !self.is_eof() {
            if self.eat(|kind| matches!(kind, TokenKind::Fn)) {
                functions.push(self.function()?);
            } else {
                statements.push(self.statement()?);
            }
        }
        Ok(Program {
            functions,
            statements,
        })
    }

    fn function(&mut self) -> Result<Function, Error> {
        let line = self.previous().line;
        let (name, _) = self.consume_ident("a function name")?;
        self.expect(
            |kind| matches!(kind, TokenKind::LParen),
            "'(' after the function name",
        )?;
        let mut params = Vec::new();
        if !self.check(|kind| matches!(kind, TokenKind::RParen)) {
            loop {
                let param = self.consume_ident("a parameter name")?;
                params.push(Param {
                    name: param.0,
                    line: param.1,
                });
                if !self.eat(|kind| matches!(kind, TokenKind::Comma)) {
                    break;
                }
            }
        }
        self.expect(
            |kind| matches!(kind, TokenKind::RParen),
            "')' after the parameter list",
        )?;
        let body = self.block()?;
        Ok(Function {
            name,
            params,
            body,
            line,
        })
    }

    fn block(&mut self) -> Result<Vec<Stmt>, Error> {
        self.expect(
            |kind| matches!(kind, TokenKind::LBrace),
            "'{' to start a block",
        )?;
        let mut stmts = Vec::new();
        while !self.check(|kind| matches!(kind, TokenKind::RBrace)) && !self.is_eof() {
            stmts.push(self.statement()?);
        }
        self.expect(
            |kind| matches!(kind, TokenKind::RBrace),
            "'}' to close the block",
        )?;
        Ok(stmts)
    }

    fn statement(&mut self) -> Result<Stmt, Error> {
        if self.eat(|kind| matches!(kind, TokenKind::Let)) {
            return self.let_stmt();
        }
        if self.eat(|kind| matches!(kind, TokenKind::If)) {
            return self.if_stmt();
        }
        if self.eat(|kind| matches!(kind, TokenKind::While)) {
            return self.while_stmt();
        }
        if self.eat(|kind| matches!(kind, TokenKind::Return)) {
            return self.return_stmt();
        }
        if self.eat(|kind| matches!(kind, TokenKind::Print)) {
            return self.print_stmt();
        }
        if self.eat(|kind| matches!(kind, TokenKind::Fn)) {
            return Err(Error::at(
                self.previous().line,
                "functions can only be declared at the top level",
            ));
        }
        if self.starts_assignment() {
            return self.assign_stmt();
        }
        let value = self.expression()?;
        let line = value.line;
        self.expect(
            |kind| matches!(kind, TokenKind::Semicolon),
            "';' after the expression",
        )?;
        Ok(Stmt {
            kind: StmtKind::Expr(value),
            line,
        })
    }

    fn let_stmt(&mut self) -> Result<Stmt, Error> {
        let line = self.previous().line;
        let (name, _) = self.consume_ident("a variable name after 'let'")?;
        self.expect(
            |kind| matches!(kind, TokenKind::Eq),
            "'=' after the variable name",
        )?;
        let value = self.expression()?;
        self.expect(
            |kind| matches!(kind, TokenKind::Semicolon),
            "';' after the binding",
        )?;
        Ok(Stmt {
            kind: StmtKind::Let { name, value },
            line,
        })
    }

    fn assign_stmt(&mut self) -> Result<Stmt, Error> {
        let (name, line) = self.consume_ident("a variable name")?;
        self.expect(
            |kind| matches!(kind, TokenKind::Eq),
            "'=' after the variable name",
        )?;
        let value = self.expression()?;
        self.expect(
            |kind| matches!(kind, TokenKind::Semicolon),
            "';' after the assignment",
        )?;
        Ok(Stmt {
            kind: StmtKind::Assign { name, value },
            line,
        })
    }

    fn if_stmt(&mut self) -> Result<Stmt, Error> {
        let line = self.previous().line;
        let cond = self.expression()?;
        let then_body = self.block()?;
        let else_body = if self.eat(|kind| matches!(kind, TokenKind::Else)) {
            if self.eat(|kind| matches!(kind, TokenKind::If)) {
                Some(vec![self.if_stmt()?])
            } else {
                Some(self.block()?)
            }
        } else {
            None
        };
        Ok(Stmt {
            kind: StmtKind::If {
                cond,
                then_body,
                else_body,
            },
            line,
        })
    }

    fn while_stmt(&mut self) -> Result<Stmt, Error> {
        let line = self.previous().line;
        let cond = self.expression()?;
        let body = self.block()?;
        Ok(Stmt {
            kind: StmtKind::While { cond, body },
            line,
        })
    }

    fn return_stmt(&mut self) -> Result<Stmt, Error> {
        let line = self.previous().line;
        if self.check(|kind| matches!(kind, TokenKind::Semicolon)) {
            return Err(Error::at(line, "expected a value to return"));
        }
        let value = self.expression()?;
        self.expect(
            |kind| matches!(kind, TokenKind::Semicolon),
            "';' after the return",
        )?;
        Ok(Stmt {
            kind: StmtKind::Return { value },
            line,
        })
    }

    fn print_stmt(&mut self) -> Result<Stmt, Error> {
        let line = self.previous().line;
        self.expect(
            |kind| matches!(kind, TokenKind::LParen),
            "'(' after 'print'",
        )?;
        if self.check(|kind| matches!(kind, TokenKind::RParen)) {
            return Err(Error::at(line, "print expects one value"));
        }
        let value = self.expression()?;
        if self.check(|kind| matches!(kind, TokenKind::Comma)) {
            return Err(Error::at(
                self.peek().line,
                "print expects one value, not a list",
            ));
        }
        self.expect(
            |kind| matches!(kind, TokenKind::RParen),
            "')' after the printed value",
        )?;
        self.expect(
            |kind| matches!(kind, TokenKind::Semicolon),
            "';' after print",
        )?;
        Ok(Stmt {
            kind: StmtKind::Print { value },
            line,
        })
    }

    fn expression(&mut self) -> Result<Expr, Error> {
        self.or()
    }

    fn or(&mut self) -> Result<Expr, Error> {
        let mut expr = self.and()?;
        while let Some((op, line)) = self.eat_or() {
            let right = self.and()?;
            let id = self.next_id();
            expr = Expr::binary(id, op, expr, right, line);
        }
        Ok(expr)
    }

    fn and(&mut self) -> Result<Expr, Error> {
        let mut expr = self.equality()?;
        while let Some((op, line)) = self.eat_and() {
            let right = self.equality()?;
            let id = self.next_id();
            expr = Expr::binary(id, op, expr, right, line);
        }
        Ok(expr)
    }

    fn equality(&mut self) -> Result<Expr, Error> {
        let left = self.comparison()?;
        let Some((op, line)) = self.eat_equality() else {
            return Ok(left);
        };
        let right = self.comparison()?;
        if self.peek_equality().is_some() {
            return Err(Error::at(
                self.peek().line,
                "this operator cannot be chained. Write two separate comparisons",
            ));
        }
        let id = self.next_id();
        Ok(Expr::binary(id, op, left, right, line))
    }

    fn comparison(&mut self) -> Result<Expr, Error> {
        let left = self.term()?;
        let Some((op, line)) = self.eat_ordering() else {
            return Ok(left);
        };
        let right = self.term()?;
        if self.peek_ordering().is_some() {
            return Err(Error::at(
                self.peek().line,
                "this operator cannot be chained. Write two separate comparisons",
            ));
        }
        let id = self.next_id();
        Ok(Expr::binary(id, op, left, right, line))
    }

    fn term(&mut self) -> Result<Expr, Error> {
        let mut expr = self.factor()?;
        while let Some((op, line)) = self.eat_term() {
            let right = self.factor()?;
            let id = self.next_id();
            expr = Expr::binary(id, op, expr, right, line);
        }
        Ok(expr)
    }

    fn factor(&mut self) -> Result<Expr, Error> {
        let mut expr = self.unary()?;
        while let Some((op, line)) = self.eat_factor() {
            let right = self.unary()?;
            let id = self.next_id();
            expr = Expr::binary(id, op, expr, right, line);
        }
        Ok(expr)
    }

    fn unary(&mut self) -> Result<Expr, Error> {
        if self.eat(|kind| matches!(kind, TokenKind::Minus)) {
            let line = self.previous().line;
            let expr = self.unary()?;
            let id = self.next_id();
            return Ok(Expr::unary(id, UnaryOp::Neg, expr, line));
        }
        if self.eat(|kind| matches!(kind, TokenKind::Bang)) {
            let line = self.previous().line;
            let expr = self.unary()?;
            let id = self.next_id();
            return Ok(Expr::unary(id, UnaryOp::Not, expr, line));
        }
        self.call()
    }

    fn call(&mut self) -> Result<Expr, Error> {
        let expr = self.primary()?;
        if !self.eat(|kind| matches!(kind, TokenKind::LParen)) {
            return Ok(expr);
        }
        let ExprKind::Ident(name) = expr.kind else {
            return Err(Error::at(expr.line, "only a function name can be called"));
        };
        let mut args = Vec::new();
        if !self.check(|kind| matches!(kind, TokenKind::RParen)) {
            loop {
                args.push(self.expression()?);
                if !self.eat(|kind| matches!(kind, TokenKind::Comma)) {
                    break;
                }
                if self.check(|kind| matches!(kind, TokenKind::RParen)) {
                    return Err(Error::at(
                        self.peek().line,
                        "expected an argument after ','",
                    ));
                }
            }
        }
        self.expect(
            |kind| matches!(kind, TokenKind::RParen),
            "')' after the arguments",
        )?;
        let id = self.next_id();
        Ok(Expr::call(id, name, args, expr.line))
    }

    fn primary(&mut self) -> Result<Expr, Error> {
        let line = self.peek().line;
        match &self.peek().kind {
            TokenKind::Int(value) => {
                let value = *value;
                self.advance();
                let id = self.next_id();
                Ok(Expr::int(id, value, line))
            }
            TokenKind::Str(value) => {
                let value = value.clone();
                self.advance();
                let id = self.next_id();
                Ok(Expr::str(id, value, line))
            }
            TokenKind::True => {
                self.advance();
                let id = self.next_id();
                Ok(Expr::bool(id, true, line))
            }
            TokenKind::False => {
                self.advance();
                let id = self.next_id();
                Ok(Expr::bool(id, false, line))
            }
            TokenKind::Ident(name) => {
                let name = name.clone();
                self.advance();
                let id = self.next_id();
                Ok(Expr::ident(id, name, line))
            }
            TokenKind::LParen => {
                self.advance();
                let expr = self.expression()?;
                self.expect(
                    |kind| matches!(kind, TokenKind::RParen),
                    "')' after the expression",
                )?;
                Ok(expr)
            }
            TokenKind::Print => Err(Error::at(
                line,
                "print is a statement; it does not produce a value",
            )),
            TokenKind::Return | TokenKind::Let | TokenKind::If | TokenKind::While => {
                Err(Error::at(
                    line,
                    format!(
                        "{} is a statement; it does not produce a value",
                        self.peek().kind.label()
                    ),
                ))
            }
            TokenKind::Fn => Err(Error::at(
                line,
                "functions can only be declared at the top level",
            )),
            TokenKind::Else => Err(Error::at(line, "else has no matching if")),
            _ => Err(self.expected("an expression")),
        }
    }

    fn next_id(&mut self) -> ExprId {
        let id = ExprId(self.next_expr_id);
        self.next_expr_id += 1;
        id
    }

    fn eat_or(&mut self) -> Option<(BinaryOp, usize)> {
        let line = self.peek().line;
        if self.eat(|kind| matches!(kind, TokenKind::Or)) {
            Some((BinaryOp::Or, line))
        } else {
            None
        }
    }

    fn eat_and(&mut self) -> Option<(BinaryOp, usize)> {
        let line = self.peek().line;
        if self.eat(|kind| matches!(kind, TokenKind::And)) {
            Some((BinaryOp::And, line))
        } else {
            None
        }
    }

    fn eat_equality(&mut self) -> Option<(BinaryOp, usize)> {
        let line = self.peek().line;
        if self.eat(|kind| matches!(kind, TokenKind::EqEq)) {
            Some((BinaryOp::Eq, line))
        } else if self.eat(|kind| matches!(kind, TokenKind::BangEq)) {
            Some((BinaryOp::Ne, line))
        } else {
            None
        }
    }

    fn eat_ordering(&mut self) -> Option<(BinaryOp, usize)> {
        let line = self.peek().line;
        if self.eat(|kind| matches!(kind, TokenKind::Lt)) {
            Some((BinaryOp::Lt, line))
        } else if self.eat(|kind| matches!(kind, TokenKind::LtEq)) {
            Some((BinaryOp::Le, line))
        } else if self.eat(|kind| matches!(kind, TokenKind::Gt)) {
            Some((BinaryOp::Gt, line))
        } else if self.eat(|kind| matches!(kind, TokenKind::GtEq)) {
            Some((BinaryOp::Ge, line))
        } else {
            None
        }
    }

    fn eat_term(&mut self) -> Option<(BinaryOp, usize)> {
        let line = self.peek().line;
        if self.eat(|kind| matches!(kind, TokenKind::Plus)) {
            Some((BinaryOp::Add, line))
        } else if self.eat(|kind| matches!(kind, TokenKind::Minus)) {
            Some((BinaryOp::Sub, line))
        } else {
            None
        }
    }

    fn eat_factor(&mut self) -> Option<(BinaryOp, usize)> {
        let line = self.peek().line;
        if self.eat(|kind| matches!(kind, TokenKind::Star)) {
            Some((BinaryOp::Mul, line))
        } else if self.eat(|kind| matches!(kind, TokenKind::Slash)) {
            Some((BinaryOp::Div, line))
        } else {
            None
        }
    }

    fn peek_equality(&self) -> Option<BinaryOp> {
        match self.peek().kind {
            TokenKind::EqEq => Some(BinaryOp::Eq),
            TokenKind::BangEq => Some(BinaryOp::Ne),
            _ => None,
        }
    }

    fn peek_ordering(&self) -> Option<BinaryOp> {
        match self.peek().kind {
            TokenKind::Lt => Some(BinaryOp::Lt),
            TokenKind::LtEq => Some(BinaryOp::Le),
            TokenKind::Gt => Some(BinaryOp::Gt),
            TokenKind::GtEq => Some(BinaryOp::Ge),
            _ => None,
        }
    }

    fn starts_assignment(&self) -> bool {
        matches!(self.peek().kind, TokenKind::Ident(_))
            && matches!(self.peek_next().kind, TokenKind::Eq)
    }

    fn consume_ident(&mut self, what: &str) -> Result<(String, usize), Error> {
        let line = self.peek().line;
        let name = match &self.peek().kind {
            TokenKind::Ident(name) => name.clone(),
            _ => return Err(self.expected(what)),
        };
        self.advance();
        Ok((name, line))
    }

    fn expect(&mut self, pred: impl Fn(&TokenKind) -> bool, what: &str) -> Result<(), Error> {
        if self.check(&pred) {
            self.advance();
            Ok(())
        } else {
            Err(self.expected(what))
        }
    }

    fn expected(&self, what: &str) -> Error {
        Error::at(
            self.peek().line,
            format!("expected {what}, found {}", self.peek().kind.label()),
        )
    }

    fn check(&self, pred: impl Fn(&TokenKind) -> bool) -> bool {
        pred(&self.peek().kind)
    }

    fn eat(&mut self, pred: impl Fn(&TokenKind) -> bool) -> bool {
        if self.check(pred) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn is_eof(&self) -> bool {
        matches!(self.peek().kind, TokenKind::Eof)
    }

    fn peek(&self) -> &Token {
        &self.tokens[self.current.min(self.tokens.len() - 1)]
    }

    fn peek_next(&self) -> &Token {
        &self.tokens[(self.current + 1).min(self.tokens.len() - 1)]
    }

    fn advance(&mut self) -> &Token {
        let index = self.current.min(self.tokens.len() - 1);
        if !matches!(self.tokens[index].kind, TokenKind::Eof) {
            self.current += 1;
        }
        &self.tokens[index]
    }

    fn previous(&self) -> &Token {
        &self.tokens[self.current - 1]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::{BinaryOp, ExprKind, StmtKind};
    use crate::lexer::tokenize;

    fn parse_src(source: &str) -> Result<Program, Error> {
        parse(&tokenize(source).unwrap())
    }

    #[test]
    fn multiplication_binds_tighter_than_addition() {
        let program = parse_src("print(1 + 2 * 3);\n").unwrap();
        let StmtKind::Print { value } = &program.statements[0].kind else {
            panic!("expected print");
        };
        let ExprKind::Binary {
            op: BinaryOp::Add,
            left,
            right,
        } = &value.kind
        else {
            panic!("expected addition, got {value:?}");
        };
        assert!(matches!(left.kind, ExprKind::Int(1)));
        let ExprKind::Binary {
            op: BinaryOp::Mul,
            left,
            right,
        } = &right.kind
        else {
            panic!("expected multiplication, got {right:?}");
        };
        assert!(matches!(left.kind, ExprKind::Int(2)));
        assert!(matches!(right.kind, ExprKind::Int(3)));
    }

    #[test]
    fn parses_functions_control_flow_and_assignment() {
        let source = "\
fn fib(n) {
  if n < 2 {
    return n;
  } else if n == 2 {
    return 1;
  } else {
    return fib(n - 1);
  }
}
let n = 10;
while n > 0 {
  n = n - 1;
}
print(fib(n));
";
        let program = parse_src(source).unwrap();
        assert_eq!(program.functions.len(), 1);
        assert_eq!(program.functions[0].name, "fib");
        assert_eq!(program.functions[0].params.len(), 1);
        assert_eq!(program.statements.len(), 3);
        assert!(matches!(program.statements[0].kind, StmtKind::Let { .. }));
        assert!(matches!(program.statements[1].kind, StmtKind::While { .. }));
        assert!(matches!(program.statements[2].kind, StmtKind::Print { .. }));
    }

    #[test]
    fn syntax_error_names_the_line() {
        let err = parse_src("fn f() {\n  return 1\n}\n").unwrap_err();
        assert_eq!(
            err.to_string(),
            "line 3: expected ';' after the return, found '}'"
        );
    }

    #[test]
    fn missing_semicolon_at_end_of_file_uses_the_last_source_line() {
        let err = parse_src("let x = 1\n").unwrap_err();
        assert_eq!(
            err.to_string(),
            "line 1: expected ';' after the binding, found the end of the file"
        );
    }

    #[test]
    fn comparison_operators_cannot_be_chained() {
        let err = parse_src("print(1 < 2 < 3);\n").unwrap_err();
        assert_eq!(
            err.to_string(),
            "line 1: this operator cannot be chained. Write two separate comparisons"
        );
    }

    #[test]
    fn or_is_looser_than_and_and_and_is_looser_than_equality() {
        let program = parse_src("print(true || false && 1 == 1);\n").unwrap();
        let StmtKind::Print { value } = &program.statements[0].kind else {
            panic!("expected print");
        };
        let ExprKind::Binary {
            op: BinaryOp::Or,
            left,
            right,
        } = &value.kind
        else {
            panic!("expected ||, got {value:?}");
        };
        assert!(matches!(left.kind, ExprKind::Bool(true)));
        let ExprKind::Binary {
            op: BinaryOp::And,
            left,
            right,
        } = &right.kind
        else {
            panic!("expected &&, got {right:?}");
        };
        assert!(matches!(left.kind, ExprKind::Bool(false)));
        let ExprKind::Binary {
            op: BinaryOp::Eq, ..
        } = &right.kind
        else {
            panic!("expected ==, got {right:?}");
        };
    }

    #[test]
    fn and_on_the_left_of_or_still_binds_tighter() {
        let program = parse_src("print(1 == 2 && 3 == 4 || 5 == 6);\n").unwrap();
        let StmtKind::Print { value } = &program.statements[0].kind else {
            panic!("expected print");
        };
        let ExprKind::Binary {
            op: BinaryOp::Or,
            left,
            right,
        } = &value.kind
        else {
            panic!("expected ||, got {value:?}");
        };
        assert!(matches!(
            left.kind,
            ExprKind::Binary {
                op: BinaryOp::And,
                ..
            }
        ));
        assert!(matches!(
            right.kind,
            ExprKind::Binary {
                op: BinaryOp::Eq,
                ..
            }
        ));
    }

    #[test]
    fn logical_operators_associate_left() {
        let program = parse_src("print(true || false || true && false && true);\n").unwrap();
        let StmtKind::Print { value } = &program.statements[0].kind else {
            panic!("expected print");
        };
        let ExprKind::Binary {
            op: BinaryOp::Or,
            left,
            right,
        } = &value.kind
        else {
            panic!("expected ||, got {value:?}");
        };
        assert!(matches!(
            left.kind,
            ExprKind::Binary {
                op: BinaryOp::Or,
                ..
            }
        ));
        let ExprKind::Binary {
            op: BinaryOp::And,
            left,
            ..
        } = &right.kind
        else {
            panic!("expected &&, got {right:?}");
        };
        assert!(matches!(
            left.kind,
            ExprKind::Binary {
                op: BinaryOp::And,
                ..
            }
        ));
    }

    #[test]
    fn a_single_ampersand_or_bar_is_a_syntax_error() {
        let err = tokenize("print(true & false);\n").unwrap_err();
        assert_eq!(err.to_string(), "line 1: unexpected character '&'");
        let err = tokenize("print(true | false);\n").unwrap_err();
        assert_eq!(err.to_string(), "line 1: unexpected character '|'");
    }

    #[test]
    fn parses_string_literals() {
        let source = "\
fn greet(name) {
  return name;
}
let hi = \"hello\" + \" \" + \"world\";
print(greet(\"kite\"));
print(hi == \"hello world\");
";
        let program = parse_src(source).unwrap();
        let StmtKind::Let { name, value } = &program.statements[0].kind else {
            panic!("expected let");
        };
        assert_eq!(name, "hi");
        let ExprKind::Binary {
            op: BinaryOp::Add,
            left,
            right,
        } = &value.kind
        else {
            panic!("expected concatenation, got {value:?}");
        };
        assert!(matches!(right.kind, ExprKind::Str(ref text) if text == "world"));
        let ExprKind::Binary {
            op: BinaryOp::Add,
            left,
            right,
        } = &left.kind
        else {
            panic!("expected nested concatenation, got {left:?}");
        };
        assert!(matches!(left.kind, ExprKind::Str(ref text) if text == "hello"));
        assert!(matches!(right.kind, ExprKind::Str(ref text) if text == " "));

        let StmtKind::Print { value } = &program.statements[1].kind else {
            panic!("expected print");
        };
        let ExprKind::Call { name, args } = &value.kind else {
            panic!("expected call, got {value:?}");
        };
        assert_eq!(name, "greet");
        assert_eq!(args.len(), 1);
        assert!(matches!(args[0].kind, ExprKind::Str(ref text) if text == "kite"));

        let StmtKind::Print { value } = &program.statements[2].kind else {
            panic!("expected print");
        };
        let ExprKind::Binary {
            op: BinaryOp::Eq,
            left,
            right,
        } = &value.kind
        else {
            panic!("expected equality, got {value:?}");
        };
        assert!(matches!(left.kind, ExprKind::Ident(ref name) if name == "hi"));
        assert!(matches!(right.kind, ExprKind::Str(ref text) if text == "hello world"));
    }

    #[test]
    fn nested_function_is_rejected() {
        let err = parse_src("fn f() {\n  fn g() { return 1; }\n  return 1;\n}\n").unwrap_err();
        assert_eq!(
            err.to_string(),
            "line 2: functions can only be declared at the top level"
        );
    }
}

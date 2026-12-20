//! The syntax tree produced by the parser.

#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    pub functions: Vec<Function>,
    pub statements: Vec<Stmt>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Function {
    pub name: String,
    pub params: Vec<Param>,
    pub body: Vec<Stmt>,
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub name: String,
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stmt {
    pub kind: StmtKind,
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StmtKind {
    Let {
        name: String,
        value: Expr,
    },
    Assign {
        name: String,
        value: Expr,
    },
    If {
        cond: Expr,
        then_body: Vec<Stmt>,
        else_body: Option<Vec<Stmt>>,
    },
    While {
        cond: Expr,
        body: Vec<Stmt>,
    },
    Return {
        value: Expr,
    },
    Print {
        value: Expr,
    },
    Expr(Expr),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ExprId(pub usize);

#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    pub id: ExprId,
    pub kind: ExprKind,
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExprKind {
    Int(i64),
    Bool(bool),
    Str(String),
    Ident(String),
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
    },
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Call {
        name: String,
        args: Vec<Expr>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Not,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

impl BinaryOp {
    pub(crate) fn symbol(self) -> &'static str {
        match self {
            BinaryOp::Add => "+",
            BinaryOp::Sub => "-",
            BinaryOp::Mul => "*",
            BinaryOp::Div => "/",
            BinaryOp::Eq => "==",
            BinaryOp::Ne => "!=",
            BinaryOp::Lt => "<",
            BinaryOp::Le => "<=",
            BinaryOp::Gt => ">",
            BinaryOp::Ge => ">=",
            BinaryOp::And => "&&",
            BinaryOp::Or => "||",
        }
    }
}

impl Expr {
    pub(crate) fn int(id: ExprId, value: i64, line: usize) -> Self {
        Self {
            id,
            kind: ExprKind::Int(value),
            line,
        }
    }

    pub(crate) fn bool(id: ExprId, value: bool, line: usize) -> Self {
        Self {
            id,
            kind: ExprKind::Bool(value),
            line,
        }
    }

    pub(crate) fn ident(id: ExprId, name: String, line: usize) -> Self {
        Self {
            id,
            kind: ExprKind::Ident(name),
            line,
        }
    }

    pub(crate) fn str(id: ExprId, value: String, line: usize) -> Self {
        Self {
            id,
            kind: ExprKind::Str(value),
            line,
        }
    }

    pub(crate) fn unary(id: ExprId, op: UnaryOp, expr: Expr, line: usize) -> Self {
        Self {
            id,
            kind: ExprKind::Unary {
                op,
                expr: Box::new(expr),
            },
            line,
        }
    }

    pub(crate) fn binary(id: ExprId, op: BinaryOp, left: Expr, right: Expr, line: usize) -> Self {
        Self {
            id,
            kind: ExprKind::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            },
            line,
        }
    }

    pub(crate) fn call(id: ExprId, name: String, args: Vec<Expr>, line: usize) -> Self {
        Self {
            id,
            kind: ExprKind::Call { name, args },
            line,
        }
    }
}

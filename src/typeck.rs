//! Monomorphic type inference.
//!
//! Integers, booleans, and strings are the only types. Each variable, parameter, and
//! return slot starts unknown and is constrained by how it is used. Constraints
//! are solved with a union-find, so mutually recursive functions type-check in
//! one walk. A binding that is still unknown at the end is an error.

use std::collections::HashMap;

use crate::ast::{BinaryOp, Expr, ExprId, ExprKind, Function, Program, Stmt, StmtKind, UnaryOp};
use crate::error::Error;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Type {
    Int,
    Bool,
    Str,
}

impl Type {
    fn name(self) -> &'static str {
        match self {
            Type::Int => "an int",
            Type::Bool => "a bool",
            Type::Str => "a string",
        }
    }
}

#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FnSig {
    pub params: Vec<Type>,
    pub ret: Type,
}

#[derive(Debug, Clone)]
pub(crate) struct TypeInfo {
    expr_types: HashMap<ExprId, Type>,
    /// Populated for upcoming x86_64 backend function lowering (M3).
    #[allow(dead_code)]
    fn_sigs: HashMap<String, FnSig>,
}

impl TypeInfo {
    pub(crate) fn expr_type(&self, id: ExprId) -> Option<Type> {
        self.expr_types.get(&id).copied()
    }

    #[allow(dead_code)]
    pub(crate) fn fn_sig(&self, name: &str) -> Option<&FnSig> {
        self.fn_sigs.get(name)
    }
}

#[derive(Clone, Copy)]
struct TypeId(usize);

struct Node {
    parent: usize,
    concrete: Option<Type>,
}

struct Infer {
    nodes: Vec<Node>,
}

impl Infer {
    fn new() -> Self {
        Self { nodes: Vec::new() }
    }

    fn fresh(&mut self) -> TypeId {
        let id = self.nodes.len();
        self.nodes.push(Node {
            parent: id,
            concrete: None,
        });
        TypeId(id)
    }

    fn find(&mut self, id: TypeId) -> usize {
        let mut root = id.0;
        while self.nodes[root].parent != root {
            root = self.nodes[root].parent;
        }
        let mut cursor = id.0;
        while cursor != root {
            let next = self.nodes[cursor].parent;
            self.nodes[cursor].parent = root;
            cursor = next;
        }
        root
    }

    fn concrete_of(&mut self, id: TypeId) -> Option<Type> {
        let root = self.find(id);
        self.nodes[root].concrete
    }

    fn force(&mut self, id: TypeId, ty: Type) {
        let root = self.find(id);
        self.nodes[root].concrete = Some(ty);
    }

    fn demand(
        &mut self,
        id: TypeId,
        want: Type,
        line: usize,
        expectation: &str,
    ) -> Result<(), Error> {
        match self.concrete_of(id) {
            Some(got) if got == want => Ok(()),
            Some(got) => Err(Error::at(
                line,
                format!("{expectation}, found {}", got.name()),
            )),
            None => {
                self.force(id, want);
                Ok(())
            }
        }
    }

    fn unify(
        &mut self,
        left: TypeId,
        right: TypeId,
        line: usize,
        message: impl FnOnce(Type, Type) -> String,
    ) -> Result<(), Error> {
        let left_root = self.find(left);
        let right_root = self.find(right);
        if left_root == right_root {
            return Ok(());
        }
        match (
            self.nodes[left_root].concrete,
            self.nodes[right_root].concrete,
        ) {
            (Some(left_ty), Some(right_ty)) if left_ty != right_ty => {
                Err(Error::at(line, message(left_ty, right_ty)))
            }
            (left_ty, right_ty) => {
                self.nodes[right_root].parent = left_root;
                self.nodes[right_root].concrete = None;
                self.nodes[left_root].concrete = left_ty.or(right_ty);
                Ok(())
            }
        }
    }
}

struct Sig {
    name: String,
    line: usize,
    params: Vec<ParamSlot>,
    ret: TypeId,
}

#[derive(Clone)]
struct ParamSlot {
    name: String,
    ty: TypeId,
    line: usize,
}

#[derive(Clone)]
struct LocalSlot {
    name: String,
    ty: TypeId,
    line: usize,
}

struct Var {
    name: String,
    ty: TypeId,
}

struct Checker {
    infer: Infer,
    functions: HashMap<String, Sig>,
    order: Vec<String>,
    scopes: Vec<Vec<Var>>,
    locals: Vec<LocalSlot>,
    in_function: bool,
    current_fn: String,
    current_ret: Option<TypeId>,
    /// Additions whose type was still unknown. Resolved later to int or string.
    add_sites: Vec<(TypeId, usize)>,
    /// Expression type variables collected during checking, resolved in `finish`.
    expr_types: Vec<(ExprId, TypeId, usize)>,
}

pub(crate) fn check(program: &Program) -> Result<TypeInfo, Error> {
    let mut checker = Checker::new();
    for function in &program.functions {
        checker.register(function)?;
    }
    for function in &program.functions {
        checker.check_function(function)?;
    }
    checker.check_toplevel(&program.statements)?;
    checker.finish()
}

impl Checker {
    fn new() -> Self {
        Self {
            infer: Infer::new(),
            functions: HashMap::new(),
            order: Vec::new(),
            scopes: Vec::new(),
            locals: Vec::new(),
            in_function: false,
            current_fn: String::new(),
            current_ret: None,
            add_sites: Vec::new(),
            expr_types: Vec::new(),
        }
    }

    fn register(&mut self, function: &Function) -> Result<(), Error> {
        if self.functions.contains_key(&function.name) {
            return Err(Error::at(
                function.line,
                format!("function '{}' is already defined", function.name),
            ));
        }
        let mut params = Vec::new();
        for param in &function.params {
            if params
                .iter()
                .any(|slot: &ParamSlot| slot.name == param.name)
            {
                return Err(Error::at(
                    param.line,
                    format!("parameter '{}' is listed twice", param.name),
                ));
            }
            params.push(ParamSlot {
                name: param.name.clone(),
                ty: self.infer.fresh(),
                line: param.line,
            });
        }
        let sig = Sig {
            name: function.name.clone(),
            line: function.line,
            params,
            ret: self.infer.fresh(),
        };
        self.order.push(function.name.clone());
        self.functions.insert(function.name.clone(), sig);
        Ok(())
    }

    fn check_function(&mut self, function: &Function) -> Result<(), Error> {
        let sig = self
            .functions
            .get(&function.name)
            .expect("function was registered");
        let params: Vec<(String, TypeId)> = sig
            .params
            .iter()
            .map(|param| (param.name.clone(), param.ty))
            .collect();
        let ret = sig.ret;
        self.current_fn = function.name.clone();
        self.current_ret = Some(ret);
        self.in_function = true;
        self.scopes.push(Vec::new());
        for (name, ty) in params {
            self.bind(name, ty);
        }
        self.check_statements(&function.body)?;
        if !returns_on_all_paths(&function.body) {
            return Err(Error::at(
                function.line,
                format!(
                    "function '{}' can finish without returning a value",
                    function.name
                ),
            ));
        }
        self.scopes.pop();
        self.in_function = false;
        self.current_ret = None;
        Ok(())
    }

    fn check_toplevel(&mut self, statements: &[Stmt]) -> Result<(), Error> {
        self.in_function = false;
        self.current_fn.clear();
        self.current_ret = None;
        self.scopes.push(Vec::new());
        self.check_statements(statements)?;
        self.scopes.pop();
        Ok(())
    }

    fn check_statements(&mut self, statements: &[Stmt]) -> Result<(), Error> {
        let mut finished = false;
        for statement in statements {
            if finished {
                return Err(Error::at(statement.line, "this statement is unreachable"));
            }
            self.check_statement(statement)?;
            if statement_returns(statement) {
                finished = true;
            }
        }
        Ok(())
    }

    fn check_statement(&mut self, statement: &Stmt) -> Result<(), Error> {
        match &statement.kind {
            StmtKind::Let { name, value } => {
                if self.defined_here(name) {
                    return Err(Error::at(
                        statement.line,
                        format!("'{name}' is already defined in this block"),
                    ));
                }
                let ty = self.check_expr(value)?;
                self.bind(name.clone(), ty);
                self.locals.push(LocalSlot {
                    name: name.clone(),
                    ty,
                    line: statement.line,
                });
                Ok(())
            }
            StmtKind::Assign { name, value } => {
                let var_ty = self.lookup_assign(name, statement.line)?;
                let val_ty = self.check_expr(value)?;
                self.unify_assign(var_ty, val_ty, name, statement.line)
            }
            StmtKind::If {
                cond,
                then_body,
                else_body,
            } => {
                self.demand_cond(cond, "'if' condition must be a bool")?;
                self.in_block(then_body)?;
                if let Some(else_body) = else_body {
                    self.in_block(else_body)?;
                }
                Ok(())
            }
            StmtKind::While { cond, body } => {
                self.demand_cond(cond, "'while' condition must be a bool")?;
                self.in_block(body)
            }
            StmtKind::Return { value } => {
                if !self.in_function {
                    return Err(Error::at(
                        statement.line,
                        "return can only be used inside a function",
                    ));
                }
                let ty = self.check_expr(value)?;
                let ret = self.current_ret.expect("function has a return type");
                let fname = self.current_fn.clone();
                self.unify_return(ret, ty, &fname, statement.line)
            }
            StmtKind::Print { value } => {
                // Print accepts an int, a bool, or a string. An unknown value
                // stays unknown and is reported later if nothing else determines it.
                let _ = self.check_expr(value)?;
                Ok(())
            }
            StmtKind::Expr(expr) => {
                let _ = self.check_expr(expr)?;
                Ok(())
            }
        }
    }

    fn in_block(&mut self, statements: &[Stmt]) -> Result<(), Error> {
        self.scopes.push(Vec::new());
        self.check_statements(statements)?;
        self.scopes.pop();
        Ok(())
    }

    fn demand_cond(&mut self, cond: &Expr, expectation: &str) -> Result<(), Error> {
        let ty = self.check_expr(cond)?;
        self.infer.demand(ty, Type::Bool, cond.line, expectation)
    }

    fn check_expr(&mut self, expr: &Expr) -> Result<TypeId, Error> {
        let ty = match &expr.kind {
            ExprKind::Int(_) => self.fresh_concrete(Type::Int),
            ExprKind::Bool(_) => self.fresh_concrete(Type::Bool),
            ExprKind::Str(_) => self.fresh_concrete(Type::Str),
            ExprKind::Ident(name) => self.lookup_value(name, expr.line)?,
            ExprKind::Unary { op, expr: inner } => {
                let ty = self.check_expr(inner)?;
                let (want, result, expectation) = match op {
                    UnaryOp::Neg => (Type::Int, Type::Int, "unary '-' expects an int"),
                    UnaryOp::Not => (Type::Bool, Type::Bool, "unary '!' expects a bool"),
                };
                self.infer.demand(ty, want, inner.line, expectation)?;
                self.fresh_concrete(result)
            }
            ExprKind::Binary { op, left, right } => {
                self.check_binary(*op, left, right, expr.line)?
            }
            ExprKind::Call { name, args } => self.check_call(name, args, expr.line)?,
        };
        self.expr_types.push((expr.id, ty, expr.line));
        Ok(ty)
    }

    fn check_binary(
        &mut self,
        op: BinaryOp,
        left: &Expr,
        right: &Expr,
        line: usize,
    ) -> Result<TypeId, Error> {
        let left_ty = self.check_expr(left)?;
        let right_ty = self.check_expr(right)?;
        match op {
            BinaryOp::Add => self.check_add(left_ty, right_ty, line),
            BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div => {
                self.infer.demand(
                    left_ty,
                    Type::Int,
                    left.line,
                    &format!("the left side of '{}' must be an int", op.symbol()),
                )?;
                self.infer.demand(
                    right_ty,
                    Type::Int,
                    right.line,
                    &format!("the right side of '{}' must be an int", op.symbol()),
                )?;
                Ok(self.fresh_concrete(Type::Int))
            }
            BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
                self.infer.demand(
                    left_ty,
                    Type::Int,
                    left.line,
                    &format!("the left side of '{}' must be an int", op.symbol()),
                )?;
                self.infer.demand(
                    right_ty,
                    Type::Int,
                    right.line,
                    &format!("the right side of '{}' must be an int", op.symbol()),
                )?;
                Ok(self.fresh_concrete(Type::Bool))
            }
            BinaryOp::And | BinaryOp::Or => {
                self.infer.demand(
                    left_ty,
                    Type::Bool,
                    left.line,
                    &format!("the left side of '{}' must be a bool", op.symbol()),
                )?;
                self.infer.demand(
                    right_ty,
                    Type::Bool,
                    right.line,
                    &format!("the right side of '{}' must be a bool", op.symbol()),
                )?;
                Ok(self.fresh_concrete(Type::Bool))
            }
            BinaryOp::Eq | BinaryOp::Ne => {
                match (
                    self.infer.concrete_of(left_ty),
                    self.infer.concrete_of(right_ty),
                ) {
                    (Some(left_concrete), Some(right_concrete))
                        if left_concrete != right_concrete =>
                    {
                        return Err(Error::at(
                            line,
                            format!(
                                "the two sides of '{}' have different types: the left is {}, the right is {}",
                                op.symbol(),
                                left_concrete.name(),
                                right_concrete.name()
                            ),
                        ));
                    }
                    _ => {}
                }
                let symbol = op.symbol();
                self.infer.unify(left_ty, right_ty, line, move |_, _| {
                    format!("the two sides of '{symbol}' have different types")
                })?;
                Ok(self.fresh_concrete(Type::Bool))
            }
        }
    }

    fn check_add(
        &mut self,
        left_ty: TypeId,
        right_ty: TypeId,
        line: usize,
    ) -> Result<TypeId, Error> {
        self.infer
            .unify(left_ty, right_ty, line, |left_concrete, right_concrete| {
                format!(
                    "the two sides of '+' have different types: the left is {}, the right is {}",
                    left_concrete.name(),
                    right_concrete.name()
                )
            })?;
        match self.infer.concrete_of(left_ty) {
            Some(Type::Int) | Some(Type::Str) => Ok(left_ty),
            Some(Type::Bool) => Err(Error::at(
                line,
                "'+' requires an int or a string, found a bool",
            )),
            // A later call can still decide between int and string.
            None => {
                self.add_sites.push((left_ty, line));
                Ok(left_ty)
            }
        }
    }

    fn check_call(&mut self, name: &str, args: &[Expr], line: usize) -> Result<TypeId, Error> {
        if self.lookup(name).is_some() {
            return Err(Error::at(
                line,
                format!("'{name}' is a variable, not a function"),
            ));
        }
        let Some(sig) = self.functions.get(name) else {
            return Err(Error::at(line, format!("unknown function '{name}'")));
        };
        if sig.params.len() != args.len() {
            return Err(Error::at(
                line,
                format!(
                    "function '{name}' expects {}, but {}",
                    count_phrase(sig.params.len(), "argument"),
                    given_phrase(args.len())
                ),
            ));
        }
        let params: Vec<(String, TypeId)> = sig
            .params
            .iter()
            .map(|param| (param.name.clone(), param.ty))
            .collect();
        let ret = sig.ret;
        let fname = name.to_string();
        for (arg, (param_name, param_ty)) in args.iter().zip(params) {
            let arg_ty = self.check_expr(arg)?;
            self.unify_arg(arg_ty, param_ty, &param_name, &fname, arg.line)?;
        }
        Ok(ret)
    }

    fn unify_arg(
        &mut self,
        arg_ty: TypeId,
        param_ty: TypeId,
        param_name: &str,
        fname: &str,
        line: usize,
    ) -> Result<(), Error> {
        match (
            self.infer.concrete_of(arg_ty),
            self.infer.concrete_of(param_ty),
        ) {
            (Some(arg), Some(param)) if arg != param => {
                return Err(Error::at(
                    line,
                    format!(
                        "argument for parameter '{param_name}' of function '{fname}' must be {}, found {}",
                        param.name(),
                        arg.name()
                    ),
                ));
            }
            _ => {}
        }
        let param_name = param_name.to_string();
        let fname = fname.to_string();
        self.infer.unify(arg_ty, param_ty, line, move |_, _| {
            format!(
                "argument for parameter '{param_name}' of function '{fname}' has the wrong type"
            )
        })
    }

    fn unify_assign(
        &mut self,
        var_ty: TypeId,
        val_ty: TypeId,
        name: &str,
        line: usize,
    ) -> Result<(), Error> {
        match (
            self.infer.concrete_of(var_ty),
            self.infer.concrete_of(val_ty),
        ) {
            (Some(var_concrete), Some(val_concrete)) if var_concrete != val_concrete => {
                return Err(Error::at(
                    line,
                    format!(
                        "cannot assign {} to '{name}', which is {}",
                        val_concrete.name(),
                        var_concrete.name()
                    ),
                ));
            }
            _ => {}
        }
        let name = name.to_string();
        self.infer.unify(var_ty, val_ty, line, move |_, _| {
            format!("cannot assign this value to '{name}'")
        })
    }

    fn unify_return(
        &mut self,
        ret: TypeId,
        value: TypeId,
        fname: &str,
        line: usize,
    ) -> Result<(), Error> {
        match (self.infer.concrete_of(ret), self.infer.concrete_of(value)) {
            (Some(ret_ty), Some(val_ty)) if ret_ty != val_ty => {
                return Err(Error::at(
                    line,
                    format!(
                        "cannot return {} from function '{fname}', which returns {}",
                        val_ty.name(),
                        ret_ty.name()
                    ),
                ));
            }
            _ => {}
        }
        let fname = fname.to_string();
        self.infer.unify(ret, value, line, move |_, _| {
            format!("returned value does not match the return type of function '{fname}'")
        })
    }

    fn lookup_value(&mut self, name: &str, line: usize) -> Result<TypeId, Error> {
        if let Some(ty) = self.lookup(name) {
            return Ok(ty);
        }
        if self.functions.contains_key(name) {
            return Err(Error::at(
                line,
                format!("'{name}' is a function; call it with parentheses"),
            ));
        }
        Err(Error::at(line, format!("unknown variable '{name}'")))
    }

    fn lookup_assign(&mut self, name: &str, line: usize) -> Result<TypeId, Error> {
        if let Some(ty) = self.lookup(name) {
            return Ok(ty);
        }
        if self.functions.contains_key(name) {
            return Err(Error::at(
                line,
                format!("cannot assign to '{name}'; it is a function"),
            ));
        }
        Err(Error::at(line, format!("unknown variable '{name}'")))
    }

    fn lookup(&self, name: &str) -> Option<TypeId> {
        for scope in self.scopes.iter().rev() {
            for var in scope.iter().rev() {
                if var.name == name {
                    return Some(var.ty);
                }
            }
        }
        None
    }

    fn defined_here(&self, name: &str) -> bool {
        self.scopes
            .last()
            .is_some_and(|scope| scope.iter().any(|var| var.name == name))
    }

    fn bind(&mut self, name: String, ty: TypeId) {
        self.scopes
            .last_mut()
            .expect("a scope is open")
            .push(Var { name, ty });
    }

    fn fresh_concrete(&mut self, ty: Type) -> TypeId {
        let id = self.infer.fresh();
        self.infer.force(id, ty);
        id
    }

    fn finish(&mut self) -> Result<TypeInfo, Error> {
        let add_sites = self.add_sites.clone();
        for (ty, line) in add_sites {
            match self.infer.concrete_of(ty) {
                Some(Type::Int) | Some(Type::Str) => {}
                Some(Type::Bool) => {
                    return Err(Error::at(
                        line,
                        "'+' requires an int or a string, found a bool",
                    ));
                }
                None => {
                    return Err(Error::at(
                        line,
                        "could not determine the type of '+'; both sides must be ints or strings",
                    ));
                }
            }
        }
        let mut fn_sigs = HashMap::new();
        let names = self.order.clone();
        for name in names {
            let (params, ret, sig_line, sig_name) = {
                let sig = self.functions.get(&name).expect("registered function");
                (sig.params.clone(), sig.ret, sig.line, sig.name.clone())
            };
            let mut param_types = Vec::with_capacity(params.len());
            for param in params {
                let Some(ty) = self.infer.concrete_of(param.ty) else {
                    return Err(Error::at(
                        param.line,
                        format!(
                            "could not determine the type of parameter '{}' in function '{sig_name}'. Use it in arithmetic, a comparison, or a condition",
                            param.name
                        ),
                    ));
                };
                param_types.push(ty);
            }
            let Some(ret_type) = self.infer.concrete_of(ret) else {
                return Err(Error::at(
                    sig_line,
                    format!("could not determine the return type of function '{sig_name}'"),
                ));
            };
            fn_sigs.insert(
                sig_name,
                FnSig {
                    params: param_types,
                    ret: ret_type,
                },
            );
        }
        let locals = self.locals.clone();
        for local in locals {
            if self.infer.concrete_of(local.ty).is_none() {
                return Err(Error::at(
                    local.line,
                    format!("could not determine the type of '{}'", local.name),
                ));
            }
        }
        let mut expr_types = HashMap::with_capacity(self.expr_types.len());
        let recorded = self.expr_types.clone();
        for (id, ty_id, line) in recorded {
            let Some(ty) = self.infer.concrete_of(ty_id) else {
                return Err(Error::at(
                    line,
                    "internal error: unresolved expression type",
                ));
            };
            expr_types.insert(id, ty);
        }
        Ok(TypeInfo {
            expr_types,
            fn_sigs,
        })
    }
}

fn returns_on_all_paths(statements: &[Stmt]) -> bool {
    statements.iter().any(statement_returns)
}

fn statement_returns(statement: &Stmt) -> bool {
    match &statement.kind {
        StmtKind::Return { .. } => true,
        StmtKind::If {
            then_body,
            else_body: Some(else_body),
            ..
        } => returns_on_all_paths(then_body) && returns_on_all_paths(else_body),
        _ => false,
    }
}

fn count_phrase(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

fn given_phrase(count: usize) -> String {
    if count == 1 {
        "1 was given".to_string()
    } else {
        format!("{count} were given")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::tokenize;
    use crate::parser::parse;

    fn check_src(source: &str) -> Result<TypeInfo, Error> {
        let tokens = tokenize(source).unwrap();
        let program = parse(&tokens).unwrap();
        check(&program)
    }

    #[test]
    fn rejects_mixed_arithmetic() {
        let err = check_src("print(1 + true);\n").unwrap_err();
        assert_eq!(
            err.to_string(),
            "line 1: the two sides of '+' have different types: the left is an int, the right is a bool"
        );
    }

    #[test]
    fn rejects_an_int_condition_and_a_bad_assignment() {
        let err = check_src("if 1 {\n  print(1);\n}\n").unwrap_err();
        assert_eq!(
            err.to_string(),
            "line 1: 'if' condition must be a bool, found an int"
        );

        let err = check_src("let flag = true;\nflag = 1;\n").unwrap_err();
        assert_eq!(
            err.to_string(),
            "line 2: cannot assign an int to 'flag', which is a bool"
        );
    }

    #[test]
    fn rejects_unknown_names_wrong_arity_and_missing_returns() {
        assert_eq!(
            check_src("print(n);\n").unwrap_err().to_string(),
            "line 1: unknown variable 'n'"
        );
        assert_eq!(
            check_src("fn f(n) {\n  return n + 1;\n}\nprint(f());\n")
                .unwrap_err()
                .to_string(),
            "line 4: function 'f' expects 1 argument, but 0 were given"
        );
        assert_eq!(
            check_src("fn f() {\n  print(1);\n}\n")
                .unwrap_err()
                .to_string(),
            "line 1: function 'f' can finish without returning a value"
        );
    }

    #[test]
    fn checks_boolean_and_or() {
        check_src(
            "\
fn both(a, b) {
  if a && b {
    return 1;
  }
  return 0;
}
fn either(a, b) {
  if a || b {
    return 1;
  }
  return 0;
}
print(both(true, false));
print(either(false, true));
",
        )
        .unwrap();

        let err = check_src("print(1 && true);\n").unwrap_err();
        assert_eq!(
            err.to_string(),
            "line 1: the left side of '&&' must be a bool, found an int"
        );

        let err = check_src("print(false && 1);\n").unwrap_err();
        assert_eq!(
            err.to_string(),
            "line 1: the right side of '&&' must be a bool, found an int"
        );

        let err = check_src("print(1 || false);\n").unwrap_err();
        assert_eq!(
            err.to_string(),
            "line 1: the left side of '||' must be a bool, found an int"
        );

        let err = check_src("print(true || 1);\n").unwrap_err();
        assert_eq!(
            err.to_string(),
            "line 1: the right side of '||' must be a bool, found an int"
        );

        let err = check_src("print((true && false) + 1);\n").unwrap_err();
        assert_eq!(
            err.to_string(),
            "line 1: the two sides of '+' have different types: the left is a bool, the right is an int"
        );
    }

    #[test]
    fn checks_strings() {
        check_src(
            r#"
print("kite");
let message = "kite";
print(message);
print("a" + "b");
print(("a" + "b") == "ab");
print("a" == "a");
print("a" != "b");
print((1 + 2) == 3);
"#,
        )
        .unwrap();

        check_src(
            r#"
fn join(a, b) {
  return a + b;
}
print(join("hello", "world"));
"#,
        )
        .unwrap();

        check_src(
            r#"
fn join(a, b) {
  return a + b;
}
print(join("a", "b") == "ab");
"#,
        )
        .unwrap();

        check_src(
            r#"
fn add(a, b) {
  return a + b;
}
print(add(1, 2));
"#,
        )
        .unwrap();

        check_src(
            r#"
fn add(a, b) {
  return a + b;
}
print(add(1, 2) == 3);
"#,
        )
        .unwrap();

        assert_eq!(
            check_src("print(\"a\" + 1);\n").unwrap_err().to_string(),
            "line 1: the two sides of '+' have different types: the left is a string, the right is an int"
        );
        assert_eq!(
            check_src("print(true + false);\n").unwrap_err().to_string(),
            "line 1: '+' requires an int or a string, found a bool"
        );
        assert_eq!(
            check_src("print(\"a\" - \"b\");\n")
                .unwrap_err()
                .to_string(),
            "line 1: the left side of '-' must be an int, found a string"
        );
        assert_eq!(
            check_src("print(\"a\" < \"b\");\n")
                .unwrap_err()
                .to_string(),
            "line 1: the left side of '<' must be an int, found a string"
        );
        assert_eq!(
            check_src("if \"x\" {\n  print(1);\n}\n")
                .unwrap_err()
                .to_string(),
            "line 1: 'if' condition must be a bool, found a string"
        );
        assert_eq!(
            check_src("print(\"a\" == 1);\n").unwrap_err().to_string(),
            "line 1: the two sides of '==' have different types: the left is a string, the right is an int"
        );
        assert_eq!(
            check_src("fn f(a, b) {\n  return a + b;\n}\nprint(f(true, false));\n")
                .unwrap_err()
                .to_string(),
            "line 2: '+' requires an int or a string, found a bool"
        );
        assert_eq!(
            check_src("fn f(a, b) {\n  return a + b;\n}\n")
                .unwrap_err()
                .to_string(),
            "line 2: could not determine the type of '+'; both sides must be ints or strings"
        );
    }

    #[test]
    fn accepts_recursion_and_mutual_recursion() {
        check_src(
            "\
fn fib(n) {
  if n < 2 {
    return n;
  } else {
    return fib(n - 1) + fib(n - 2);
  }
}
print(fib(10));
",
        )
        .unwrap();

        check_src(
            "\
fn even(n) {
  if n == 0 {
    return true;
  }
  return odd(n - 1);
}
fn odd(n) {
  if n == 0 {
    return false;
  }
  return even(n - 1);
}
print(even(4));
",
        )
        .unwrap();
    }

    #[test]
    fn records_inferred_expr_types_and_fn_sigs() {
        let source = r#"
fn add(a, b) {
  return a + b;
}
fn join(a, b) {
  return a + b;
}
let n = add(1, 2);
let s = join("hi", "!");
let ok = n == 3;
let same = s == "hi!";
print(ok);
print(same);
"#;
        let tokens = tokenize(source).unwrap();
        let program = parse(&tokens).unwrap();
        let info = check(&program).unwrap();

        assert_eq!(
            info.fn_sig("add"),
            Some(&FnSig {
                params: vec![Type::Int, Type::Int],
                ret: Type::Int,
            })
        );
        assert_eq!(
            info.fn_sig("join"),
            Some(&FnSig {
                params: vec![Type::Str, Type::Str],
                ret: Type::Str,
            })
        );

        let StmtKind::Let { value: n_val, .. } = &program.statements[0].kind else {
            panic!("expected let n");
        };
        assert_eq!(info.expr_type(n_val.id), Some(Type::Int));

        let StmtKind::Let { value: s_val, .. } = &program.statements[1].kind else {
            panic!("expected let s");
        };
        assert_eq!(info.expr_type(s_val.id), Some(Type::Str));

        let StmtKind::Let { value: ok_val, .. } = &program.statements[2].kind else {
            panic!("expected let ok");
        };
        assert_eq!(info.expr_type(ok_val.id), Some(Type::Bool));
        let ExprKind::Binary {
            op: BinaryOp::Eq,
            left,
            right,
        } = &ok_val.kind
        else {
            panic!("expected ==");
        };
        assert_eq!(info.expr_type(left.id), Some(Type::Int));
        assert_eq!(info.expr_type(right.id), Some(Type::Int));

        let StmtKind::Let {
            value: same_val, ..
        } = &program.statements[3].kind
        else {
            panic!("expected let same");
        };
        assert_eq!(info.expr_type(same_val.id), Some(Type::Bool));
        let ExprKind::Binary {
            op: BinaryOp::Eq,
            left,
            right,
        } = &same_val.kind
        else {
            panic!("expected ==");
        };
        assert_eq!(info.expr_type(left.id), Some(Type::Str));
        assert_eq!(info.expr_type(right.id), Some(Type::Str));
    }
}

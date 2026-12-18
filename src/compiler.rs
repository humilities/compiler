//! Compile a type-checked program to stack bytecode.
//!
//! Locals live in numbered slots in the call frame. Block scope is tracked
//! here only so a name can be reused after its block ends; the virtual machine
//! keeps one slot array sized to the high-water mark. A short-circuit
//! expression borrows one slot past the named locals for the bool it duplicates.
//! String literals are interned in the program constant pool; `PushStr` stores
//! an index, and `+`, `==`, `!=`, and `print` stay the same instructions.

use std::collections::HashMap;

use crate::ast::{BinaryOp, Expr, ExprKind, Function, Program, Stmt, StmtKind, UnaryOp};
use crate::bytecode::{CompiledFn, CompiledProgram, Instr, Op};
use crate::error::Error;

pub(crate) fn compile(program: &Program) -> Result<CompiledProgram, Error> {
    if program.functions.len() >= u16::MAX as usize {
        return Err(Error::plain("too many functions to compile"));
    }
    let mut functions = HashMap::new();
    for (index, function) in program.functions.iter().enumerate() {
        functions.insert(function.name.clone(), (index + 1) as u16);
    }
    let mut compiler = Compiler {
        functions,
        code: Vec::new(),
        locals: Vec::new(),
        scope_depth: 0,
        max_slots: 0,
        strings: Vec::new(),
    };
    let main = compiler.compile_main(&program.statements)?;
    let mut compiled = vec![main];
    for function in &program.functions {
        compiled.push(compiler.compile_function(function)?);
    }
    Ok(CompiledProgram {
        functions: compiled,
        strings: compiler.strings,
    })
}

struct Local {
    name: String,
    depth: i32,
    slot: u16,
}

struct Compiler {
    functions: HashMap<String, u16>,
    code: Vec<Instr>,
    locals: Vec<Local>,
    scope_depth: i32,
    max_slots: usize,
    /// Program-wide pool. `reset` does not clear it, so every function shares indices.
    strings: Vec<String>,
}

impl Compiler {
    fn compile_main(&mut self, statements: &[Stmt]) -> Result<CompiledFn, Error> {
        self.reset();
        for statement in statements {
            self.compile_stmt(statement)?;
        }
        let line = statements
            .last()
            .map(|statement| statement.line)
            .unwrap_or(1);
        self.emit(Op::Halt, line);
        Ok(self.take_function("<main>", 0))
    }

    fn compile_function(&mut self, function: &Function) -> Result<CompiledFn, Error> {
        self.reset();
        for param in &function.params {
            self.add_local(&param.name, param.line)?;
        }
        for statement in &function.body {
            self.compile_stmt(statement)?;
        }
        self.emit(Op::MissingReturn, function.line);
        Ok(self.take_function(&function.name, function.params.len()))
    }

    fn reset(&mut self) {
        self.code.clear();
        self.locals.clear();
        self.scope_depth = 0;
        self.max_slots = 0;
    }

    fn take_function(&mut self, name: &str, arity: usize) -> CompiledFn {
        CompiledFn {
            name: name.to_string(),
            arity,
            nslots: self.max_slots,
            code: std::mem::take(&mut self.code),
        }
    }

    fn compile_stmt(&mut self, statement: &Stmt) -> Result<(), Error> {
        match &statement.kind {
            StmtKind::Let { name, value } => {
                self.compile_expr(value)?;
                let slot = self.add_local(name, statement.line)?;
                self.emit(Op::SetLocal(slot), statement.line);
            }
            StmtKind::Assign { name, value } => {
                self.compile_expr(value)?;
                let slot = self.resolve(name, statement.line)?;
                self.emit(Op::SetLocal(slot), statement.line);
            }
            StmtKind::If {
                cond,
                then_body,
                else_body,
            } => self.compile_if(cond, then_body, else_body.as_deref())?,
            StmtKind::While { cond, body } => self.compile_while(cond, body)?,
            StmtKind::Return { value } => {
                self.compile_expr(value)?;
                self.emit(Op::Return, statement.line);
            }
            StmtKind::Print { value } => {
                self.compile_expr(value)?;
                self.emit(Op::Print, statement.line);
            }
            StmtKind::Expr(expr) => {
                self.compile_expr(expr)?;
                self.emit(Op::Pop, expr.line);
            }
        }
        Ok(())
    }

    fn compile_if(
        &mut self,
        cond: &Expr,
        then_body: &[Stmt],
        else_body: Option<&[Stmt]>,
    ) -> Result<(), Error> {
        self.compile_expr(cond)?;
        let else_jump = self.emit_jump(true, cond.line);
        self.compile_block(then_body)?;
        if let Some(else_body) = else_body {
            let end_jump = self.emit_jump(false, cond.line);
            self.patch_jump(else_jump)?;
            self.compile_block(else_body)?;
            self.patch_jump(end_jump)?;
        } else {
            self.patch_jump(else_jump)?;
        }
        Ok(())
    }

    fn compile_while(&mut self, cond: &Expr, body: &[Stmt]) -> Result<(), Error> {
        let start = self.code.len();
        self.compile_expr(cond)?;
        let exit_jump = self.emit_jump(true, cond.line);
        self.compile_block(body)?;
        self.emit_loop(start, cond.line)?;
        self.patch_jump(exit_jump)?;
        Ok(())
    }

    fn compile_block(&mut self, statements: &[Stmt]) -> Result<(), Error> {
        self.begin_scope();
        for statement in statements {
            self.compile_stmt(statement)?;
        }
        self.end_scope();
        Ok(())
    }

    fn compile_expr(&mut self, expr: &Expr) -> Result<(), Error> {
        match &expr.kind {
            ExprKind::Int(value) => self.emit(Op::PushInt(*value), expr.line),
            ExprKind::Bool(value) => self.emit(Op::PushBool(*value), expr.line),
            ExprKind::Str(value) => {
                let index = self.intern_string(value, expr.line)?;
                self.emit(Op::PushStr(index), expr.line);
            }
            ExprKind::Ident(name) => {
                let slot = self.resolve(name, expr.line)?;
                self.emit(Op::GetLocal(slot), expr.line);
            }
            ExprKind::Unary { op, expr: inner } => {
                self.compile_expr(inner)?;
                let opcode = match op {
                    UnaryOp::Neg => Op::Neg,
                    UnaryOp::Not => Op::Not,
                };
                self.emit(opcode, expr.line);
            }
            ExprKind::Binary { op, left, right } => match *op {
                BinaryOp::And => self.compile_and(left, right, expr.line)?,
                BinaryOp::Or => self.compile_or(left, right, expr.line)?,
                op => {
                    self.compile_expr(left)?;
                    self.compile_expr(right)?;
                    self.emit(binary_op(op), expr.line);
                }
            },
            ExprKind::Call { name, args } => {
                for arg in args {
                    self.compile_expr(arg)?;
                }
                let Some(index) = self.functions.get(name).copied() else {
                    return Err(Error::at(
                        expr.line,
                        format!("internal error: unknown function '{name}' during compilation"),
                    ));
                };
                self.emit(Op::Call(index), expr.line);
            }
        }
        Ok(())
    }

    fn add_local(&mut self, name: &str, line: usize) -> Result<u16, Error> {
        if self.locals.len() > u16::MAX as usize {
            return Err(Error::at(
                line,
                "this function has too many local variables",
            ));
        }
        let slot = self.locals.len() as u16;
        self.locals.push(Local {
            name: name.to_string(),
            depth: self.scope_depth,
            slot,
        });
        self.max_slots = self.max_slots.max(self.locals.len());
        Ok(slot)
    }

    fn resolve(&self, name: &str, line: usize) -> Result<u16, Error> {
        for local in self.locals.iter().rev() {
            if local.name == name {
                return Ok(local.slot);
            }
        }
        Err(Error::at(
            line,
            format!("internal error: unknown variable '{name}' during compilation"),
        ))
    }

    fn begin_scope(&mut self) {
        self.scope_depth += 1;
    }

    fn end_scope(&mut self) {
        self.scope_depth -= 1;
        while self
            .locals
            .last()
            .is_some_and(|local| local.depth > self.scope_depth)
        {
            self.locals.pop();
        }
    }

    fn emit(&mut self, op: Op, line: usize) {
        self.code.push(Instr { op, line });
    }

    fn emit_jump(&mut self, if_false: bool, line: usize) -> usize {
        let index = self.code.len();
        let op = if if_false {
            Op::JumpIfFalse(0)
        } else {
            Op::Jump(0)
        };
        self.emit(op, line);
        index
    }

    fn patch_jump(&mut self, index: usize) -> Result<(), Error> {
        let offset = self.code.len() as i64 - (index as i64 + 1);
        let offset = i32::try_from(offset)
            .map_err(|_| Error::plain("internal error: jump offset does not fit in 32 bits"))?;
        match &mut self.code[index].op {
            Op::Jump(slot) | Op::JumpIfFalse(slot) => *slot = offset,
            _ => {
                return Err(Error::plain(
                    "internal error: tried to patch a jump that is not a jump",
                ))
            }
        }
        Ok(())
    }

    fn emit_loop(&mut self, loop_start: usize, line: usize) -> Result<(), Error> {
        let offset = loop_start as i64 - (self.code.len() as i64 + 1);
        let offset = i32::try_from(offset)
            .map_err(|_| Error::plain("internal error: jump offset does not fit in 32 bits"))?;
        self.emit(Op::Jump(offset), line);
        Ok(())
    }

    /// `left && right`. `JumpIfFalse` pops, so the left bool is duplicated first.
    /// False jumps to the end and that copy is the result. True pops the other
    /// copy and the right side's bool is the result.
    fn compile_and(&mut self, left: &Expr, right: &Expr, line: usize) -> Result<(), Error> {
        self.compile_expr(left)?;
        self.duplicate(line)?;
        let end = self.emit_jump(true, line);
        self.emit(Op::Pop, line);
        self.compile_expr(right)?;
        self.patch_jump(end)?;
        Ok(())
    }

    /// `left || right`. True jumps to the end and that copy is the result.
    /// False pops the other copy and the right side's bool is the result.
    fn compile_or(&mut self, left: &Expr, right: &Expr, line: usize) -> Result<(), Error> {
        self.compile_expr(left)?;
        self.duplicate(line)?;
        let to_right = self.emit_jump(true, line);
        let end = self.emit_jump(false, line);
        self.patch_jump(to_right)?;
        self.emit(Op::Pop, line);
        self.compile_expr(right)?;
        self.patch_jump(end)?;
        Ok(())
    }

    /// Store the top value and push two copies. One feeds `JumpIfFalse`; the
    /// other stays when that value decides the expression. The slot sits just
    /// past the named locals and is dead when this expression finishes.
    fn duplicate(&mut self, line: usize) -> Result<(), Error> {
        if self.locals.len() > u16::MAX as usize {
            return Err(Error::at(
                line,
                "this function has too many local variables",
            ));
        }
        let slot = self.locals.len() as u16;
        self.max_slots = self.max_slots.max(self.locals.len() + 1);
        self.emit(Op::SetLocal(slot), line);
        self.emit(Op::GetLocal(slot), line);
        self.emit(Op::GetLocal(slot), line);
        Ok(())
    }

    fn intern_string(&mut self, value: &str, line: usize) -> Result<u16, Error> {
        if let Some(index) = self.strings.iter().position(|existing| existing == value) {
            return Ok(index as u16);
        }
        let Ok(index) = u16::try_from(self.strings.len()) else {
            return Err(Error::at(line, "too many string constants to compile"));
        };
        self.strings.push(value.to_string());
        Ok(index)
    }
}

fn binary_op(op: BinaryOp) -> Op {
    match op {
        BinaryOp::Add => Op::Add,
        BinaryOp::Sub => Op::Sub,
        BinaryOp::Mul => Op::Mul,
        BinaryOp::Div => Op::Div,
        BinaryOp::Eq => Op::Eq,
        BinaryOp::Ne => Op::Ne,
        BinaryOp::Lt => Op::Lt,
        BinaryOp::Le => Op::Le,
        BinaryOp::Gt => Op::Gt,
        BinaryOp::Ge => Op::Ge,
        BinaryOp::And | BinaryOp::Or => {
            unreachable!("&& and || are lowered to jumps")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emits_stack_bytecode_for_arithmetic_and_discarded_calls() {
        let program = crate::compile_source("print(1 + 2);\n").unwrap();
        let ops: Vec<Op> = program.functions[0]
            .code
            .iter()
            .map(|instr| instr.op)
            .collect();
        assert_eq!(
            ops,
            vec![Op::PushInt(1), Op::PushInt(2), Op::Add, Op::Print, Op::Halt]
        );

        let program = crate::compile_source("fn f() {\n  return 1;\n}\nf();\n").unwrap();
        assert!(program.functions[0]
            .code
            .iter()
            .any(|instr| instr.op == Op::Pop));
        assert!(program.functions[0]
            .code
            .iter()
            .any(|instr| instr.op == Op::Call(1)));
    }

    #[test]
    fn recursive_function_calls_itself() {
        let source = "\
fn fib(n) {
  if n < 2 {
    return n;
  }
  return fib(n - 1) + fib(n - 2);
}
";
        let program = crate::compile_source(source).unwrap();
        let fib = &program.functions[1];
        assert_eq!(fib.name, "fib");
        assert_eq!(fib.arity, 1);
        assert!(fib.code.iter().any(|instr| instr.op == Op::Call(1)));
        assert!(fib.code.iter().any(|instr| instr.op == Op::Return));
    }

    #[test]
    fn short_circuit_skips_the_side_that_does_not_decide() {
        let ops = main_ops("print(false && (1 / 0 == 0));\n");
        assert_eq!(
            ops,
            vec![
                Op::PushBool(false),
                Op::SetLocal(0),
                Op::GetLocal(0),
                Op::GetLocal(0),
                Op::JumpIfFalse(6),
                Op::Pop,
                Op::PushInt(1),
                Op::PushInt(0),
                Op::Div,
                Op::PushInt(0),
                Op::Eq,
                Op::Print,
                Op::Halt,
            ]
        );
        let div_at = ops.iter().position(|op| *op == Op::Div).unwrap();
        let Op::JumpIfFalse(offset) = ops[4] else {
            panic!("expected the false jump");
        };
        assert!(4 + 1 + offset as usize > div_at);

        let source = "fn boom() {\n  return 1 / 0 == 0;\n}\nprint(true || boom());\n";
        let ops = main_ops(source);
        assert_eq!(
            ops,
            vec![
                Op::PushBool(true),
                Op::SetLocal(0),
                Op::GetLocal(0),
                Op::GetLocal(0),
                Op::JumpIfFalse(1),
                Op::Jump(2),
                Op::Pop,
                Op::Call(1),
                Op::Print,
                Op::Halt,
            ]
        );
        let call_at = ops.iter().position(|op| matches!(op, Op::Call(_))).unwrap();
        let Op::Jump(offset) = ops[5] else {
            panic!("expected the true jump");
        };
        assert!(5 + 1 + offset as usize > call_at);

        assert_eq!(
            crate::run("print(false && (1 / 0 == 0));\n").unwrap(),
            vec!["false"]
        );
        assert_eq!(crate::run(source).unwrap(), vec!["true"]);
        assert_eq!(
            crate::run("print(true && (1 / 0 == 0));\n")
                .unwrap_err()
                .to_string(),
            "line 1: division by zero"
        );
        assert_eq!(
            crate::run("fn boom() {\n  return 1 / 0 == 0;\n}\nprint(false || boom());\n")
                .unwrap_err()
                .to_string(),
            "line 2: division by zero"
        );
        assert_eq!(
            crate::run(
                "\
let go = false;
print(go && (1 / 0 == 0));
print(go);
print(true || false && (1 / 0 == 0));
"
            )
            .unwrap(),
            vec!["false", "false", "true"]
        );
    }

    fn main_ops(source: &str) -> Vec<Op> {
        let program = crate::compile_source(source).unwrap();
        program.functions[0]
            .code
            .iter()
            .map(|instr| instr.op)
            .collect()
    }

    #[test]
    fn string_literals_are_pooled_and_compared_with_the_existing_ops() {
        let program = crate::compile_source("print(\"hi\");\n").unwrap();
        assert_eq!(program.strings, vec!["hi".to_string()]);
        assert_eq!(
            main_ops("print(\"hi\");\n"),
            vec![Op::PushStr(0), Op::Print, Op::Halt]
        );

        let program = crate::compile_source(
            "print(\"a\" + \"b\");\nprint(\"a\" == \"b\");\nprint(\"a\" != \"b\");\n",
        )
        .unwrap();
        assert_eq!(program.strings, vec!["a".to_string(), "b".to_string()]);
        assert_eq!(
            ops_of(&program.functions[0]),
            vec![
                Op::PushStr(0),
                Op::PushStr(1),
                Op::Add,
                Op::Print,
                Op::PushStr(0),
                Op::PushStr(1),
                Op::Eq,
                Op::Print,
                Op::PushStr(0),
                Op::PushStr(1),
                Op::Ne,
                Op::Print,
                Op::Halt,
            ]
        );

        let program = crate::compile_source(
            "fn f() {\n  return \"hi\";\n}\nprint(\"hi\");\nprint(\"yo\");\n",
        )
        .unwrap();
        assert_eq!(program.strings, vec!["hi".to_string(), "yo".to_string()]);
        assert_eq!(
            ops_of(&program.functions[0]),
            vec![
                Op::PushStr(0),
                Op::Print,
                Op::PushStr(1),
                Op::Print,
                Op::Halt,
            ]
        );
        assert_eq!(
            ops_of(&program.functions[1]),
            vec![Op::PushStr(0), Op::Return, Op::MissingReturn]
        );
    }

    #[test]
    fn string_pool_rejects_an_index_that_does_not_fit_in_u16() {
        let mut compiler = Compiler {
            functions: HashMap::new(),
            code: Vec::new(),
            locals: Vec::new(),
            scope_depth: 0,
            max_slots: 0,
            strings: vec!["kept".to_string()],
        };
        compiler
            .strings
            .resize(u16::MAX as usize + 1, "pad".to_string());
        assert_eq!(compiler.intern_string("kept", 1).unwrap(), 0);
        let err = compiler.intern_string("more", 9).unwrap_err();
        assert_eq!(
            err.to_string(),
            "line 9: too many string constants to compile"
        );
    }

    fn ops_of(function: &CompiledFn) -> Vec<Op> {
        function.code.iter().map(|instr| instr.op).collect()
    }

    #[test]
    fn type_errors_are_reported_before_code_generation() {
        let err = crate::compile_source("print(1 + true);\n").unwrap_err();
        assert_eq!(
            err.to_string(),
            "line 1: the two sides of '+' have different types: the left is an int, the right is a bool"
        );
    }
}

//! Experimental x86_64 Linux native assembly backend (Milestone 1).
//!
//! Emits GNU assembler Intel-syntax code (`kite_main`) using a simple
//! stack-machine lowering scheme: every expression leaves its 64-bit result in
//! `rax`, binary expressions save the left operand with `push rax`, and local
//! variables live at negative offsets from `rbp` (`[rbp - (slot + 1) * 8]`).
//!
//! Milestone 1 covers top-level straight-line code with `i64` integers, `bool`,
//! `let`, assignment, arithmetic/unary/comparison operators, `print`, and
//! runtime checks for division by zero and integer overflow. Control flow,
//! functions, and strings are rejected with messages naming their milestone.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::ast::{BinaryOp, Expr, ExprKind, Program, Stmt, StmtKind, UnaryOp};
use crate::error::Error;
use crate::typeck::{Type, TypeInfo};

const RUNTIME_C: &str = include_str!("../runtime/kite_rt.c");

static NEXT_TEMP_ID: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ErrorStubKind {
    DivZero,
    Overflow,
}

impl ErrorStubKind {
    fn label_prefix(self) -> &'static str {
        match self {
            ErrorStubKind::DivZero => ".Lerr_div0",
            ErrorStubKind::Overflow => ".Lerr_ovf",
        }
    }

    fn runtime_fn(self) -> &'static str {
        match self {
            ErrorStubKind::DivZero => "kite_err_div_zero",
            ErrorStubKind::Overflow => "kite_err_overflow",
        }
    }
}

struct Local {
    name: String,
    depth: usize,
    slot: usize,
}

struct Codegen<'a> {
    types: &'a TypeInfo,
    body: String,
    locals: Vec<Local>,
    scope_depth: usize,
    max_slots: usize,
    /// Number of temporary 8-byte values currently pushed on the hardware stack.
    stack_depth: usize,
    next_label: usize,
    stubs: HashMap<(ErrorStubKind, usize), String>,
    stub_order: Vec<(ErrorStubKind, usize, String)>,
}

pub(crate) fn emit_program(program: &Program, types: &TypeInfo) -> Result<String, Error> {
    if let Some(func) = program.functions.first() {
        return Err(Error::at(
            func.line,
            "x86_64 backend does not support functions yet (planned for M3)",
        ));
    }

    let mut codegen = Codegen {
        types,
        body: String::new(),
        locals: Vec::new(),
        scope_depth: 0,
        max_slots: 0,
        stack_depth: 0,
        next_label: 0,
        stubs: HashMap::new(),
        stub_order: Vec::new(),
    };

    for stmt in &program.statements {
        codegen.emit_stmt(stmt)?;
    }

    let frame_bytes = (codegen.max_slots * 8).div_ceil(16) * 16;
    let mut asm = String::new();
    writeln!(asm, ".intel_syntax noprefix").unwrap();
    writeln!(asm, ".text").unwrap();
    writeln!(asm, ".globl kite_main").unwrap();
    writeln!(asm, "kite_main:").unwrap();
    writeln!(asm, "    push rbp").unwrap();
    writeln!(asm, "    mov rbp, rsp").unwrap();
    if frame_bytes > 0 {
        writeln!(asm, "    sub rsp, {frame_bytes}").unwrap();
    }
    asm.push_str(&codegen.body);
    writeln!(asm, "    leave").unwrap();
    writeln!(asm, "    ret").unwrap();

    for (kind, line, label) in &codegen.stub_order {
        writeln!(asm, "{label}:").unwrap();
        // Align `rsp` to 16 bytes before calling into libc (`fprintf`/`exit`),
        // since errors can trigger while temporary operands are pushed.
        writeln!(asm, "    and rsp, -16").unwrap();
        writeln!(asm, "    mov rdi, {line}").unwrap();
        writeln!(asm, "    call {}", kind.runtime_fn()).unwrap();
    }

    writeln!(asm, ".section .note.GNU-stack,\"\",@progbits").unwrap();
    Ok(asm)
}

impl Codegen<'_> {
    fn emit_stmt(&mut self, stmt: &Stmt) -> Result<(), Error> {
        match &stmt.kind {
            StmtKind::Let { name, value } => {
                self.emit_expr(value)?;
                let slot = self.add_local(name);
                let offset = slot_offset(slot);
                writeln!(self.body, "    mov qword ptr [rbp - {offset}], rax").unwrap();
            }
            StmtKind::Assign { name, value } => {
                self.emit_expr(value)?;
                let slot = self.resolve_local(name, stmt.line)?;
                let offset = slot_offset(slot);
                writeln!(self.body, "    mov qword ptr [rbp - {offset}], rax").unwrap();
            }
            StmtKind::Print { value } => {
                let ty = self.expr_type(value)?;
                let callee = match ty {
                    Type::Int => "kite_print_int",
                    Type::Bool => "kite_print_bool",
                    Type::Str => {
                        return Err(Error::at(
                            value.line,
                            "x86_64 backend does not support strings yet (planned for M4)",
                        ));
                    }
                };
                self.emit_expr(value)?;
                writeln!(self.body, "    mov rdi, rax").unwrap();
                self.emit_call_aligned(callee);
            }
            StmtKind::Expr(expr) => {
                self.emit_expr(expr)?;
            }
            StmtKind::If { .. } => {
                return Err(Error::at(
                    stmt.line,
                    "x86_64 backend does not support 'if' yet (planned for M2)",
                ));
            }
            StmtKind::While { .. } => {
                return Err(Error::at(
                    stmt.line,
                    "x86_64 backend does not support 'while' yet (planned for M2)",
                ));
            }
            StmtKind::Return { .. } => {
                return Err(Error::at(
                    stmt.line,
                    "x86_64 backend does not support 'return' yet (planned for M3)",
                ));
            }
        }
        Ok(())
    }

    fn emit_expr(&mut self, expr: &Expr) -> Result<(), Error> {
        match &expr.kind {
            ExprKind::Int(value) => {
                if i32::try_from(*value).is_ok() {
                    writeln!(self.body, "    mov rax, {value}").unwrap();
                } else {
                    writeln!(self.body, "    movabs rax, {value}").unwrap();
                }
            }
            ExprKind::Bool(value) => {
                let imm = i32::from(*value);
                writeln!(self.body, "    mov rax, {imm}").unwrap();
            }
            ExprKind::Ident(name) => {
                let slot = self.resolve_local(name, expr.line)?;
                let offset = slot_offset(slot);
                writeln!(self.body, "    mov rax, qword ptr [rbp - {offset}]").unwrap();
            }
            ExprKind::Unary { op, expr: inner } => {
                self.emit_expr(inner)?;
                match op {
                    UnaryOp::Neg => {
                        let ovf = self.error_stub(ErrorStubKind::Overflow, expr.line);
                        writeln!(self.body, "    neg rax").unwrap();
                        writeln!(self.body, "    jo {ovf}").unwrap();
                    }
                    UnaryOp::Not => {
                        writeln!(self.body, "    xor rax, 1").unwrap();
                    }
                }
            }
            ExprKind::Binary { op, left, right } => {
                self.emit_binary(*op, left, right, expr.line)?;
            }
            ExprKind::Str(_) => {
                return Err(Error::at(
                    expr.line,
                    "x86_64 backend does not support strings yet (planned for M4)",
                ));
            }
            ExprKind::Call { .. } => {
                return Err(Error::at(
                    expr.line,
                    "x86_64 backend does not support function calls yet (planned for M3)",
                ));
            }
        }
        Ok(())
    }

    fn emit_binary(
        &mut self,
        op: BinaryOp,
        left: &Expr,
        right: &Expr,
        line: usize,
    ) -> Result<(), Error> {
        match op {
            BinaryOp::And | BinaryOp::Or => {
                return Err(Error::at(
                    line,
                    "x86_64 backend does not support logical '&&'/'||' yet (planned for M2)",
                ));
            }
            BinaryOp::Add if self.expr_type(left)? == Type::Str => {
                return Err(Error::at(
                    line,
                    "x86_64 backend does not support strings yet (planned for M4)",
                ));
            }
            BinaryOp::Eq | BinaryOp::Ne if self.expr_type(left)? == Type::Str => {
                return Err(Error::at(
                    line,
                    "x86_64 backend does not support strings yet (planned for M4)",
                ));
            }
            _ => {}
        }

        self.emit_expr(left)?;
        writeln!(self.body, "    push rax").unwrap();
        self.stack_depth += 1;

        self.emit_expr(right)?;
        writeln!(self.body, "    mov rcx, rax").unwrap();
        writeln!(self.body, "    pop rax").unwrap();
        self.stack_depth -= 1;

        match op {
            BinaryOp::Add => {
                let ovf = self.error_stub(ErrorStubKind::Overflow, line);
                writeln!(self.body, "    add rax, rcx").unwrap();
                writeln!(self.body, "    jo {ovf}").unwrap();
            }
            BinaryOp::Sub => {
                let ovf = self.error_stub(ErrorStubKind::Overflow, line);
                writeln!(self.body, "    sub rax, rcx").unwrap();
                writeln!(self.body, "    jo {ovf}").unwrap();
            }
            BinaryOp::Mul => {
                let ovf = self.error_stub(ErrorStubKind::Overflow, line);
                writeln!(self.body, "    imul rax, rcx").unwrap();
                writeln!(self.body, "    jo {ovf}").unwrap();
            }
            BinaryOp::Div => {
                let div0 = self.error_stub(ErrorStubKind::DivZero, line);
                let ovf = self.error_stub(ErrorStubKind::Overflow, line);
                let ok = self.fresh_label("div_ok");
                writeln!(self.body, "    test rcx, rcx").unwrap();
                writeln!(self.body, "    je {div0}").unwrap();
                // Avoid hardware SIGFPE for i64::MIN / -1 and match VM overflow error.
                writeln!(self.body, "    cmp rcx, -1").unwrap();
                writeln!(self.body, "    jne {ok}").unwrap();
                writeln!(self.body, "    movabs rdx, -9223372036854775808").unwrap();
                writeln!(self.body, "    cmp rax, rdx").unwrap();
                writeln!(self.body, "    je {ovf}").unwrap();
                writeln!(self.body, "{ok}:").unwrap();
                writeln!(self.body, "    cqo").unwrap();
                writeln!(self.body, "    idiv rcx").unwrap();
            }
            BinaryOp::Eq
            | BinaryOp::Ne
            | BinaryOp::Lt
            | BinaryOp::Le
            | BinaryOp::Gt
            | BinaryOp::Ge => {
                let setcc = match op {
                    BinaryOp::Eq => "sete",
                    BinaryOp::Ne => "setne",
                    BinaryOp::Lt => "setl",
                    BinaryOp::Le => "setle",
                    BinaryOp::Gt => "setg",
                    BinaryOp::Ge => "setge",
                    _ => unreachable!(),
                };
                writeln!(self.body, "    cmp rax, rcx").unwrap();
                writeln!(self.body, "    {setcc} al").unwrap();
                writeln!(self.body, "    movzx rax, al").unwrap();
            }
            BinaryOp::And | BinaryOp::Or => unreachable!(),
        }
        Ok(())
    }

    fn emit_call_aligned(&mut self, symbol: &str) {
        if self.stack_depth % 2 == 1 {
            writeln!(self.body, "    sub rsp, 8").unwrap();
            writeln!(self.body, "    call {symbol}").unwrap();
            writeln!(self.body, "    add rsp, 8").unwrap();
        } else {
            writeln!(self.body, "    call {symbol}").unwrap();
        }
    }

    fn add_local(&mut self, name: &str) -> usize {
        let slot = self.locals.len();
        self.locals.push(Local {
            name: name.to_string(),
            depth: self.scope_depth,
            slot,
        });
        self.max_slots = self.max_slots.max(self.locals.len());
        slot
    }

    fn resolve_local(&self, name: &str, line: usize) -> Result<usize, Error> {
        for local in self.locals.iter().rev() {
            if local.depth <= self.scope_depth && local.name == name {
                return Ok(local.slot);
            }
        }
        Err(Error::at(
            line,
            format!("internal error: unknown variable '{name}' during x86_64 code generation"),
        ))
    }

    fn expr_type(&self, expr: &Expr) -> Result<Type, Error> {
        self.types.expr_type(expr.id).ok_or_else(|| {
            Error::at(
                expr.line,
                "internal error: missing inferred type during x86_64 code generation",
            )
        })
    }

    fn fresh_label(&mut self, prefix: &str) -> String {
        let id = self.next_label;
        self.next_label += 1;
        format!(".L{prefix}_{id}")
    }

    fn error_stub(&mut self, kind: ErrorStubKind, line: usize) -> String {
        let key = (kind, line);
        if let Some(label) = self.stubs.get(&key) {
            return label.clone();
        }
        let label = format!("{}_{}", kind.label_prefix(), line);
        self.stubs.insert(key, label.clone());
        self.stub_order.push((kind, line, label.clone()));
        label
    }
}

fn slot_offset(slot: usize) -> usize {
    (slot + 1) * 8
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn create() -> Result<Self, Error> {
        let pid = std::process::id();
        let seq = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("kite-build-{pid}-{seq}"));
        fs::create_dir(&path)
            .map_err(|err| Error::plain(format!("could not create temp directory: {err}")))?;
        Ok(Self { path })
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

pub(crate) fn build_executable(asm: &str, output: &Path) -> Result<(), Error> {
    if !cfg!(all(target_arch = "x86_64", target_os = "linux")) {
        return Err(Error::plain(
            "native x86_64 build is only supported on x86_64 Linux",
        ));
    }

    let tmp = TempDir::create()?;
    let asm_path = tmp.path.join("program.s");
    let rt_path = tmp.path.join("kite_rt.c");

    fs::write(&asm_path, asm)
        .map_err(|err| Error::plain(format!("could not write temporary assembly: {err}")))?;
    fs::write(&rt_path, RUNTIME_C)
        .map_err(|err| Error::plain(format!("could not write temporary runtime: {err}")))?;

    let status = Command::new("cc")
        .arg(&asm_path)
        .arg(&rt_path)
        .arg("-o")
        .arg(output)
        .output()
        .map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                Error::plain("could not find 'cc' to assemble and link native output")
            } else {
                Error::plain(format!("could not run 'cc': {err}"))
            }
        })?;

    if !status.status.success() {
        let stderr = String::from_utf8_lossy(&status.stderr);
        return Err(Error::plain(format!("native build failed:\n{stderr}")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn emit(source: &str) -> Result<String, Error> {
        crate::compile_to_x86_64_asm(source)
    }

    #[test]
    fn emits_intel_syntax_header_and_runtime_calls() {
        let asm = emit("let x = 2 + 3 * 4;\nprint(x);\nprint(x > 10);\n").unwrap();
        assert!(asm.contains(".intel_syntax noprefix"));
        assert!(asm.contains(".globl kite_main"));
        assert!(asm.contains("kite_main:"));
        assert!(asm.contains("call kite_print_int"));
        assert!(asm.contains("call kite_print_bool"));
        assert!(asm.contains("call kite_err_overflow"));
        assert!(asm.contains(".section .note.GNU-stack,\"\",@progbits"));
    }

    #[test]
    fn rejects_unsupported_m1_features_with_milestone_hints() {
        assert_eq!(
            emit("fn f() { return 1; }\nprint(f());\n")
                .unwrap_err()
                .to_string(),
            "line 1: x86_64 backend does not support functions yet (planned for M3)"
        );
        assert_eq!(
            emit("if true { print(1); }\n").unwrap_err().to_string(),
            "line 1: x86_64 backend does not support 'if' yet (planned for M2)"
        );
        assert_eq!(
            emit("while false { print(1); }\n").unwrap_err().to_string(),
            "line 1: x86_64 backend does not support 'while' yet (planned for M2)"
        );
        assert_eq!(
            emit("print(true && false);\n").unwrap_err().to_string(),
            "line 1: x86_64 backend does not support logical '&&'/'||' yet (planned for M2)"
        );
        assert_eq!(
            emit("print(\"hi\");\n").unwrap_err().to_string(),
            "line 1: x86_64 backend does not support strings yet (planned for M4)"
        );
    }

    #[cfg(all(target_arch = "x86_64", target_os = "linux"))]
    mod native {
        use super::*;

        fn run_native(source: &str) -> std::process::Output {
            let pid = std::process::id();
            let seq = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
            let out_path = std::env::temp_dir().join(format!("kite-native-test-{pid}-{seq}"));
            crate::build_x86_64(source, &out_path)
                .unwrap_or_else(|err| panic!("build failed: {err}"));
            let output = Command::new(&out_path)
                .output()
                .unwrap_or_else(|err| panic!("run failed: {err}"));
            let _ = fs::remove_file(&out_path);
            output
        }

        fn assert_matches_vm(source: &str) {
            let vm_out = crate::run(source);
            let native = run_native(source);
            match vm_out {
                Ok(lines) => {
                    assert!(
                        native.status.success(),
                        "native stderr: {}",
                        String::from_utf8_lossy(&native.stderr)
                    );
                    let expected = if lines.is_empty() {
                        String::new()
                    } else {
                        format!("{}\n", lines.join("\n"))
                    };
                    assert_eq!(String::from_utf8(native.stdout).unwrap(), expected);
                    assert!(native.stderr.is_empty());
                }
                Err(err) => {
                    assert!(!native.status.success());
                    assert_eq!(
                        String::from_utf8(native.stderr).unwrap(),
                        format!("{err}\n")
                    );
                }
            }
        }

        #[test]
        fn native_matches_vm_for_arith_example_and_m1_features() {
            let arith = include_str!("../examples/arith.kite");
            assert_matches_vm(arith);
            assert_matches_vm(
                "\
let a = 1 + 2 * 3;
let b = (1 + 2) * 3;
let big = 5000000000;
a = a - 10;
print(a);
print(b);
print(-5 / 2);
print(big + 1);
print(!false);
print(!true == false);
print(1 == 1);
print(1 != 2);
print(1 < 2);
print(2 <= 2);
print(3 > 1);
print(3 >= 4);
print(true == false);
print(true != false);
1 + 2;
",
            );
        }

        #[test]
        fn native_matches_vm_for_runtime_errors_and_stack_alignment() {
            assert_matches_vm("print(1 / 0);\n");
            // Left operand `1` is pushed onto the stack when `1 / 0` triggers the stub.
            assert_matches_vm("print(1 + (1 / 0));\n");
            assert_matches_vm("print(9223372036854775807 + 1);\n");
            assert_matches_vm("let min = -9223372036854775807 - 1;\nprint(min - 1);\n");
            assert_matches_vm("print(9223372036854775807 * 2);\n");
            assert_matches_vm("let min = -9223372036854775807 - 1;\nprint(-min);\n");
            assert_matches_vm("let min = -9223372036854775807 - 1;\nprint(min / -1);\n");
        }
    }
}

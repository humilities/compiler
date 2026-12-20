//! kite is a small language with a stack-bytecode compiler and virtual machine,
//! plus an experimental x86_64 Linux native assembly backend.

use std::path::Path;

mod ast;
mod bytecode;
mod compiler;
mod error;
mod lexer;
mod parser;
mod token;
mod typeck;
mod vm;
mod x86_64;

pub use error::Error;

/// Compile and run kite source on the stack virtual machine.
/// Each `print` becomes one string, without a newline.
pub fn run(source: &str) -> Result<Vec<String>, Error> {
    let program = compile_source(source)?;
    vm::execute(&program)
}

/// Compile kite source to Intel-syntax x86_64 GNU assembly.
pub fn compile_to_x86_64_asm(source: &str) -> Result<String, Error> {
    let tokens = lexer::tokenize(source)?;
    let program = parser::parse(&tokens)?;
    let types = typeck::check(&program)?;
    x86_64::emit_program(&program, &types)
}

/// Compile kite source and link a native x86_64 Linux executable via `cc`.
pub fn build_x86_64(source: &str, output: &Path) -> Result<(), Error> {
    let asm = compile_to_x86_64_asm(source)?;
    x86_64::build_executable(&asm, output)
}

pub(crate) fn compile_source(source: &str) -> Result<bytecode::CompiledProgram, Error> {
    let tokens = lexer::tokenize(source)?;
    let program = parser::parse(&tokens)?;
    let _ = typeck::check(&program)?;
    compiler::compile(&program)
}

//! kite is a small language with a stack-bytecode compiler and virtual machine.

mod ast;
mod bytecode;
mod compiler;
mod error;
mod lexer;
mod parser;
mod token;
mod typeck;
mod vm;

pub use error::Error;

/// Compile and run kite source. Each `print` becomes one string, without a newline.
pub fn run(source: &str) -> Result<Vec<String>, Error> {
    let program = compile_source(source)?;
    vm::execute(&program)
}

pub(crate) fn compile_source(source: &str) -> Result<bytecode::CompiledProgram, Error> {
    let tokens = lexer::tokenize(source)?;
    let program = parser::parse(&tokens)?;
    typeck::check(&program)?;
    compiler::compile(&program)
}

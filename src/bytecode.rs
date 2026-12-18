//! Stack-machine instructions. Jumps store a relative offset from the next instruction.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    PushInt(i64),
    PushBool(bool),
    Add,
    Sub,
    Mul,
    Div,
    Neg,
    Not,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Pop,
    Print,
    /// Add this offset to the instruction pointer after it has moved past this instruction.
    Jump(i32),
    JumpIfFalse(i32),
    GetLocal(u16),
    SetLocal(u16),
    /// Call the function at this index. Arguments are already on the stack, left to right.
    Call(u16),
    Return,
    /// Stop the program. Only the top-level chunk uses this.
    Halt,
    /// Backstop for a function that reaches its end without `return`.
    MissingReturn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Instr {
    pub op: Op,
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledFn {
    pub name: String,
    pub arity: usize,
    pub nslots: usize,
    pub code: Vec<Instr>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledProgram {
    /// Index 0 is the synthetic top-level function. User functions follow in source order.
    pub functions: Vec<CompiledFn>,
}

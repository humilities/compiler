//! Stack virtual machine. Calls use an explicit frame stack, so kite recursion
//! does not consume Rust's call stack. Frames are capped at [`MAX_FRAMES`].

use crate::bytecode::{CompiledProgram, Instr, Op};
use crate::error::Error;

const MAX_FRAMES: usize = 1024;

#[derive(Clone)]
enum Value {
    Int(i64),
    Bool(bool),
    Str(String),
}

struct Frame {
    func: usize,
    ip: usize,
    slots: Vec<Value>,
}

struct Machine<'a> {
    program: &'a CompiledProgram,
    frames: Vec<Frame>,
    stack: Vec<Value>,
    output: Vec<String>,
}

pub(crate) fn execute(program: &CompiledProgram) -> Result<Vec<String>, Error> {
    if program.functions.is_empty() {
        return Ok(Vec::new());
    }
    let mut machine = Machine {
        program,
        frames: vec![Frame {
            func: 0,
            ip: 0,
            slots: vec![Value::Int(0); program.functions[0].nslots],
        }],
        stack: Vec::new(),
        output: Vec::new(),
    };
    machine.run()?;
    Ok(machine.output)
}

impl Machine<'_> {
    fn run(&mut self) -> Result<(), Error> {
        loop {
            if self.frames.is_empty() {
                return Ok(());
            }
            let frame_index = self.frames.len() - 1;
            let func_index = self.frames[frame_index].func;
            let ip = self.frames[frame_index].ip;
            let function = &self.program.functions[func_index];
            if ip >= function.code.len() {
                return Err(Error::plain(format!(
                    "internal error: ran off the end of function '{}'",
                    function.name
                )));
            }
            let instr = function.code[ip];
            self.frames[frame_index].ip = ip + 1;
            self.step(instr)?;
        }
    }

    fn step(&mut self, instr: Instr) -> Result<(), Error> {
        let line = instr.line;
        match instr.op {
            Op::PushInt(value) => self.stack.push(Value::Int(value)),
            Op::PushBool(value) => self.stack.push(Value::Bool(value)),
            Op::PushStr(index) => {
                let value = self
                    .program
                    .strings
                    .get(index as usize)
                    .cloned()
                    .ok_or_else(|| {
                        Error::at(line, "internal error: string pool index is out of range")
                    })?;
                self.stack.push(Value::Str(value));
            }
            Op::Add => self.add(line)?,
            Op::Sub | Op::Mul | Op::Div => self.arith(instr.op, line)?,
            Op::Neg => {
                let value = self.pop_int(line)?;
                let value = value
                    .checked_neg()
                    .ok_or_else(|| Error::at(line, "integer overflow"))?;
                self.stack.push(Value::Int(value));
            }
            Op::Not => {
                let value = self.pop_bool(line)?;
                self.stack.push(Value::Bool(!value));
            }
            Op::Eq => self.compare_equal(line, false)?,
            Op::Ne => self.compare_equal(line, true)?,
            Op::Lt | Op::Le | Op::Gt | Op::Ge => self.compare_order(instr.op, line)?,
            Op::Pop => {
                self.pop(line)?;
            }
            Op::Print => {
                let value = self.pop(line)?;
                self.output.push(format_value(value));
            }
            Op::Jump(offset) => self.jump(offset),
            Op::JumpIfFalse(offset) => {
                let value = self.pop_bool(line)?;
                if !value {
                    self.jump(offset);
                }
            }
            Op::GetLocal(slot) => {
                let value = self.read_local(slot, line)?;
                self.stack.push(value);
            }
            Op::SetLocal(slot) => {
                let value = self.pop(line)?;
                self.write_local(slot, value, line)?;
            }
            Op::Call(index) => self.call(index, line)?,
            Op::Return => {
                let value = self.pop(line)?;
                self.frames.pop();
                if self.frames.is_empty() {
                    return Err(Error::at(line, "internal error: return from the top level"));
                }
                self.stack.push(value);
            }
            Op::Halt => {
                if !self.stack.is_empty() {
                    return Err(Error::plain(
                        "internal error: stack was not empty when the program ended",
                    ));
                }
                self.frames.clear();
            }
            Op::MissingReturn => {
                let name = self.current_name();
                return Err(Error::at(
                    line,
                    format!("function '{name}' ended without returning a value"),
                ));
            }
        }
        Ok(())
    }

    fn add(&mut self, line: usize) -> Result<(), Error> {
        let right = self.pop(line)?;
        let left = self.pop(line)?;
        let value = match (left, right) {
            (Value::Int(left), Value::Int(right)) => {
                let value = left
                    .checked_add(right)
                    .ok_or_else(|| Error::at(line, "integer overflow"))?;
                Value::Int(value)
            }
            (Value::Str(left), Value::Str(right)) => Value::Str(left + &right),
            _ => {
                return Err(Error::at(
                    line,
                    "internal error: added values that are not both ints or both strings",
                ))
            }
        };
        self.stack.push(value);
        Ok(())
    }

    fn arith(&mut self, op: Op, line: usize) -> Result<(), Error> {
        let right = self.pop_int(line)?;
        let left = self.pop_int(line)?;
        if matches!(op, Op::Div) && right == 0 {
            return Err(Error::at(line, "division by zero"));
        }
        let value = match op {
            Op::Sub => left.checked_sub(right),
            Op::Mul => left.checked_mul(right),
            Op::Div => left.checked_div(right),
            _ => {
                return Err(Error::at(
                    line,
                    "internal error: not an arithmetic instruction",
                ))
            }
        };
        let value = value.ok_or_else(|| Error::at(line, "integer overflow"))?;
        self.stack.push(Value::Int(value));
        Ok(())
    }

    fn compare_equal(&mut self, line: usize, negate: bool) -> Result<(), Error> {
        let right = self.pop(line)?;
        let left = self.pop(line)?;
        let equal = match (left, right) {
            (Value::Int(left), Value::Int(right)) => left == right,
            (Value::Bool(left), Value::Bool(right)) => left == right,
            (Value::Str(left), Value::Str(right)) => left == right,
            _ => {
                return Err(Error::at(
                    line,
                    "internal error: compared values of different types",
                ))
            }
        };
        self.stack
            .push(Value::Bool(if negate { !equal } else { equal }));
        Ok(())
    }

    fn compare_order(&mut self, op: Op, line: usize) -> Result<(), Error> {
        let right = self.pop_int(line)?;
        let left = self.pop_int(line)?;
        let value = match op {
            Op::Lt => left < right,
            Op::Le => left <= right,
            Op::Gt => left > right,
            Op::Ge => left >= right,
            _ => {
                return Err(Error::at(
                    line,
                    "internal error: not a comparison instruction",
                ))
            }
        };
        self.stack.push(Value::Bool(value));
        Ok(())
    }

    fn call(&mut self, index: u16, line: usize) -> Result<(), Error> {
        let callee = index as usize;
        let Some(function) = self.program.functions.get(callee) else {
            return Err(Error::at(
                line,
                "internal error: call to a missing function",
            ));
        };
        let arity = function.arity;
        let nslots = function.nslots;
        if nslots < arity || self.stack.len() < arity {
            return Err(Error::at(line, "internal error: missing arguments"));
        }
        if self.frames.len() >= MAX_FRAMES {
            return Err(Error::at(line, "call stack overflow"));
        }
        let args = self.stack.split_off(self.stack.len() - arity);
        let mut slots = vec![Value::Int(0); nslots];
        for (slot, arg) in args.into_iter().enumerate() {
            slots[slot] = arg;
        }
        self.frames.push(Frame {
            func: callee,
            ip: 0,
            slots,
        });
        Ok(())
    }

    fn read_local(&self, slot: u16, line: usize) -> Result<Value, Error> {
        let frame = self.frames.last().expect("a frame is running");
        frame
            .slots
            .get(slot as usize)
            .cloned()
            .ok_or_else(|| Error::at(line, "internal error: local slot is out of range"))
    }

    fn write_local(&mut self, slot: u16, value: Value, line: usize) -> Result<(), Error> {
        let frame = self.frames.last_mut().expect("a frame is running");
        let Some(place) = frame.slots.get_mut(slot as usize) else {
            return Err(Error::at(
                line,
                "internal error: local slot is out of range",
            ));
        };
        *place = value;
        Ok(())
    }

    fn jump(&mut self, offset: i32) {
        let frame = self.frames.last_mut().expect("a frame is running");
        frame.ip = (frame.ip as i64 + offset as i64) as usize;
    }

    fn pop(&mut self, line: usize) -> Result<Value, Error> {
        self.stack
            .pop()
            .ok_or_else(|| Error::at(line, "internal error: stack underflow"))
    }

    fn pop_int(&mut self, line: usize) -> Result<i64, Error> {
        match self.pop(line)? {
            Value::Int(value) => Ok(value),
            Value::Bool(_) | Value::Str(_) => Err(Error::at(
                line,
                "internal error: expected an int on the stack",
            )),
        }
    }

    fn pop_bool(&mut self, line: usize) -> Result<bool, Error> {
        match self.pop(line)? {
            Value::Bool(value) => Ok(value),
            Value::Int(_) | Value::Str(_) => Err(Error::at(
                line,
                "internal error: expected a bool on the stack",
            )),
        }
    }

    fn current_name(&self) -> String {
        self.frames
            .last()
            .map(|frame| self.program.functions[frame.func].name.clone())
            .unwrap_or_else(|| "<main>".to_string())
    }
}

fn format_value(value: Value) -> String {
    match value {
        Value::Int(value) => value.to_string(),
        Value::Bool(true) => "true".to_string(),
        Value::Bool(false) => "false".to_string(),
        Value::Str(value) => value,
    }
}

#[cfg(test)]
mod tests {
    use crate::run;

    fn lines(source: &str) -> Vec<String> {
        run(source).unwrap_or_else(|err| panic!("{err}"))
    }

    #[test]
    fn arithmetic_precedence_unary_and_division() {
        assert_eq!(lines("print(1 + 2 * 3);\n"), vec!["7"]);
        assert_eq!(lines("print((1 + 2) * 3);\n"), vec!["9"]);
        assert_eq!(lines("print(1 - 2 - 3);\n"), vec!["-4"]);
        assert_eq!(lines("print(8 / 2 / 2);\n"), vec!["2"]);
        assert_eq!(lines("print(-5 / 2);\n"), vec!["-2"]);
        assert_eq!(lines("print(!false);\n"), vec!["true"]);
        assert_eq!(lines("print(!true == false);\n"), vec!["true"]);
        assert_eq!(
            lines("fn f() {\n  return 1;\n}\nf();\nprint(2);\n"),
            vec!["2"]
        );
    }

    #[test]
    fn comparisons_and_if_else() {
        assert_eq!(
            lines("print(1 == 1);\nprint(1 != 1);\nprint(1 < 2);\nprint(2 <= 2);\nprint(3 > 1);\nprint(3 >= 4);\nprint(true == false);\n"),
            vec!["true", "false", "true", "true", "true", "false", "false"]
        );
        assert_eq!(
            lines("print(add(20, 22));\nfn add(a, b) {\n  return a + b;\n}\n"),
            vec!["42"]
        );
        assert_eq!(
            lines(
                "\
fn sign(n) {
  if n < 0 {
    return 0 - 1;
  } else if n == 0 {
    return 0;
  } else {
    return 1;
  }
}
print(sign(3));
print(sign(0));
print(sign(0 - 5));
"
            ),
            vec!["1", "0", "-1"]
        );
    }

    #[test]
    fn while_loop_updates_variables() {
        assert_eq!(
            lines(
                "\
let n = 10;
let total = 0;
while n > 0 {
  total = total + n;
  n = n - 1;
}
print(total);
"
            ),
            vec!["55"]
        );
    }

    #[test]
    fn fibonacci_and_mutual_recursion() {
        assert_eq!(
            lines(
                "\
fn fib(n) {
  if n < 2 {
    return n;
  } else {
    return fib(n - 1) + fib(n - 2);
  }
}
print(fib(10));
"
            ),
            vec!["55"]
        );
        assert_eq!(
            lines(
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
print(odd(3));
"
            ),
            vec!["true", "true"]
        );
    }

    #[test]
    fn runtime_errors_name_the_line() {
        assert_eq!(
            run("let x = 1;\nlet y = 0;\nprint(x / y);\n")
                .unwrap_err()
                .to_string(),
            "line 3: division by zero"
        );
        assert_eq!(
            run("print(9223372036854775807 + 1);\n")
                .unwrap_err()
                .to_string(),
            "line 1: integer overflow"
        );
        let err = run("\
fn inf(n) {
  if n == 0 {
    return n;
  }
  return inf(n);
}
print(inf(1));
")
        .unwrap_err();
        assert_eq!(err.to_string(), "line 5: call stack overflow");
    }

    #[test]
    fn string_pool_index_out_of_range_is_an_internal_error() {
        use crate::bytecode::{CompiledFn, CompiledProgram, Instr, Op};

        let program = CompiledProgram {
            functions: vec![CompiledFn {
                name: "<main>".to_string(),
                arity: 0,
                nslots: 0,
                code: vec![
                    Instr {
                        op: Op::PushStr(1),
                        line: 2,
                    },
                    Instr {
                        op: Op::Halt,
                        line: 2,
                    },
                ],
            }],
            strings: vec!["ok".to_string()],
        };
        let err = super::execute(&program).unwrap_err();
        assert_eq!(
            err.to_string(),
            "line 2: internal error: string pool index is out of range"
        );
    }

    #[test]
    fn inner_binding_shadows_an_outer_one() {
        assert_eq!(
            lines(
                "\
fn f(n) {
  if n > 0 {
    let n = false;
    print(n);
  }
  return n;
}
print(f(2));
"
            ),
            vec!["false", "2"]
        );
    }
}

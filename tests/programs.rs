//! End-to-end programs: recursion, a while loop, and errors that name a line.

use std::path::PathBuf;

use kite::run;

fn example(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join(name);
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn fibonacci_recursion() {
    assert_eq!(run(&example("fib.kite")).unwrap(), vec!["55".to_string()]);
}

#[test]
fn while_loop_sums_one_through_ten() {
    assert_eq!(run(&example("sum.kite")).unwrap(), vec!["55".to_string()]);
}

#[test]
fn arithmetic_example() {
    assert_eq!(
        run(&example("arith.kite")).unwrap(),
        vec!["14".to_string(), "true".to_string()]
    );
}

#[test]
fn syntax_error_names_the_line() {
    let err = run("fn fib(n) {\n  return n\n}\n").unwrap_err();
    assert_eq!(
        err.to_string(),
        "line 3: expected ';' after the return, found '}'"
    );
}

#[test]
fn type_error_names_the_line() {
    let err = run("let n = 1;\nprint(n + true);\n").unwrap_err();
    assert_eq!(
        err.to_string(),
        "line 2: the right side of '+' must be an int, found a bool"
    );
}

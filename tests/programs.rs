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
        "line 2: the two sides of '+' have different types: the left is an int, the right is a bool"
    );
}

#[test]
fn strings_print_escapes_concat_compare_and_return() {
    assert_eq!(run("print(\"kite\");\n").unwrap(), vec!["kite".to_string()]);
    assert_eq!(
        run("let message = \"kite\";\nprint(message);\n").unwrap(),
        vec!["kite".to_string()]
    );
    assert_eq!(
        run("print(\"a\\nb\\tc\\\"d\\\\e\");\n").unwrap(),
        vec!["a\nb\tc\"d\\e".to_string()]
    );
    assert_eq!(
        run("\
print(\"a\" + \"b\");
print(\"hello\" + \" \" + \"world\");
let greeting = \"hi\";
print(greeting + \"!\");
print(greeting);
print((\"a\" + \"b\") == \"ab\");
print(\"a\" == \"a\");
print(\"a\" == \"b\");
print(\"a\" != \"b\");
print(\"a\" != \"a\");
")
        .unwrap(),
        vec![
            "ab".to_string(),
            "hello world".to_string(),
            "hi!".to_string(),
            "hi".to_string(),
            "true".to_string(),
            "true".to_string(),
            "false".to_string(),
            "true".to_string(),
            "false".to_string(),
        ]
    );
    assert_eq!(
        run("\
fn join(a, b) {
  return a + b;
}
fn greet() {
  return \"hello\";
}
print(join(\"hello\", \"world\"));
print(join(greet(), \"!\"));
print(join(\"a\", \"b\") == \"ab\");
print(join(\"a\", \"b\") != \"ab\");
")
        .unwrap(),
        vec![
            "helloworld".to_string(),
            "hello!".to_string(),
            "true".to_string(),
            "false".to_string(),
        ]
    );
}

#[test]
fn string_plus_int_is_a_compile_error() {
    let err = run("print(\"a\" + 1);\n").unwrap_err();
    assert_eq!(
        err.to_string(),
        "line 1: the two sides of '+' have different types: the left is a string, the right is an int"
    );
}

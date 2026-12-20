# kite

kite 是一门小型编程语言。编译器由 Rust 写成，流水线是：词法分析、递归下降语法分析、类型检查、编译成栈式字节码，再由栈式虚拟机执行。

## 构建和运行

需要 Rust 1.70 或更新的版本（2021 edition）。

```bash
cargo test
cargo run -- run examples/fib.kite
```

发布构建：

```bash
cargo build --release
./target/release/kite run examples/fib.kite
```

不带参数时，`kite` 把简短用法打到标准输出，退出码为 0：

```bash
kite
```

`print` 的结果写到标准输出，每个值占一行。编译错误和运行错误写到标准错误，并写明源码行号；这时进程以非零退出码结束。

## 语言里有什么

- 有符号 64 位整数、布尔值 `true` / `false`，以及双引号字符串（支持 `\n`、`\t`、`\r`、`\\`、`\"` 转义）
- `let` 绑定，还有赋值 `名字 = 表达式;`（`while` 用它更新变量）
- 算术 `+` `-` `*` `/`、字符串拼接 `+`、一元负号，以及 `!`
- 逻辑短路运算符 `&&` 和 `||`
- 比较 `==` `!=` `<` `<=` `>` `>=`（`==` 和 `!=` 支持整数、布尔值、字符串）
- `if` / `else` / `else if`，以及 `while`
- 带参数和返回值的函数，可以递归，也可以互相调用
- 内建语句 `print(值);`
- `//` 行注释

程序从文件顶层的语句开始执行，不需要名叫 `main` 的函数。函数可以写在顶层的任何位置，调用可以出现在定义之前。函数体看不到顶层变量。块里的 `let` 会挡住外层同名变量，也会挡住同名函数。

整数除法向 0 截断。除数为 0，或结果放不进 64 位整数，都是运行时错误。调用最多嵌套 1024 层（含顶层），再深会报 `call stack overflow`。

类型靠用法推断，源码里不写类型。`-`、`*`、`/` 和大小比较要求整数；`+` 要求两边同为整数或同为字符串；`&&`、`||`、`!` 以及 `if` / `while` 的条件必须是布尔值；`==` 和 `!=` 的两边必须是同一类型。函数的每条路径都要 `return`。没有 `else` 的 `if` 不算盖住全部路径。

同一层的比较不能连写，`1 < 2 < 3` 是语法错误。`||`、`&&`、加减和乘除可以连写，从左往右计算。优先级从紧到松：`*` / `/` > `+` / `-` > 大小比较 > `==` / `!=` > `&&` > `||`。

## 语法

```text
program    = { function | statement } ;
function   = "fn" ident "(" [ ident { "," ident } ] ")" block ;
block      = "{" { statement } "}" ;
statement  = "let" ident "=" expression ";"
           | ident "=" expression ";"
           | "if" expression block { "else" "if" expression block } [ "else" block ]
           | "while" expression block
           | "return" expression ";"
           | "print" "(" expression ")" ";"
           | expression ";" ;
expression = or ;
or         = and { "||" and } ;
and        = equality { "&&" equality } ;
equality   = comparison [ ("==" | "!=") comparison ] ;
comparison = term [ ("<" | "<=" | ">" | ">=") term ] ;
term       = factor { ("+" | "-") factor } ;
factor     = unary { ("*" | "/") unary } ;
unary      = ("-" | "!") unary | call ;
call       = primary [ "(" [ expression { "," expression } ] ")" ] ;
primary    = integer | string | "true" | "false" | ident | "(" expression ")" ;
```

`ident` 以字母或下划线开头。`integer` 是十进制整数，必须能放进有符号 64 位。`string` 是单行双引号字符串，仅支持 `\n`、`\t`、`\r`、`\\`、`\"` 转义。块的花括号后面不加分号。

## 示例

### 算术和比较

源文件是 `examples/arith.kite`。

```kite
// Arithmetic and a comparison. Multiplication happens before addition.
let x = 2 + 3 * 4;
print(x);
print(x > 10);
```

输出：

```text
14
true
```

### while 循环

源文件是 `examples/sum.kite`。把 1 加到 10。

```kite
// Add the numbers from 1 through 10.
let n = 10;
let total = 0;
while n > 0 {
  total = total + n;
  n = n - 1;
}
print(total);
```

输出：

```text
55
```

### 递归

源文件是 `examples/fib.kite`。这里 `fib(0) = 0`，`fib(1) = 1`。

```kite
// The tenth Fibonacci number, counted as fib(0) = 0 and fib(1) = 1.
fn fib(n) {
  if n < 2 {
    return n;
  } else {
    return fib(n - 1) + fib(n - 2);
  }
}

print(fib(10));
```

输出：

```text
55
```

```bash
cargo run -- run examples/fib.kite
```

## 实验性 x86_64 原生后端（M1）

除字节码虚拟机（`kite run`）外，项目正在推进不依赖虚拟机的 **x86_64 Linux 手写汇编后端**（完整设计与里程碑计划见 [docs/x86_64-backend-plan.md](docs/x86_64-backend-plan.md)）：

```bash
# 查看生成的 Intel 语法 x86_64 汇编
cargo run -- asm examples/arith.kite

# 编译并链接成原生可执行文件（需 x86_64 Linux 且已安装 cc）
cargo run -- build examples/arith.kite -o /tmp/arith
/tmp/arith
```

当前 M1 支持顶层顺序语句、整数/布尔运算、`let`/赋值、`print` 以及除零和溢出检查；控制流、函数与字符串将按 M2–M4 逐步实现。

## 错误长什么样

```text
line 1: the two sides of '+' have different types: the left is an int, the right is a bool
line 1: expected ';' after the binding, found the end of the file
line 3: division by zero
```

## 这一版没有的东西

- 数组、浮点数、结构体
- 取余、`break`、`continue`
- 嵌套函数、闭包，以及函数读取顶层变量
- 手写的类型标注
- LLVM 后端（手写 x86_64 原生后端正在按 [docs/x86_64-backend-plan.md](docs/x86_64-backend-plan.md) 推进，已完成 M1）

# kite x86_64 原生汇编后端路线图（路线三）

本文记录 `kite` 不使用虚拟机、直接生成 **x86_64 Linux 汇编（GNU Assembler Intel 语法）** 并链接成原生可执行文件的整体设计、基础知识和分阶段计划。

> **为什么保留现有 VM？**
> 现有字节码 + VM（`src/compiler.rs`、`src/vm.rs`）不会被删除。保留 `kite run` 有两个巨大好处：
> 1. **差分测试（Differential Testing）**：同一段代码分别跑 VM 和原生二进制，输出与报错完全一致，才能证明汇编后端没写错。
> 2. **性能对比**：等函数和循环（M2/M3）完成后，可以直接拿 `fib(35)` 对比解释执行和原生机器码的速度差。

---

## 一、总体架构

前半段（**前端**）完全复用，只在 `typeck` 输出中加入推断得到的静态类型表 [`TypeInfo`](../src/typeck.rs)，然后新增原生**后端** `src/x86_64.rs` 和极小的 C 运行时 `runtime/kite_rt.c`：

```mermaid
flowchart LR
    Src["源码 (.kite)"] --> Lex["lexer.rs<br/>词法分析"]
    Lex --> Parse["parser.rs<br/>语法分析 (带 ExprId)"]
    Parse --> Ty["typeck.rs<br/>类型检查 (输出 TypeInfo)"]
    Ty --> Byte["compiler.rs + vm.rs<br/>kite run（字节码 VM）"]
    Ty --> Asm["x86_64.rs<br/>kite asm（Intel 语法 .s）"]
    Asm --> Link["cc 链接 runtime/kite_rt.c<br/>kite build（原生可执行文件）"]
```

### 为什么需要 `ExprId` 和 `TypeInfo`？
在 VM 里，栈上的每个值都带着枚举标签（`Value::Int`、`Value::Bool`、`Value::Str`），运行时可以动态判断 `+` 是整数加法还是字符串拼接、`print` 该怎么打印。
在原生 x86_64 汇编里，寄存器 `rax` 只是一串 **64 位二进制比特**，没有类型标签。因此必须由 `typeck.rs` 把每个表达式的静态类型（[`TypeInfo::expr_type`](../src/typeck.rs)）交给后端，后端才能在编译期决定：
- `print` 调 `kite_print_int` 还是 `kite_print_bool`（后续加上 `kite_print_str`）
- `+` 生成整数 `add` 还是字符串拼接
- `==` / `!=` 生成 `cmp` 还是字符串内容比较

---

## 二、编译原理入门速成：x86_64 与 System V AMD64 ABI

刚开始手写汇编后端时，只需要先记住下面 5 个规则：

### 1. 常用寄存器
| 寄存器 | 在 M1 中的角色 |
|---|---|
| `rax` | 约定为“表达式结果寄存器”（也用于 `idiv` 被除数低 64 位和函数返回值） |
| `rcx` | 二元运算时暂存右操作数 |
| `rdx` | `cqo` 符号扩展后参与 `idiv` 除法的高 64 位，以及 `i64::MIN` 常数比较 |
| `rdi` | System V ABI 的**第 1 个函数参数**（调用 `kite_print_*` / `kite_err_*` 时放参数） |
| `rbp` | 栈帧基址指针（Frame Pointer），局部变量固定在 `[rbp - 8]`、`[rbp - 16]`…… |
| `rsp` | 栈顶指针（Stack Pointer），`push` 会让它减 8，`pop` 会让它加 8 |

### 2. 栈帧布局（为什么是负偏移？）
x86_64 的栈是**向低地址生长**的。函数入口执行：
```asm
push rbp        ; 保存调用方的 rbp
mov rbp, rsp    ; 把当前 rsp 当作本函数的基准点 rbp
sub rsp, 16     ; 预留 16 字节（可放 2 个 8 字节局部变量）
```
此时第 `k` 个局部槽位（从 0 开始）位于 `[rbp - (k + 1) * 8]`：
```text
高地址  | 调用方栈帧 ...          |
        | 返回地址 (call 压入)    |
        | 保存的旧 rbp            |  <-- rbp
        | 局部槽位 0              |  [rbp - 8]
        | 局部槽位 1              |  [rbp - 16] <-- rsp（空操作数栈时）
低地址  | 临时 push 的左操作数    |  每次 push 再往下减 8
```
函数结束时执行 `leave`（等价于 `mov rsp, rbp; pop rbp`）和 `ret`，一次性恢复调用方现场。

### 3. 16 字节栈对齐（最容易踩的坑！）
Linux 遵循 **System V AMD64 ABI**：执行 `call` 指令进入其他函数（尤其是 libc 的 `printf` / `fprintf`）**之前**，`rsp` 必须是 **16 的倍数**。
- 在 `kite_main` 入口，`call` 压入了 8 字节返回地址，紧接着 `push rbp` 又压入 8 字节，此时 `rsp` 刚好 16 字节对齐。
- 所以我们把局部帧大小 `frame_bytes` 向上取整到 16 的倍数：`(max_slots * 8).div_ceil(16) * 16`。
- 计算二元表达式时，临时 `push rax` 会让 `rsp` 变成奇数个 8 字节；因此：
  - 普通调用 `emit_call_aligned` 会根据当前 `stack_depth` 是否为奇数补 `sub rsp, 8` / `add rsp, 8`；
  - 报错冷路径桩（`.Lerr_div0_*` / `.Lerr_ovf_*`）直接执行 `and rsp, -16` 强制对齐后再调用 C 函数。

### 4. 先用“栈式求值”，以后再做寄存器分配
M1 没有一上来就实现图着色或线性扫描寄存器分配，而是把硬件栈当成简易求值栈：
- 每个表达式算完，结果统一放在 `rax`。
- 遇到 `left op right`：先算 `left` → `push rax` → 再算 `right` → `mov rcx, rax` → `pop rax` → 对 `rax` 和 `rcx` 执行指令。

这种方式代码极短、不容易出错，非常适合打通端到端链路；等 M1–M4 把语言功能全部跑通，再在 M5 引入寄存器分配做优化对比。

### 5. PIE 与 `.note.GNU-stack`
- Ubuntu 24.04 的 `cc` 默认开启 PIE（位置无关可执行文件），我们通过 `cc program.s kite_rt.c -o out` 完成汇编和链接，直接调用同链接单元里的 `kite_*` 符号。
- 汇编末尾加上 `.section .note.GNU-stack,"",@progbits`，明确告诉链接器不需要可执行栈，避免 GNU Binutils 2.42 的警告。

---

## 三、分阶段里程碑（M1–M6）

| 阶段 | 状态 | 支持特性 | 涉及文件 | 学习重点与难点 | 验收标准 |
|---|---|---|---|---|---|
| **M1** | ✅ 已完成 | 顶层顺序语句、`i64`、`bool`、`let`、赋值、算术/一元/比较、`print`、除零与溢出报错、`kite asm` / `kite build` | `src/ast.rs`, `src/parser.rs`, `src/typeck.rs`, `src/x86_64.rs`, `runtime/kite_rt.c`, `src/lib.rs`, `src/main.rs`, `tests/cli.rs` | Intel 语法、栈帧、`rax`/`rbp`/`rsp`、16 字节对齐、`jo` 溢出检查、`i64::MIN / -1` 防 `SIGFPE` | `kite build examples/arith.kite` 运行输出 `14` 和 `true`；报错行号与文案与 VM 完全一致 |
| **M2** | ⏳ 计划中 | `if` / `else` / `else if`、`while`、块作用域变量遮蔽、短路 `&&` / `||` | `src/x86_64.rs`, 测试用例 | 标签生成、`test`/`je`/`jmp` 控制流翻译、块作用域槽位复用、短路跳转不执行副作用分支 | `examples/sum.kite` 原生运行输出 `55`；`false && (1 / 0 == 0)` 等短路语义与 VM 一致 |
| **M3** | ⏳ 计划中 | 顶层函数定义与调用、递归与互递归、调用栈深度限制（1024）、参数传递（`rdi/rsi/rdx/rcx/r8/r9` + 栈传参） | `src/x86_64.rs`, `runtime/kite_rt.c`, 测试用例 | System V AMD64 函数调用约定、前 6 个参数寄存器保存、超 6 参数栈传参、caller/callee-saved 寄存器、`kite_main` 与用户函数符号隔离 | `examples/fib.kite` 原生运行输出 `55`；互递归、>6 参数函数、`call stack overflow` 与 VM 一致 |
| **M4** | ⏳ 计划中 | 字符串字面量（`.rodata`）、`+` 拼接、`==`/`!=` 内容比较、`print` 字符串、简单运行时内存管理（引用计数或 Arena） | `src/x86_64.rs`, `runtime/kite_rt.c`, 测试用例 | `.section .rodata` 常量数据、RIP 相对寻址（`lea rax, [rip + .Lstr_0]`，兼容 PIE）、堆字符串生命周期与防泄漏 | 字符串转义、拼接、比较、函数传参/返回与 `tests/programs.rs` 全部一致 |
| **M5** | ⏳ 计划中 | 基准测试与基础优化（常量折叠、窥孔优化、轻量寄存器分配、可选 `-no-rt` 直连 syscall 实验） | `src/x86_64.rs`, `benches/` 或脚本, 文档 | 对比“VM vs 栈式汇编 vs 优化后汇编”跑 `fib(35)`；体会 `push/pop` 消除和寄存器分配的收益 | 产出可复现的性能对比数据表与优化前后汇编对照 |
| **M6** | ⏳ 计划中 | 全面差分测试与调试体验（DWARF `.loc` 行号、可选 `lldb`/`gdb` 源码级断点、CI 自动验证原生测试） | `.github/workflows/ci.yml`, `tests/`, `src/x86_64.rs` | 自动化批量验证所有 `.kite` 用例在 VM 与原生二进制上输出与退出码一致 | `kite run` 与 `kite build` 在全部语言用例上 100% 行为等价，CI 常绿 |

---

## 四、动手体验 M1

### 1. 查看生成的汇编
```bash
cargo run -- asm examples/arith.kite
```

实际输出（附中文注释解释）：
```asm
.intel_syntax noprefix
.text
.globl kite_main
kite_main:
    push rbp                      ; 保存旧栈帧指针
    mov rbp, rsp                  ; 建立当前栈帧
    sub rsp, 16                   ; 分配 16 字节（变量 x 占 8 字节，向上对齐到 16）

    ; let x = 2 + 3 * 4;
    mov rax, 2
    push rax                      ; 把 2 暂存到栈上
    mov rax, 3
    push rax                      ; 把 3 暂存到栈上
    mov rax, 4
    mov rcx, rax                  ; rcx = 4
    pop rax                       ; rax = 3
    imul rax, rcx                 ; rax = 3 * 4 = 12
    jo .Lerr_ovf_2                ; 若 64 位有符号乘法溢出，跳到第 2 行溢出处理桩
    mov rcx, rax                  ; rcx = 12
    pop rax                       ; rax = 2
    add rax, rcx                  ; rax = 2 + 12 = 14
    jo .Lerr_ovf_2                ; 若溢出，跳到溢出处理桩
    mov qword ptr [rbp - 8], rax  ; x = 14

    ; print(x);
    mov rax, qword ptr [rbp - 8]  ; 读取 x
    mov rdi, rax                  ; 第 1 个参数放到 rdi
    call kite_print_int           ; 调用 runtime/kite_rt.c 打印整数

    ; print(x > 10);
    mov rax, qword ptr [rbp - 8]
    push rax
    mov rax, 10
    mov rcx, rax
    pop rax
    cmp rax, rcx                  ; 比较 x 和 10
    setg al                       ; 若 x > 10 则 al = 1，否则 al = 0
    movzx rax, al                 ; 零扩展到 64 位 rax
    mov rdi, rax
    call kite_print_bool          ; 打印 true / false

    leave                         ; 回收栈帧
    ret

.Lerr_ovf_2:                      ; 冷路径错误处理桩（第 2 行）
    and rsp, -16                  ; 强制 16 字节对齐，防止 libc SSE 指令崩溃
    mov rdi, 2                    ; 传入行号 2
    call kite_err_overflow

.section .note.GNU-stack,"",@progbits
```

### 2. 编译成原生可执行文件并运行
```bash
cargo run -- build examples/arith.kite -o /tmp/arith
/tmp/arith
# 输出：
# 14
# true
rm -f /tmp/arith
```

> 现阶段如果用 `kite asm` 或 `kite build` 编译包含 `if`、`while`、`&&`、`||`、函数或字符串的程序，编译器会直接报错并提示计划在哪个里程碑（M2/M3/M4）支持。

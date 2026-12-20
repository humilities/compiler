#include <inttypes.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

extern void kite_main(void);

void kite_print_int(int64_t value) {
    printf("%" PRId64 "\n", value);
}

void kite_print_bool(int64_t value) {
    puts(value ? "true" : "false");
}

_Noreturn void kite_err_div_zero(size_t line) {
    fflush(stdout);
    fprintf(stderr, "line %zu: division by zero\n", line);
    exit(1);
}

_Noreturn void kite_err_overflow(size_t line) {
    fflush(stdout);
    fprintf(stderr, "line %zu: integer overflow\n", line);
    exit(1);
}

int main(void) {
    kite_main();
    return 0;
}

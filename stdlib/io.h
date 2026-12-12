/* EasyGold standard library: io
 * Linked when the program contains: usstd io;
 */
#ifndef EASYGOLD_STDLIB_IO_H
#define EASYGOLD_STDLIB_IO_H

#include <stdint.h>
#include <stdbool.h>

/* Print a C string followed by newline. */
void eg_println(const char *s);

/* Print without trailing newline (string only; core `print` still handles scalars). */
void eg_print_str(const char *s);

/* Read a line from stdin into a freshly allocated string (*out). Returns 0 on success. */
int eg_read_line(const char **out);

/* Read a 32-bit integer from stdin into *out. Returns 0 on success. */
int eg_read_i32(int32_t *out);

/* Read a 64-bit integer from stdin into *out. Returns 0 on success. */
int eg_read_i64(int64_t *out);

/* Read a double from stdin into *out. Returns 0 on success. */
int eg_read_f64(double *out);

#endif /* EASYGOLD_STDLIB_IO_H */

# EasyGold

EasyGold is a small statically typed programming language that compiles `.eg` source files to C, then uses GCC to build a native executable. The compiler is written in Rust.

> EasyGold is an experimental learning project. Its ownership and borrow checks are intentionally simplified and are not a replacement for Rust's complete safety guarantees.

## Requirements

- Rust toolchain (`rustc` and `cargo`)
- GCC available on `PATH`

## Build and run

Compile and run the included example:

```sh
cargo run -- demo.eg --run
```

The demo asks for a name, so type one when prompted. It first generates `demo.c`, then invokes GCC to create `demo`.

Useful commands:

```sh
cargo build --release
cargo run -- --check demo.eg       # check syntax, types, ownership, and borrows only
cargo run -- demo.eg               # generate demo.c and compile it
cargo run -- demo.eg --run         # compile, then run
cargo run -- demo.eg --emit-c-only # generate demo.c without invoking GCC
cargo test
```

You can select a different executable path with `-o`:

```sh
cargo run -- demo.eg -o build/demo --run
```

## Language tour

### Functions and types

Functions use `fn`, whitespace-separated parameter declarations, and an arrow before the return type:

```text
fn sum left i32 right i32 -> i32 {
    return left + right;
}

fn main -> i32 {
    result i32 = sum 20 22;
    print result;
    return 0;
}
```

Supported types:

- Integers: `i8`, `i16`, `i32`, `i64`, `isize`, `u8`, `u16`, `u32`, `u64`, `usize`
- Floating point: `f32`, `f64`
- Other: `bool`, `char`, `string`, `void`

Numeric literals default to `i32` (or `f64` when written with a decimal point). A suffix can select a type, such as `42u8`, `10i64`, or `1.5f32`. The legacy `u` suffix means `u32`.

### Variables and mutability

Variables are immutable by default. Append `mu` directly to a type to declare a mutable variable:

```text
answer i32 = 42;
count i32mu = 0;
count = count + 1;
```

The compiler rejects assignment to an immutable variable and checks initializer, assignment, parameter, and return types.

### Conditions and loops

`if` and `while` conditions do not need parentheses:

```text
if count > 0 {
    print count;
} else {
    print 0;
}

for i < 50; i * 2 {
    print i;
}
```

A `for` loop has the form `for condition; update { ... }`. Its condition begins with a mutable numeric control variable. The update expression's result is assigned to that variable at the end of each iteration; an explicit update assignment such as `for i < 5; i = i + 1 { ... }` is also supported.

### Strings and output

`print` accepts one value and prints a newline. String literals can be concatenated with `+`:

```text
greeting string = "Hello, " + "EasyGold";
print greeting;
```

`char` currently supports one ASCII character. `string` supports literals, function arguments and returns, concatenation, equality comparison, and printing.

### Arrays

Fixed-size arrays use the element type followed by `[]`; the literal determines the length. Add `mu` to the element type for a mutable array:

```text
fn main -> i32 {
    values i32[] = [10, 20, 30];
    numbers i32mu[] = [1, 2, 3];

    print values[1];
    numbers[1] = 42;
    print numbers[1];
    return 0;
}
```

The checker verifies that elements have one supported scalar type, rejects constant out-of-range indices, and generated C checks dynamic indices at runtime before reading or writing. The first implementation supports numeric, `bool`, and `char` elements; arrays cannot yet be passed to or returned from functions.

### Ownership and borrowing

Function parameter types describe how a value is passed:

- `string`: immutable borrow; the caller retains ownership.
- `stringmu`: mutable borrow; the argument must be a mutable variable, and updates are visible to the caller.
- `stringtak`: take/move; the caller's variable becomes unavailable after the call.

The same suffix rules apply to other supported scalar types. Ordinary scalar values are copyable, but explicitly using a `tak` parameter consumes the argument according to the move rules.

```text
fn read_text value string -> void {
    print value;
}

fn append_mark value stringmu -> void {
    value = value + "!";
}

fn consume value stringtak -> void {
    print value;
}

fn main -> i32 {
    message stringmu = "Hello";
    read_text message;
    append_mark message;
    print message;
    consume message;
    return 0;
}
```

The built-in `input` explicitly requires a mutable borrow, written `input &mu variable;`:

```text
fn main -> i32 {
    name stringmu = "";
    print "What is your name?";
    input &mu name;
    print "Hello, " + name;
    return 0;
}
```

At present, `input` reads a single whitespace-delimited token (up to 1023 bytes for strings).

The checker reports use-after-move, immutable-to-mutable borrow errors, and aliasing conflicts when a variable is passed more than once with a mutable borrow or move. Returning a borrowed string is rejected to avoid a dangling reference.

### Filesystem

Import the filesystem standard library with `usstd fs;`. File operations return `0` on success and a nonzero value on failure:

```text
usstd fs;

fn main -> i32 {
    write_status i32 = write_file "notes.txt" "hello";
    if write_status != 0 { return write_status; }

    contents stringmu = "";
    read_status i32 = read_file "notes.txt" contents;
    if read_status != 0 { return read_status; }
    print contents;
    free_file_contents contents;

    print is_file "notes.txt";
    return 0;
}
```

`create_directory` creates one directory whose parent already exists. `is_file` and `is_directory` return booleans. `path_type` returns `0` for a file, `1` for a directory, and `2` for an unknown or unsupported path. `read_file` reads text files; it fails if the file cannot be read or contains NUL bytes. The returned string is owned by the caller and should be released with `free_file_contents`.

## Comments

```text
// line comment

/* block
   comment */
```

## Current limitations

- `struct` is not implemented. Arrays are fixed-size local variables with the limitations described above.
- The borrow checker has no explicit lifetime syntax and only performs the rules documented above; it is not full Rust ownership analysis.
- Type inference, closures, modules, and advanced input parsing are not implemented.
- String input is whitespace-delimited and limited to 1023 bytes.

## Development

```sh
cargo check --all-targets
cargo test
```

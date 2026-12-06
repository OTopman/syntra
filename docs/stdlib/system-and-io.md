# System & I/O (`System`)

The `System` module provides low-level operating system interfaces for console output, process control, environment inspection, and timing.

---

## 📌 Methods

### `System.println(string message): void`
Prints a string to standard output (`stdout`) followed by an OS newline.

```syntra
System.println("Operation succeeded.");
```

### `System.print(string message): void`
Prints a string to standard output (`stdout`) without appending a trailing newline.

```syntra
System.print("Processing [");
System.print("====");
System.println("] 100%");
```

### `System.args(): string[]`
Returns an array of command-line arguments passed to the executable.

```syntra
string[] arguments = System.args();
for arg in arguments {
    System.println("Arg: " + arg);
}
```

### `System.arch(): string`
Returns the target CPU architecture identifier (such as `"x86_64"` or `"aarch64"`).

```syntra
string arch = System.arch();
System.println("Architecture: " + arch);
```

### `System.timeMs(): int`
Returns the current Unix epoch timestamp in milliseconds. The system clock can move, so use `System.monotonicMs()` for elapsed-time measurements.

```syntra
int timestamp = System.timeMs();
System.println("Unix timestamp: " + timestamp + " ms");
```

### `System.monotonicMs(): int`
Returns milliseconds from an unspecified monotonic clock origin. Subtract readings to measure elapsed time; do not interpret the result as a wall-clock timestamp.

```syntra
int start = System.monotonicMs();
// ... run heavy computation ...
int elapsed = System.monotonicMs() - start;
System.println("Elapsed: " + elapsed + " ms");
```

### `System.getEnv(string key): string`
Retrieves the value of an environment variable. Returns empty string if not set.

```syntra
string path = System.getEnv("PATH");
string user = System.getEnv("USER");
```

### `System.exit(int code): void`
Terminates the current process immediately with the specified OS exit code.

```syntra
if has_error {
    System.exit(1);
}
```

### `System.execArgs(string program, string[] args): int`
Starts a program directly with each array element passed as one argument. This API does not parse a shell command, so paths and untrusted argument text remain literal. It inherits the current process environment and accepts at most 4096 arguments. A process-start failure returns `-1`; otherwise it returns the child exit status.

```syntra
int status = System.execArgs("clang", ["-o", outputPath, assemblyPath]);
```

Use this API when passing data or paths to a child process. `System.exec(string cmd)` is a separate shell-command interface and interprets shell syntax.

# Math & File Operations

This chapter covers the `Math` and `File` standard library modules.

---

## 🧮 Math Module (`Math`)

The `Math` module provides integer and IEEE-754 floating-point helper functions.

### Functions
* `Math.min(a, b, ...)` or `Math.min(arr)`: Returns the smallest value across numeric arguments or a numeric array.
* `Math.max(a, b, ...)` or `Math.max(arr)`: Returns the largest value across numeric arguments or a numeric array.
* `Math.abs(x)`: Returns the absolute value of `x` (`int` or `float`).
* `Math.clamp(val, min, max)`: Clamps `val` cleanly within `[min, max]`.
* `Math.pow(base, exp)`: Raises `base` to `exp`.
* `Math.sqrt(x)`: Computes the non-negative square root of `x`.

```syntra
float hyp = Math.sqrt(Math.pow(3.0, 2.0) + Math.pow(4.0, 2.0));
System.println("Hypotenuse: " + hyp); // 5.0
```

---

## 📁 File Module (`File`)

The `File` module provides synchronous filesystem operations.

### `File.readText(string path): string`
Reads an entire file into a UTF-8 encoded string. Raises a catchable runtime error if the file cannot be opened.

```syntra
string content = File.readText("data/input.txt");
```

### `File.writeText(string path, string content): bool`
Writes string content to the target file path, creating or truncating it.

```syntra
bool written = File.writeText("output.log", "Build finished cleanly.\n");
```

### `File.exists(string path): bool`
Returns `true` if the target path exists on the filesystem.

```syntra
if File.exists("config.json") {
    string conf = File.readText("config.json");
    System.println(conf);
}
```

### `File.delete(string path): bool`
Deletes the file at the specified path.

```syntra
File.delete("temp_cache.bin");
```

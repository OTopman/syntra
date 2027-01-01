# Type System

Syntra provides static type checking with nominal class types and selected structural features. Type checking does not establish the open memory-safety guarantees described in [Memory Domains & Safety](memory-domains.md), and zero-cost abstraction is not a verified performance guarantee.

---

## 🧱 Primitive Types

| Type | Description | Memory Size | Example |
| :--- | :--- | :--- | :--- |
| `int` | 64-bit signed two's complement integer | 8 bytes | `int count = 100;` |
| `float` | 64-bit IEEE-754 double precision float | 8 bytes | `float ratio = 0.75;` |
| `bool` | Boolean truth value (`true` or `false`) | 1 byte | `bool ready = true;` |
| `string` | Immutable UTF-8 text string | 16 bytes (ptr + len) | `string label = "Syntra";` |
| `void` | Unit type representing absence of value | 0 bytes | `func log(): void {}` |

### Integer arithmetic

Syntra `int` operations use signed 64-bit two's-complement values. Addition, subtraction, multiplication, `Math.abs`, and integer `Math.pow` wrap modulo 2⁶⁴. Integer division and remainder truncate toward zero; a zero divisor raises a catchable runtime error. `INT64_MIN / -1` wraps to `INT64_MIN`, `INT64_MIN % -1` is zero, and `Math.abs(INT64_MIN)` remains `INT64_MIN`.

---

## 📦 Generic Composite Types

### Dynamic Arrays (`Array<T>` or `T[]`)
Arrays in Syntra are dynamically sized contiguous buffer collections:

```syntra
int[] numbers = [1, 2, 3, 4, 5];
numbers.push(6);
int first = numbers.get(0);
int count = numbers.length();
```

`push` accepts only values assignable to the array's element type and returns the new length. `get` requires an integer index and returns the array's element type.

### Hash Maps (`Map<K, V>`)
Generic key-value hash map storage:

```syntra
Map<string, int> scores = new Map<string, int>();
scores.set("alex", 95);
scores.set("bob", 88);

if scores.has("alex") {
    int s = scores.get("alex");
    System.println("Alex score: " + s);
}
```

---

## 🏷️ Variable & Constant Declarations

### Explicitly Typed Local Variables
Syntra local variables declare their static type before the variable name:

```syntra
int x = 10;
string name = "Syntra";
float ratio = 3.14;
```

### Compile-Time Constants (`const`)
Constants are immutable values known at compile time:

```syntra
const int MAX_BUFFER_SIZE = 4096;
const string DEFAULT_HOST = "127.0.0.1";
```

---

## 🛡️ Compile-Time Null Safety (`T?`)

Syntra types are **non-nullable by default**. A variable of type `User`, `string`, `int`, `float`, `bool`, or `int[]` can never hold `null`. To opt into nullability for any type (including primitives, classes, interfaces, enums, arrays, and function types), append `?`:

```syntra
User? maybeUser = null;
int? score = 0;         // Distinct from null!
int?[] scores = [0, null, 42];
int[]? maybeList = null;
((int) => int)? mapper = null;
```

### Null-Safety Operators

| Operator | Meaning | Example |
| :--- | :--- | :--- |
| `?.` | Safe member access / method call (short-circuits to `null`) | `string? city = user?.address?.city;` |
| `?[` | Safe indexing (short-circuits to `null`) | `int? first = maybeList?[0];` |
| `??` | Null-coalescing fallback (short-circuits right-hand side) | `string label = name ?? "guest";` |
| `!` | Checked non-null assertion (throws `NullReferenceError` with stack trace on `null`) | `User u = maybeUser!;` |

### Flow-Sensitive Smart Narrowing

The type checker automatically narrows nullable local variables and parameters to their non-nullable type `T` after null checks:

```syntra
func greet(User? user): string {
    if (user == null) {
        return "anonymous";
    }
    // `user` is automatically narrowed to `User` here:
    return "Hello, " + user.name;
}
```

Smart narrowing also tracks `if (x != null)`, `&&` / `||` short-circuit conditions, `while (node != null)`, and invalidates narrowing on reassignment or mutable closure capture.

### Definite Field Initialization & Null-Safe Helpers

- Non-nullable reference fields (`Class`, `Interface`, `Enum`, `Function`) on classes must be initialized either inline or in every constructor, or declared nullable (`T?`) (`[NULL-005]`).
- Built-in `Error.cause` has type `Error?` (check with `err.cause?.message` or `err.hasCause()`).
- Opt-in null-safe helpers: `Map.getOrNull(key): V?`, `Array.getOrNull(i): T?`, `Array.firstOrNull(): T?`, `Array.lastOrNull(): T?`, `System.getEnvOrNull(name): string?`.

---

## 🧩 Tagged-Union Enums

Syntra `enum` declarations support unit variants, typed payload variants, generics, methods, structural equality (`==`/`!=`), and formatting (`.toString()`):

```syntra
public enum Result<T, E> {
    Ok(T value),
    Err(E error),

    public func isOk(): bool {
        return match (this) {
            Result.Ok(_) => true,
            Result.Err(_) => false,
        };
    }
}
```

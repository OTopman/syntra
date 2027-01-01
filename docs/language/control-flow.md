# Control Flow

Syntra provides structured control flow constructs for branching, iterative looping, and exception management.

---

## 🔀 Conditionals (`if` / `else`)

Parentheses around the condition are optional; curly braces `{}` are mandatory.

```syntra
int score = 85;

if score >= 90 {
    System.println("Grade: A");
} else if score >= 80 {
    System.println("Grade: B");
} else {
    System.println("Grade: C");
}
```

---

## 🎯 Exhaustive Pattern Matching (`match`)

`match` works as both an expression and a statement, with compile-time exhaustiveness (`[MATCH-001]`), reachability (`[MATCH-002]`), pattern arity/type validation (`[MATCH-003]`), and arm type unification (`[MATCH-004]`).

```syntra
enum RideState {
    Requested(string pickup),
    Assigned(string driver, int etaMin),
    Completed(int fareCents),
    Cancelled,
}

func describeRide(RideState state): string {
    return match (state) {
        RideState.Requested(pickup) => "Searching near " + pickup,
        RideState.Assigned(driver, eta) if eta <= 5 => driver + " arriving soon",
        RideState.Assigned(driver, _) => driver + " en route",
        RideState.Completed(fare) => $"Paid {fare} cents",
        RideState.Cancelled => "Cancelled",
    };
}
```

`match` supports:
- Enum variant destructuring with `_` placeholders and payload bindings
- Nullable matching (`null => ...`, with subsequent binding arms automatically narrowed from `T?` to `T`)
- Literal patterns (`int`, `-int`, `bool`, `string`) and or-patterns (`1 | 2 | 3 => ...`)
- Optional `if` guards, block arms with tail expressions, and diverging arms (`null => throw new ValueError("missing");`, `return ...`, `break;`, `continue;`)
- Contextual keyword parsing so member calls like `router.match(...)` remain valid.

---

## 🔁 Loops

### While Loop
Executes as long as the condition evaluates to `true`:

```syntra
int counter = 0;
while counter < 5 {
    System.println("Count: " + counter);
    counter = counter + 1;
}
```

### For-In Collection Loop
Iterates over each element in an array or collection:

```syntra
string[] fruits = ["apple", "banana", "cherry"];
for fruit in fruits {
    System.println("Fruit: " + fruit);
}
```

### C-Style For Loop
Iterates across explicit counter bounds:

```syntra
// Iterates from 0 up to (exclusive) 10: 0, 1, ..., 9
for (int i = 0; i < 10; i = i + 1) {
    System.println("Index: " + i);
}
```

---

## ⚠️ Structured Exception Handling (`try` / `catch` / `finally` / `throw`)

Syntra uses a strict, `Error`-based structured exception model with full 3-backend parity across the Interpreter, Cranelift native builds, and LLVM `--release` native builds.

### Built-In `Error` Hierarchy (Always in Scope)

Every thrown value must be an `Error` or a subclass of `Error` (throwing strings, primitives, or unrelated classes is rejected at compile time with `[ERR-001]`).

- **`Error`**:
  - Fields: `name: string`, `message: string`, `code: string`, `stack: string`, `frames: StackFrame[]`, `cause: Error?`
  - Constructor: `new Error(string message)` (automatically sets `name` to the runtime subclass name)
  - Methods: `withCode(string code): Error`, `withCause(Error cause): Error`, `hasCause(): bool`, `toString(): string`, static `Error.wrap(string message, Error cause): Error`
- **`StackFrame`**:
  - Fields: `function: string`, `file: string`, `line: int`, `column: int`
  - Method: `toString(): string` (`"at <function> (<file>:<line>:<column>)"`)
- **Built-in subclasses** (`extends Error`):
  `NullReferenceError`, `IndexOutOfBoundsError`, `DivisionByZeroError`, `ValueError`, `IoError`, `NetworkError`, `TimeoutError`, `DatabaseError`.

### Custom Subclasses, Multi-`catch`, and Bare Re-Throw (`throw;`)

```syntra
class AppError extends Error {
    public int status;
    new(string message, int status) {
        super(message);
        this.status = status;
    }
}

class NotFoundError extends AppError {
    public string resource;
    new(string resource) {
        super("Resource not found: " + resource, 404);
        this.resource = resource;
    }
}

func readConfig(string path): string {
    if (!File.exists(path)) {
        NotFoundError err = new NotFoundError(path);
        err.withCode("E_CONFIG_MISSING");
        throw err;
    }
    return File.readText(path);
}

func loadSettings(): string {
    try {
        return readConfig("settings.json");
    } catch (NotFoundError e) {
        // Bare `throw;` re-throws the exact Error preserving its original stack trace
        throw;
    }
}

func main(): void {
    try {
        string content = loadSettings();
        System.println("Loaded config: " + content);
    } catch (NotFoundError nf) {
        System.println($"HTTP {nf.status} [{nf.code}]: {nf.message}");
        System.println(nf.stack);
    } catch (IoError io) {
        System.println("I/O error: " + io.message);
    } catch (e) {
        // Untyped `catch (e)` always binds `e: Error`
        System.println(e.toString());
    } finally {
        System.println("Cleaned up resources.");
    }
}
```

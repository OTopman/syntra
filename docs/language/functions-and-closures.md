# Functions & Closures

Functions are first-class citizens in Syntra. They can be declared globally, associated with namespaces, defined as class methods, or created anonymously as closures.

---

## 🛠️ Function Declarations

Named functions are declared using either `func` or `fn`:

```syntra
func add(int a, int b): int {
    return a + b;
}

func greet(string name): void {
    System.println("Hello, " + name + "!");
}
```

### Parameters & Return Types
Every parameter must have a declared type. Return types are declared following a colon `:`. If no return value is produced, declare `: void`.

---

## 🎯 Anonymous Lambda Closures (`=>`)

Syntra closures use arrow lambda syntax (`() => expr`, `x => expr`, or `(params) => { body }`). Closures automatically capture variables from their lexical enclosing scope.

### Storing Lambdas in Local Variables (`func`)

Use `func` (or `fn`) as the variable type to let the compiler infer the exact function signature statically from the lambda:

```syntra
func main(): void {
    int multiplier = 3;

    func doubleIt = (int x) => x * 2;
    const func scale = (int x) => {
        return x * multiplier;
    };

    System.println("Double: " + doubleIt(10)); // Output: Double: 20
    System.println("Scaled: " + scale(7));     // Output: Scaled: 21
}
```

You can still write an explicit function type when desired: `(int, int) => int sum = (int a, int b) => a + b;`.

### Passing Lambdas Inline

```syntra
func main(): void {
    int multiplier = 3;

    // Anonymous lambda capturing 'multiplier' via Task or array transforms
    int[] values = [7];
    int[] scaled = values.map((int x) => {
        return x * multiplier;
    });

    System.println("Scaled: " + scaled[0]); // Output: Scaled: 21
}
```

---

## 🔄 Higher-Order Array Operations

Built-in arrays accept closures for `map`, `filter`, `reduce`, and `forEach`:

```syntra
func main(): void {
    int[] raw = [1, 2, 3, 4];
    int[] squared = raw.map((int n) => n * n);
    // squared is [1, 4, 9, 16]
    int total = squared.reduce((acc, n) => acc + n, 0);
    System.println("Sum of squares: " + total);
}
```

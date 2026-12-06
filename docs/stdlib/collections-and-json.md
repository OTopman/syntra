# Collections & JSON

This chapter details dynamic arrays, hash maps, string member methods, and the `Json` module.

---

## 📚 Dynamic Arrays (`Array<T>`)

Arrays are dynamically resizable buffers with indexed access:

* `arr.length(): int`: Returns the total number of elements.
* `arr.push(item: T): int`: Appends an item and returns the new array length.
* `arr.get(index: int): T`: Retrieves the element at a zero-based index.
* `arr.isEmpty(): bool`: Reports whether the array has no elements.
* `arr.join(separator: string): string`: Joins a `string[]` array. Convert other element types to strings before joining.

Use indexed assignment (`arr[index] = value`) to replace an existing element. Array `pop`, `set`, and `contains` methods are not part of the supported API.

```syntra
int[] list = [10, 20, 30];
list.push(40);
System.println("Length: " + list.length()); // 4
System.println("Element 2: " + list.get(2)); // 30
```

---

## 🗺️ Hash Maps (`Map<string, V>`)

Associative hash maps use string keys and map them to values:

* `map.set(string key, V value): void`: Inserts or updates key-value mapping.
* `map.get(string key): V`: Retrieves value for key.
* `map.has(string key): bool`: Returns `true` if key exists in the map.
* `map.keys(): string[]`: Returns array containing all keys.
* `map.values(): Array<V>`: Returns array containing all values.

```syntra
Map<string, string> cache = new Map<string, string>();
cache.set("session_1", "authenticated");

if cache.has("session_1") {
    string status = cache.get("session_1");
    System.println("Status: " + status);
}
```

---

## 🔡 String Operations

* `str.length(): int`: Returns the number of Unicode scalar values.
* `str.substring(int start, int end): string`: Extracts Unicode scalar values from `start` up to, but not including, `end`.
* `str.toUpper(): string`: Converts string to uppercase.
* `str.toLower(): string`: Converts string to lowercase.
* `str.trim(): string`: Trims leading and trailing whitespace.
* `str.split(string delimiter): string[]`: Splits string by delimiter.

```syntra
string text = "  syntra programming language  ";
string clean = text.trim().toUpper();
System.println(clean); // "SYNTRA PROGRAMMING LANGUAGE"

string[] tokens = clean.split(" ");
// tokens is ["SYNTRA", "PROGRAMMING", "LANGUAGE"]
```

---

## 📄 JSON Module (`Json`)

### `Json.stringify(object): string`
Serializes JSON-compatible primitives, arrays, maps, and object fields into compact JSON. It escapes control characters and rejects non-finite numbers, cyclic/deep structures, and output larger than 16 MiB.

```syntra
Map<string, string> payload = new Map<string, string>();
payload.set("service", "auth");
payload.set("env", "production");

string json_str = Json.stringify(payload);
System.println("Serialized: " + json_str);
```

### `Json.parse(string json_str)`
Parses one complete JSON value into Syntra maps, arrays, strings, numbers, booleans, or `Void` for `null`. It rejects malformed syntax, trailing content, duplicate object keys, unsupported 64-bit integer values, numeric tokens longer than 128 bytes, nesting deeper than 128 levels, inputs larger than 16 MiB, and documents with more than 262144 values.

```syntra
string raw = "{\"service\": \"auth\", \"name\": \"Syntra\"}";
Map<string, string> parsed = Json.parse(raw);
System.println("Name: " + parsed.get("name"));
```

Native `Json.stringify` serializes primitives, finite floats, strings, dynamic arrays, nested `Map<string, V>` graphs, and schema-registered `Class` / generic class instances while rejecting cyclic object graphs and non-finite numbers cleanly. Native `Json.parse` parses bounded JSON objects (up to 16 MiB, nesting depth 64, 256 values, and 1 KiB per key) with GC-traced ownership over nested `Map` and array references. Top-level JSON arrays and top-level scalar values remain interpreter-only.

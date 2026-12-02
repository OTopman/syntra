# Structured Concurrency

Syntra exposes async functions, `Task.spawn`, bounded channels, and an explicit `ThreadPool`. Both the interpreter and native Cranelift backend support typed `async func` and `Task.spawn` signatures (including `int`, `float`, `bool`, `string`, `Class` references, `void`, more than six parameters, capturing closures, and worker exception propagation). Each `Task.spawn` starts a separate OS thread and has no global task limit; use `ThreadPool` to bound worker count and queued jobs. Cross-platform Linux/Windows acceptance for concurrency paths remains open.

---

## 🧵 Core Primitives

Syntra concurrency centers on three main constructs:

| Construct | Description |
| :--- | :--- |
| `Task<T>` | A handle for async work or a task submitted to a thread pool. |
| `Channel<T>` | Thread-safe bounded FIFO message-passing channel. |
| `ThreadPool` | Fixed worker pool with a bounded pending-job queue. |

---

## 🚀 Tasks (`Task.spawn`)

Spawn an asynchronous task using `Task.spawn`. Each call starts an OS thread, so avoid using it for unbounded or attacker-controlled work; use `ThreadPool.submit` when a bounded queue is required.

The native backend lowers capturing async lambdas and `async func` invocations through heap-allocated argument frames and typed result slots, matching interpreter semantics for `int`, `float`, `bool`, `string`, `Class` objects, `void`, and thrown worker errors. Cross-platform Linux/Windows validation remains open.

```syntra
func compute_heavy_task(int value): int {
    System.println("Computing for " + value);
    return value * value;
}

func main(): void {
    let task = Task.spawn(fn() {
        return compute_heavy_task(42);
    });

    // Main execution continues while the task runs on its own thread.
    System.println("Task spawned. Waiting for result...");

    let result = task.join();
    System.println("Computed result: " + result);
}
```

---

## 📬 Channels (`Channel.new`, `send`, `recv`)

Channels provide bounded, thread-safe message passing. A full `send` blocks; `trySend` returns immediately with a boolean.

```syntra
func producer(Channel<string> ch): void {
    ch.send("Packet 1");
    ch.send("Packet 2");
    ch.send("Packet 3");
}

func consumer(Channel<string> ch): void {
    for i in 0..3 {
        let msg = ch.recv();
        System.println("Consumed: " + msg);
    }
}

func main(): void {
    // Create a FIFO channel with buffer capacity of 10
    let ch = Channel.new(10);

    Task.spawn(fn() { producer(ch); });
    Task.spawn(fn() { consumer(ch); });
}
```

---

## 🔀 Channel Select (`Channel.select`)

Non-blocking multiplexer over multiple channel operations:

```syntra
func main(): void {
    let ch1 = Channel.new(5);
    let ch2 = Channel.new(5);

    ch2.send("urgent alert");

    // Select returns the index of the first channel ready for reading
    let readyIndex = Channel.select([ch1, ch2]);
    if readyIndex == 1 {
        let alert = ch2.recv();
        System.println("Received from ch2: " + alert);
    }
}
```

---

## 🏊 ThreadPool (`new ThreadPool`)

For CPU-intensive worker batches, instantiate a bounded thread pool:

```syntra
func main(): void {
    let pool = new ThreadPool(4); // 4 worker threads; at most 32 queued jobs

    for i in 0..8 {
        pool.submit(fn() {
            System.println("Executing job #" + i + " on threadpool");
        });
    }

    // Await each returned task handle when its result is needed.
}
```

Each pool holds up to eight pending jobs per worker. `submit` returns a task handle; a full or shut down pool reports a runtime error. Runtime pools share a process-wide limit of 128 workers.

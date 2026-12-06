# Structured Concurrency

Syntra exposes async functions, `Task.spawn`, bounded channels, and an explicit `ThreadPool`. Both the interpreter and native Cranelift backend support typed `async func` and `Task.spawn` signatures (including `int`, `float`, `bool`, `string`, `Class` references, `void`, more than six parameters, capturing closures, and worker exception propagation). Each `Task.spawn` starts a separate OS thread and has no global task limit; use `ThreadPool` to bound worker count and queued jobs. Both interpreter and native concurrency suites run across Linux, macOS, and Windows CI.

---

## 🧵 Core Primitives

Syntra concurrency centers on three main constructs:

| Construct | Description |
| :--- | :--- |
| `Task` | A handle for async work or a task submitted to a thread pool. |
| `Channel` | Thread-safe bounded FIFO message-passing channel. |
| `ThreadPool` | Fixed worker pool with a bounded pending-job queue. |

---

## 🚀 Tasks (`Task.spawn`)

Spawn an asynchronous task using `Task.spawn`. Each call starts an OS thread, so avoid using it for unbounded or attacker-controlled work; use `ThreadPool.submit` when a bounded queue is required.

The native backend lowers capturing async lambdas and `async func` invocations through heap-allocated argument frames and typed result slots, matching interpreter semantics for `int`, `float`, `bool`, `string`, `Class` objects, `void`, and thrown worker errors.

```syntra
func compute_heavy_task(int value): int {
    System.println("Computing for " + value);
    return value * value;
}

func main(): void {
    Task task = Task.spawn(() => {
        return compute_heavy_task(42);
    });

    // Main execution continues while the task runs on its own thread.
    System.println("Task spawned. Waiting for result...");

    int result = task.join();
    System.println("Computed result: " + result);
}
```

---

## 📬 Channels (`new Channel`, `send`, `recv`)

Channels provide bounded, thread-safe message passing. A full `send` blocks; `trySend` returns immediately with a boolean.

```syntra
func producer(Channel ch): int {
    ch.send(10);
    ch.send(20);
    ch.send(30);
    return 0;
}

func consumer(Channel ch): int {
    for (int i = 0; i < 3; i = i + 1) {
        int msg = ch.recv();
        System.println("Consumed: " + msg);
    }
    return 0;
}

func main(): void {
    // Create a FIFO integer channel with buffer capacity of 10
    Channel ch = new Channel(10);

    Task p = Task.spawn(producer, ch);
    Task c = Task.spawn(consumer, ch);
    p.join();
    c.join();
}
```

---

## 🔀 Channel Select (`Channel.select`)

Non-blocking multiplexer over multiple channel operations:

```syntra
func main(): void {
    Channel ch1 = new Channel(5);
    Channel ch2 = new Channel(5);

    ch2.send(99);

    // Select returns the index of the first channel ready for reading
    Channel[] channels = [ch1, ch2];
    int readyIndex = Channel.select(channels);
    if readyIndex == 1 {
        int alert = ch2.recv();
        System.println("Received from ch2: " + alert);
    }
}
```

---

## 🏊 ThreadPool (`new ThreadPool`)

For CPU-intensive worker batches, instantiate a bounded thread pool:

```syntra
func main(): void {
    ThreadPool pool = new ThreadPool(4); // 4 worker threads; at most 32 queued jobs
    Task[] jobs = [];

    for (int i = 0; i < 8; i = i + 1) {
        jobs.push(pool.submit((int id) => {
            System.println("Executing job #" + id + " on threadpool");
            return id;
        }, i));
    }

    for (int i = 0; i < jobs.length(); i = i + 1) {
        jobs[i].join();
    }
    pool.shutdown();
}
```

Each pool holds up to eight pending jobs per worker. `submit` returns a task handle; a full or shut down pool reports a runtime error. Runtime pools share a process-wide limit of 128 workers.

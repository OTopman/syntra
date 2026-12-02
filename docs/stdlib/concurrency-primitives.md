# Concurrency Primitives (`Task`, `Channel`, `ThreadPool`)

This chapter describes the concurrency APIs exposed by the checker, interpreter, and native runtime. Both the interpreter and native backend support typed `async func` and `Task.spawn` payloads (`int`, `float`, `bool`, `string`, `Class` objects, `void`, >6 parameters, and capturing closures). `Task.spawn` starts a separate OS thread per task; use `ThreadPool` when bounded worker and queue limits are needed. Async work and blocking channel calls have not yet passed full Linux/Windows cross-platform acceptance.

---

## ⚡ Task Module (`Task`)

### `Task.spawn(fn() action): Task`
Starts the provided lambda on a separate OS thread and returns a task handle. Spawning many tasks can create many threads; this API does not impose a global task limit.

```syntra
let task = Task.spawn(fn() {
    let total = 0;
    for i in 0..1000 {
        total = total + i;
    }
    return total;
});
```

### `task.join(): T`
Blocks the calling thread until the task completes and yields its result.

```syntra
let sum = task.join();
```

### `task.isDone(): bool`
Returns `true` if the task has completed execution.

### `Task.sleep(int milliseconds): void`
Blocks the calling thread for the specified duration.

```syntra
Task.sleep(250); // Pause for 250 milliseconds
```

---

## 📬 Channel Module (`Channel`)

### `Channel.new([int capacity]): Channel<T>`
Instantiates a FIFO message-passing channel. An explicit capacity must be between 1 and 65536. If omitted, the channel uses a 1024-item buffer.

```syntra
let ch = Channel.new(20);
```

### `ch.send(T message): void`
Sends a message into the bounded channel. If its buffer is full, the call blocks until space becomes available. `trySend` returns `false` when the buffer is full or the channel is closed.

```syntra
ch.send("Task payload");
```
Sending to a closed channel returns a runtime error. `ch.trySend(message)` returns `false` when the channel is full or closed.

### `ch.recv(): T`
Receives and removes the next message from the channel. Blocks if channel is empty.

```syntra
let msg = ch.recv();
```

### `Channel.select(Array<Channel<any>> channels): int`
Selects from an array of channels and returns the integer index of a ready channel. This operation is experimental; verify behavior for the execution mode and version you use.

---

## 🏊 ThreadPool Module (`ThreadPool`)

### `new ThreadPool(int workers)`
Initializes a bounded OS thread worker pool with 1 to 64 workers. The process-wide pool limit is 128 workers. Each pool accepts up to eight queued jobs per worker; submissions beyond that bound return an error.

```syntra
let pool = new ThreadPool(8);
```

### `pool.submit(fn() job [, argument]): Task`
Enqueues a lambda, optionally with one argument, and returns a task handle. Submission returns a runtime error if the queue is full or the pool has been shut down. Call `join()` or `await` on the returned task to obtain its result. Call `shutdown()` when the pool is no longer needed; `workers()` returns the configured worker count.

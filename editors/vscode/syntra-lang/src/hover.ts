/**
 * @fileoverview Syntra Rich Hover Information Provider.
 *
 * Resolves hovers via the LSP server (handling MarkupContent and MarkedString shapes),
 * falling back to a cursor-aware stdlib and language documentation dictionary.
 */

import * as vscode from 'vscode';
import { SyntraLspClient } from './client';
import { isManifestDocument, getManifestHoverInfo } from './manifest';

function extractHoverMarkdown(contents: any): string | null {
    if (!contents) return null;
    if (typeof contents === 'string') return contents;
    if (typeof contents.value === 'string') return contents.value;
    if (Array.isArray(contents)) {
        const parts = contents
            .map((entry) => {
                if (typeof entry === 'string') return entry;
                if (entry && typeof entry.value === 'string') {
                    return entry.language ? `\`\`\`${entry.language}\n${entry.value}\n\`\`\`` : entry.value;
                }
                return '';
            })
            .filter(Boolean);
        return parts.length > 0 ? parts.join('\n\n') : null;
    }
    return null;
}

/**
 * Extracts the qualified `Receiver.Member` token surrounding `position` if the cursor
 * is directly on either `Receiver` or `Member` of that expression.
 */
export function extractQualifiedSymbolAt(lineText: string, character: number): string | null {
    const regex = /([A-Za-z_][A-Za-z0-9_]*)[!?]?\.([A-Za-z_][A-Za-z0-9_]*)/g;
    let match: RegExpExecArray | null;
    while ((match = regex.exec(lineText)) !== null) {
        const start = match.index;
        const end = start + match[0].length;
        if (character >= start && character <= end) {
            return `${match[1]}.${match[2]}`;
        }
    }
    return null;
}

export class SyntraHoverProvider implements vscode.HoverProvider {
    private client: SyntraLspClient;

    constructor(client: SyntraLspClient) {
        this.client = client;
    }

    public async provideHover(
        document: vscode.TextDocument,
        position: vscode.Position,
        token: vscode.CancellationToken
    ): Promise<vscode.Hover | null> {
        const ready = this.client.isRunning()
            || (typeof this.client.waitUntilReady === 'function' && (await this.client.waitUntilReady(1000)));
        if (ready) {
            try {
                if (typeof this.client.ensureDocumentSynced === 'function') {
                    this.client.ensureDocumentSynced(document);
                }
                const res = await this.client.sendRequest(
                    'textDocument/hover',
                    {
                        textDocument: { uri: document.uri.toString() },
                        position: { line: position.line, character: position.character },
                    },
                    token
                );
                const md = extractHoverMarkdown(res?.contents);
                if (md) {
                    return new vscode.Hover(new vscode.MarkdownString(md));
                }
            } catch (_) {}
        }

        const wordRange = document.getWordRangeAtPosition(position);
        if (!wordRange) return null;
        const word = document.getText(wordRange);

        const hoverText = this.lookupHoverInfo(word, document, position);
        if (hoverText) {
            return new vscode.Hover(new vscode.MarkdownString(hoverText));
        }

        return null;
    }

    private lookupHoverInfo(word: string, document: vscode.TextDocument, position: vscode.Position): string | null {
        const lineText = document.lineAt(position.line).text;

        if (isManifestDocument(document) || word === 'Dependency' || lineText.includes('Dependency.')) {
            const manifestDoc = getManifestHoverInfo(word, lineText);
            if (manifestDoc) {
                return manifestDoc;
            }
        }

        const qualified = extractQualifiedSymbolAt(lineText, position.character);
        if (qualified && HOVER_DICTIONARY[qualified]) {
            return HOVER_DICTIONARY[qualified];
        }

        return HOVER_DICTIONARY[word] || null;
    }
}

const HOVER_DICTIONARY: Record<string, string> = {
    // --- Core Keywords & Global Functions ---
    'println': '```syntra\nfunc println(any value): void\n```\nPrints a value to standard output followed by a newline.',
    'print': '```syntra\nfunc print(any value): void\n```\nPrints a value to standard output without a trailing newline.',
    'readln': '```syntra\nfunc readln(): string\n```\nReads a line from standard input.',
    'abs': '```syntra\nfunc abs(int | float x): int | float\n```\nReturns the absolute value of `x`.',
    'func': '```syntra\nfunc <name>(<params>): <type>\n```\nDeclares a named function with static parameter types and explicit return type.',
    'fn': '```syntra\nfn(<params>) { ... }\n```\nAnonymous lambda closure expression capturing surrounding lexical scope variables.',
    'class': '```syntra\nclass <Name> [implements <Interface>] { ... }\n```\nDefines an object-oriented class with typed fields, constructor (`new`), and instance/static methods.',
    'interface': '```syntra\ninterface <Name> { ... }\n```\nDefines an abstract polymorphic contract that implementing classes must satisfy.',
    'implements': 'Specifies that a class adheres to the contract of an interface.',
    'import': '```syntra\nimport <module>;\n```\nImports symbols from a standard library module (e.g. `cli`, `datetime`, `regex`, `compress`) or relative `.syn` file.',
    'namespace': '```syntra\nnamespace <Name> { ... }\n```\nGroups related declarations under a named module scope.',
    'new': '```syntra\nnew <ClassName>(<args>)\n```\nInstantiates an object, allocating memory and invoking its `new(...)` constructor.',
    'this': 'Refers to the current class instance within instance methods and constructors.',
    'public': 'Visibility modifier: member is accessible from any scope.',
    'private': 'Visibility modifier: member is encapsulated and accessible only within its declaring class.',
    'static': 'Class-level member not bound to an individual object instance.',
    'const': '```syntra\nconst <type> <NAME> = <value>;\n```\nDeclares an immutable constant value.',
    'let': '```syntra\nlet <name> = <value>;\n```\nDeclares a local variable with static type inference.',
    'if': 'Conditional branch statement: `if (cond) { ... } else { ... }`.',
    'else': 'Alternative branch of an `if` statement.',
    'for': 'C-style or iterator loop: `for (int i = 0; i < n; i = i + 1) { ... }`.',
    'while': 'Condition-controlled loop: `while (cond) { ... }`.',
    'return': 'Returns a value (or `void`) from the enclosing function or method.',
    'try': 'Executes a guarded block whose runtime errors or thrown values can be intercepted by `catch`.',
    'catch': 'Catches an error thrown inside a `try` block: `catch (err) { ... }`.',
    'finally': 'Executes cleanup statements unconditionally when leaving a `try`/`catch` block.',
    'throw': 'Throws an exception value that unwinds to the nearest enclosing `catch` handler.',
    'async': 'Marks a function as asynchronous, executing concurrently and returning a `Task<T>` handle.',
    'await': 'Suspends execution until an asynchronous `Task<T>` completes and yields its result.',
    'select': 'Multiplexes over concurrent channel operations without busy-waiting.',

    // --- System Module ---
    'System': '```syntra\nnamespace System\n```\nOperating system interfaces for console I/O, process control, environment inspection, architecture, and timing.',
    'System.println': '```syntra\nSystem.println(string msg): void\n```\nPrints a string to `stdout` followed by a newline.',
    'System.print': '```syntra\nSystem.print(string msg): void\n```\nPrints a string to `stdout` without a trailing newline.',
    'System.exit': '```syntra\nSystem.exit(int code): void\n```\nTerminates the process immediately with the given exit code.',
    'System.args': '```syntra\nSystem.args(): string[]\n```\nReturns command-line arguments passed to the program.',
    'System.timeMs': '```syntra\nSystem.timeMs(): int\n```\nReturns the current Unix epoch timestamp in milliseconds.',
    'System.monotonicMs': '```syntra\nSystem.monotonicMs(): int\n```\nReturns milliseconds from a monotonic clock origin for elapsed-time measurement.',
    'System.getEnv': '```syntra\nSystem.getEnv(string key): string\n```\nReads a case-sensitive environment variable, or `""` if unset.',
    'System.arch': '```syntra\nSystem.arch(): string\n```\nReturns the host CPU architecture string (e.g. `"x86_64"`, `"aarch64"`).',
    'System.exec': '```syntra\nSystem.exec(string[] argv): int\n```\nExecutes a subprocess with explicit argument vector (no shell interpolation) and returns its exit code.',

    // --- Math Module ---
    'Math': '```syntra\nnamespace Math\n```\nIEEE-754 mathematical operations, trigonometry, and constants.',
    'Math.sqrt': '```syntra\nMath.sqrt(float x): float\n```\nComputes the non-negative square root of `x`.',
    'Math.pow': '```syntra\nMath.pow(float base, float exp): float\n```\nComputes `base` raised to the power `exp`.',
    'Math.abs': '```syntra\nMath.abs(float x): float\n```\nReturns the absolute value of `x`.',
    'Math.min': '```syntra\nMath.min(number a, number b): number\n```\nReturns the smaller of `a` and `b`.',
    'Math.max': '```syntra\nMath.max(number a, number b): number\n```\nReturns the greater of `a` and `b`.',
    'Math.floor': '```syntra\nMath.floor(float x): int\n```\nRounds `x` down to the nearest integer.',
    'Math.ceil': '```syntra\nMath.ceil(float x): int\n```\nRounds `x` up to the nearest integer.',
    'Math.PI': 'Mathematical constant `π` (`3.141592653589793`).',
    'Math.E': 'Euler\'s constant `e` (`2.718281828459045`).',

    // --- File & I/O Module ---
    'File': '```syntra\nnamespace File\n```\nSynchronous file I/O operations with catchable runtime errors.',
    'File.readText': '```syntra\nFile.readText(string path): string\n```\nReads the entire file as UTF-8 text; errors are catchable via `try`/`catch`.',
    'File.writeText': '```syntra\nFile.writeText(string path, string content): bool\n```\nWrites UTF-8 text to a file, creating or truncating it.',
    'File.appendText': '```syntra\nFile.appendText(string path, string content): bool\n```\nAppends UTF-8 text to an existing or new file.',
    'File.exists': '```syntra\nFile.exists(string path): bool\n```\nReturns `true` if a file exists at `path`.',
    'File.delete': '```syntra\nFile.delete(string path): bool\n```\nRemoves the file at `path`. Returns `true` on success.',
    'File.size': '```syntra\nFile.size(string path): int\n```\nReturns the file size in bytes, or `-1` if missing.',
    'File.readLines': '```syntra\nFile.readLines(string path): string[]\n```\nReads a file and splits its contents into an array of lines.',
    'File.readBytes': '```syntra\nFile.readBytes(string path): int[]\n```\nReads raw binary file contents as a byte array (64 MiB safety cap).',
    'File.writeBytes': '```syntra\nFile.writeBytes(string path, int[] data): bool\n```\nWrites binary byte array to disk.',
    'File.isFile': '```syntra\nFile.isFile(string path): bool\n```\nReturns `true` if `path` exists and is a regular file.',
    'File.isDir': '```syntra\nFile.isDir(string path): bool\n```\nReturns `true` if `path` exists and is a directory.',
    'File.modifiedMs': '```syntra\nFile.modifiedMs(string path): int\n```\nReturns last modification time in Unix epoch milliseconds.',
    'Dir': '```syntra\nnamespace Dir\n```\nDirectory filesystem operations (`Dir.exists`, `Dir.create`, `Dir.list`, `Dir.remove`).',
    'Dir.exists': '```syntra\nDir.exists(string path): bool\n```\nReturns `true` if a directory exists at `path`.',
    'Dir.create': '```syntra\nDir.create(string path): bool\n```\nRecursively creates directory and missing parents (`mkdir -p`).',
    'Dir.list': '```syntra\nDir.list(string path): string[]\n```\nReturns sorted directory entries excluding `.` and `..`.',
    'Dir.remove': '```syntra\nDir.remove(string path): bool\n```\nRemoves the directory at `path`.',
    'Signal': '```syntra\nnamespace Signal\n```\nAsync-signal-safe `SIGINT`/`SIGTERM` shutdown trap (`Signal.trapShutdown`, `Signal.shouldShutdown`, `Signal.reset`).',
    'Signal.trapShutdown': '```syntra\nSignal.trapShutdown(): void\n```\nInstalls an async-signal-safe handler for `SIGINT` and `SIGTERM`.',
    'Signal.shouldShutdown': '```syntra\nSignal.shouldShutdown(): bool\n```\nLock-free atomic check returning `true` once a shutdown signal was received.',
    'Signal.reset': '```syntra\nSignal.reset(): void\n```\nClears the shutdown signal flag.',
    'Mutex': '```syntra\nclass Mutex\n```\nGC-safe mutual exclusion lock (`new Mutex()`, `lock()`, `unlock()`, `tryLock()`).',
    'AtomicInt': '```syntra\nclass AtomicInt\n```\nLock-free 64-bit atomic integer (`new AtomicInt(initial)`, `load()`, `store(v)`, `fetchAdd(d)`, `fetchSub(d)`, `compareExchange(expected, desired)`).',
    'Crypto': '```syntra\nnamespace Crypto\n```\nConstant-time native cryptography (`sha256`, `sha512`, `hmacSha256`, `hmacSha512`, `pbkdf2Sha256`, `hkdfSha256`, `constantTimeEquals`, `aeadEncrypt`/`Decrypt`, `aesGcmEncrypt`/`Decrypt`, `ed25519Keypair`/`Sign`/`Verify`, `randomBytes`).',
    'Crypto.aeadEncrypt': '```syntra\nCrypto.aeadEncrypt(int[] key, int[] nonce, int[] plaintext, int[] aad): int[]\n```\nEncrypts with RFC 8439 ChaCha20-Poly1305 AEAD (returns ciphertext || 16-byte tag).',
    'Crypto.aesGcmEncrypt': '```syntra\nCrypto.aesGcmEncrypt(int[] key, int[] nonce, int[] plaintext, int[] aad): int[]\n```\nEncrypts with constant-time bitsliced AES-256-GCM AEAD (returns ciphertext || 16-byte tag).',
    'Crypto.ed25519Sign': '```syntra\nCrypto.ed25519Sign(int[] seed, int[] msg): int[]\n```\nSigns message bytes using RFC 8032 Ed25519.',
    'Crypto.ed25519Verify': '```syntra\nCrypto.ed25519Verify(int[] pubKey, int[] msg, int[] sig): bool\n```\nVerifies an RFC 8032 Ed25519 signature.',
    'Sqlite': '```syntra\nnamespace Sqlite\n```\nNative SQLite3 prepared-statement driver (`open`, `close`, `exec`, `prepare`, `bindInt`/`Float`/`Text`/`Blob`/`Null`, `step`, `columnInt`/`Float`/`Text`/`Blob`/`IsNull`, `reset`, `finalize`, `changes`, `lastInsertRowId`).',
    'TcpListener': '```syntra\nclass TcpListener\n```\nIPv4/IPv6 TCP & TLS server listener (`bind`, `bindTls`, `listen`, `listenTls`, `accept`, `acceptRaw`, `setNonBlocking`, `tryAccept`, `port`, `close`).',
    'TcpStream': '```syntra\nclass TcpStream\n```\nTCP/TLS/WebSocket network stream (`connect`, `connectTls`, `startTls`, `startTlsWithCa`, `acceptTls`, `setNonBlocking`, `tryReadBytes`, `tryWriteBytes`, `tryWrite`, `startAcceptTls`, `stepTlsHandshake`, `tlsPendingInterest`, `setReadTimeout`, `setWriteTimeout`, `peerAddr`, `localAddr`, `lastReadTimedOut`, `read`, `readBytes`, `write`, `writeBytes`, `readWsFrame`, `writeWsFrame`, `close`).',
    'IoPoller': '```syntra\nclass IoPoller\n```\nCross-platform OS non-blocking I/O multiplexer (`kqueue` on macOS, `epoll` on Linux, `iocp` on Windows): `new IoPoller()`, `backend()`, `registerListener`, `registerStream`, `modifyStream`, `deregisterListener`, `deregisterStream`, `poll(maxEvents, timeoutMs)`, `wake()`, `close()`.',
    'EventLoop': '```syntra\nclass EventLoop (import "event_loop")\n```\nNon-blocking event loop built on `IoPoller` with `onAccept`, `onReadable`, `onWritable`, `writeAsync`, `setTimeout`, `setInterval`, `clearTimer`, thread-safe `post`, `runOnce`, `run`, and `stop`.',
    'AsyncWebSocket': '```syntra\nclass AsyncWebSocket (import "web")\n```\nNon-blocking RFC 6455 WebSocket connection managed by `App.listenAsync`/`App.listenTlsAsync` with thread-safe `send`, `sendBytes`, `ping`, `pong`, `close`, `header`, `query`, and `queuedBytes`.',
    'WsCallbacks': '```syntra\nclass WsCallbacks (import "web")\n```\nFluent callback builder (`onOpen`, `onMessage`, `onBinary`, `onClose`, `onError`) for `App.wsAsync(path, callbacks)`.',
    'Json.parseArray': '```syntra\nJson.parseArray(string jsonStr): any[]\n```\nParses an RFC 8259 JSON array.',
    'Json.parseValue': '```syntra\nJson.parseValue(string jsonStr): any\n```\nParses any valid RFC 8259 JSON root value.',
    'System.secureRandomBytes': '```syntra\nSystem.secureRandomBytes(int len): int[]\n```\nGenerates `len` cryptographically secure random bytes from the OS CSPRNG.',

    // --- Json & Collections ---
    'Json': '```syntra\nnamespace Json\n```\nNative JSON parser and serializer.',
    'Json.stringify': '```syntra\nJson.stringify(any obj): string\n```\nSerializes a Syntra value into a JSON string.',
    'Json.parse': '```syntra\nJson.parse(string jsonStr): any\n```\nParses a JSON string into Syntra Map/Array/primitive values.',
    'Map': '```syntra\nclass Map<K, V>\n```\nHash map supporting `set(k, v)`, `get(k)`, `has(k)`, `delete(k)`, `remove(k)`, `len()`, `keys()`, `values()`, and `clear()`.',

    // --- Pure-Syntra Stdlib Modules ---
    'CliArgs': '```syntra\nclass CliArgs (import cli;)\n```\nTyped CLI flag, option, and positional argument parser (`CliArgs.parse(argv)`).',
    'CliArgs.parse': '```syntra\nCliArgs.parse(string[] argv): CliArgs\n```\nParses long/short flags, `--key=val` options, `--` terminator, and positional arguments.',
    'DateTime': '```syntra\nclass DateTime (import datetime;)\n```\nUTC calendar arithmetic, ISO-8601 parsing (`DateTime.parseIso`), formatting (`toIso`), and `DateTime.nowUtc()`.',
    'DateTime.nowUtc': '```syntra\nDateTime.nowUtc(): DateTime\n```\nReturns the current UTC timestamp as a `DateTime`.',
    'DateTime.fromEpochMs': '```syntra\nDateTime.fromEpochMs(int ms): DateTime\n```\nConstructs a UTC `DateTime` from Unix epoch milliseconds (supports pre-1970 negative timestamps).',
    'DateTime.parseIso': '```syntra\nDateTime.parseIso(string iso): DateTime\n```\nParses an ISO-8601 UTC timestamp (`YYYY-MM-DDTHH:MM:SSZ`).',
    'Regex': '```syntra\nclass Regex (import regex;)\n```\nLinear-time Thompson-NFA regular expression engine (`O(n * m)`, ReDoS-immune).',
    'Regex.compile': '```syntra\nRegex.compile(string pattern): Regex\n```\nCompiles a bounded regular expression pattern into a Thompson NFA.',
    'Crc32': '```syntra\nclass Crc32 (import compress;)\n```\nIEEE 802.3 CRC-32 checksum calculator (`computeBytes`, `computeString`, `toHex`).',
    'Adler32': '```syntra\nclass Adler32 (import compress;)\n```\nRFC 1950 Adler-32 rolling checksum calculator (`computeBytes`, `computeString`, `toHex`).',
    'LzCodec': '```syntra\nclass LzCodec (import compress;)\n```\nBounded LZ77 (`SLZ1`) codec with `maxOutputBytes` decompression-bomb cap and CRC-32 trailer verification.',
    'LzCodec.compressString': '```syntra\nLzCodec.compressString(string text): int[]\n```\nCompresses a UTF-8 string into an `SLZ1` byte array with CRC-32 trailer.',
    'LzCodec.decompressString': '```syntra\nLzCodec.decompressString(int[] compressed, int maxOutputBytes): string\n```\nDecompresses an `SLZ1` payload, enforcing `maxOutputBytes` and verifying the CRC-32 trailer.',

    // --- Concurrency Primitives ---
    'Task': '```syntra\nclass Task<T>\n```\nAsynchronous task handle (`Task.spawn(fn() { ... })`, `Task.sleep(ms)`, `task.join()`).',
    'Task.spawn': '```syntra\nTask.spawn(fn(): T action): Task\n```\nStarts the provided lambda on a separate OS thread. Use `ThreadPool` for bounded concurrency.',
    'Task.sleep': '```syntra\nTask.sleep(int ms): void\n```\nBlocks the current thread for `ms` milliseconds.',
    'Channel': '```syntra\nclass Channel<T>\n```\nThread-safe FIFO channel (`new Channel<T>(cap)`, `send`, `recv`, `trySend`, `tryRecv`, `Channel.select`, `close`).',
    'Channel.select': '```syntra\nChannel.select(Channel<any>[] channels): int\n```\nMultiplexes over channels, returning the ready index or `-1`.',
    'ThreadPool': '```syntra\nclass ThreadPool\n```\nBounded worker pool (`new ThreadPool(workers)`, `pool.submit(fn, [arg])`, `pool.shutdown()`, `pool.workers()`).',

    // --- HTTP & Web Subsystem ---
    'HttpRequest': '```syntra\nclass HttpRequest\n```\nHTTP request message containing method, path, headers, and body.',
    'HttpResponse': '```syntra\nclass HttpResponse\n```\nHTTP response message containing statusCode, statusText, headers, and body.',
    'HttpServer': '```syntra\nclass HttpServer\n```\nHTTP server with keep-alive support.',
    'HttpClient': '```syntra\nclass HttpClient\n```\nHTTP client supporting GET, POST, PUT, DELETE, PATCH, and OPTIONS requests.',
    'WebSocket': '```syntra\nclass WebSocket\n```\nRFC 6455 WebSocket connection handle.',
    'WebSocketHub': '```syntra\nclass WebSocketHub\n```\nMulti-client WebSocket connection hub supporting broadcast and client registry.',

    // --- Primitive Types ---
    'int': '`int` — 64-bit signed two\'s-complement integer.',
    'float': '`float` — 64-bit IEEE-754 double-precision floating-point number.',
    'bool': '`bool` — Boolean truth value (`true` or `false`).',
    'string': '`string` — Immutable UTF-8 string.',
    'void': '`void` — Absence of a return value.',
};

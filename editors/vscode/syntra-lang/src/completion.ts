/**
 * @fileoverview Syntra IntelliSense Autocompletion Provider.
 *
 * Provides context-aware completions for language keywords, standard library modules,
 * static member methods, type annotations, and Package.syn manifest configurations.
 *
 * @author Syntra Language Engineering Team
 * @version 0.1.0
 */

import * as vscode from 'vscode';
import { SyntraLspClient } from './client';
import { isManifestDocument, getManifestCompletions, getDependencyStaticMethods } from './manifest';

/**
 * Autocompletion provider for Syntra source files and package manifests.
 *
 * Combines dynamic LSP server completions with rich client-side static analysis
 * and standard library symbol catalogues.
 *
 * @since v0.1.0
 */
export class SyntraCompletionProvider implements vscode.CompletionItemProvider {
    private client: SyntraLspClient;

    constructor(client: SyntraLspClient) {
        this.client = client;
    }

    public async provideCompletionItems(
        document: vscode.TextDocument,
        position: vscode.Position,
        token: vscode.CancellationToken,
        context: vscode.CompletionContext
    ): Promise<vscode.CompletionItem[] | vscode.CompletionList> {
        const clientCompletionsEnabled = vscode.workspace
            .getConfiguration('syntra')
            .get<boolean>('intellisense.clientSideCompletions', true);
        const linePrefix = document.lineAt(position).text.substring(0, position.character);
        const trimmed = linePrefix.trim();

        // 1. Manifest Document IntelliSense (Package.syn)
        if (clientCompletionsEnabled && isManifestDocument(document)) {
            const manifestCompletions = getManifestCompletions(document, position, linePrefix);
            if (manifestCompletions.length > 0) {
                return manifestCompletions;
            }
        }

        // 2. Always query LSP server first when connected (including after '.' and ':')
        let lspItems: vscode.CompletionItem[] = [];
        if (this.client.isRunning()) {
            try {
                const res = await this.client.sendRequest(
                    'textDocument/completion',
                    {
                        textDocument: { uri: document.uri.toString() },
                        position: { line: position.line, character: position.character },
                    },
                    token
                );

                let rawItems: any[] = [];
                if (Array.isArray(res)) {
                    rawItems = res;
                } else if (res && Array.isArray(res.items)) {
                    rawItems = res.items;
                }

                lspItems = rawItems
                    .filter((item) => item && typeof item.label === 'string')
                    .map((item) => {
                        let kind = vscode.CompletionItemKind.Property;
                        if (typeof item.kind === 'number') {
                            kind = Math.max(0, item.kind - 1);
                        }
                        const ci = new vscode.CompletionItem(item.label, kind);
                        ci.detail = item.detail;
                        if (typeof item.insertText === 'string') {
                            ci.insertText = item.insertTextFormat === 2
                                ? new vscode.SnippetString(item.insertText)
                                : item.insertText;
                        }
                        if (item.documentation) {
                            ci.documentation = new vscode.MarkdownString(
                                typeof item.documentation === 'object'
                                    ? item.documentation.value
                                    : String(item.documentation)
                            );
                        }
                        return ci;
                    });
            } catch (_) {}
        }

        if (!clientCompletionsEnabled) {
            return lspItems;
        }

        // 3. Context-specific client-side completions merged with LSP results
        const isMemberAccess = /\.[A-Za-z0-9_]*$/.test(linePrefix);
        // When LSP resolved receiver-specific members (e.g. `hero.`, `this.`, `str.`),
        // return them directly without polluting with unrelated generic methods.
        if (isMemberAccess && lspItems.length > 0) {
            return lspItems;
        }

        let localItems: vscode.CompletionItem[];
        if (isMemberAccess) {
            localItems = this.getMemberAccessCompletions(linePrefix);
        } else if (linePrefix.endsWith(':') || trimmed.endsWith(':') || /:\s*$/.test(linePrefix)) {
            localItems = this.getTypeCompletions();
        } else {
            localItems = this.getAllLanguageCompletions();
        }

        const existingLabels = new Set(lspItems.map((i) => (typeof i.label === 'string' ? i.label : i.label.label)));
        const merged: vscode.CompletionItem[] = [...lspItems];
        for (const item of localItems) {
            const labelStr = typeof item.label === 'string' ? item.label : item.label.label;
            const baseName = labelStr.replace(/\([^)]*\)$/, '');
            if (!existingLabels.has(labelStr) && !existingLabels.has(baseName)) {
                merged.push(item);
            }
        }

        return merged;
    }

    private getMemberAccessCompletions(linePrefix: string): vscode.CompletionItem[] {
        const match = linePrefix.match(/([a-zA-Z0-9_]+)\.[a-zA-Z0-9_]*$/);
        const receiver = match ? match[1] : '';

        // Standard Modules & Phase 3 Native Built-ins
        if (receiver === 'System') {
            return this.getSystemMembers();
        } else if (receiver === 'Math') {
            return this.getMathMembers();
        } else if (receiver === 'File') {
            return this.getFileMembers();
        } else if (receiver === 'Dir') {
            return this.getDirMembers();
        } else if (receiver === 'Signal') {
            return this.getSignalMembers();
        } else if (receiver === 'Crypto') {
            return this.getCryptoMembers();
        } else if (receiver === 'Mutex') {
            return this.getMutexMembers();
        } else if (receiver === 'AtomicInt') {
            return this.getAtomicIntMembers();
        } else if (receiver === 'Sqlite') {
            return this.getSqliteMembers();
        } else if (receiver === 'TcpListener') {
            return this.getTcpListenerMembers();
        } else if (receiver === 'TcpStream') {
            return this.getTcpStreamMembers();
        } else if (receiver === 'Json') {
            return this.getJsonMembers();
        } else if (receiver === 'Task') {
            return this.getTaskMembers();
        } else if (receiver === 'Channel') {
            return this.getChannelMembers();
        } else if (receiver === 'ThreadPool') {
            return this.getThreadPoolMembers();
        } else if (receiver === 'CliArgs') {
            return this.getCliArgsMembers();
        } else if (receiver === 'DateTime') {
            return this.getDateTimeMembers();
        } else if (receiver === 'Regex') {
            return this.getRegexMembers();
        } else if (receiver === 'Crc32' || receiver === 'Adler32') {
            return this.getChecksumMembers();
        } else if (receiver === 'LzCodec') {
            return this.getLzCodecMembers();
        } else if (receiver === 'Dependency') {
            return getDependencyStaticMethods();
        }

        // Generic collection / string methods
        return [
            this.createMethod('length()', 'int', 'Returns the length or element count.', 'length()'),
            this.createMethod('push(item)', 'void', 'Appends an element to the array.', 'push(${1:item})'),
            this.createMethod('pop()', 'item', 'Removes and returns the last element.', 'pop()'),
            this.createMethod('get(key_or_index)', 'value', 'Retrieves value by index or map key.', 'get(${1:index})'),
            this.createMethod('set(key_or_index, value)', 'void', 'Sets value at index or map key.', 'set(${1:key}, ${2:val})'),
            this.createMethod('has(key)', 'bool', 'Checks if key exists in map or set.', 'has(${1:key})'),
            this.createMethod('delete(key)', 'bool', 'Deletes key from map.', 'delete(${1:key})'),
            this.createMethod('contains(item)', 'bool', 'Checks if item exists in collection or substring in string.', 'contains(${1:item})'),
            this.createMethod('keys()', 'string[]', 'Returns array of map keys.', 'keys()'),
            this.createMethod('values()', 'any[]', 'Returns array of map values.', 'values()'),
            this.createMethod('substring(start, end)', 'string', 'Returns substring from start to end index.', 'substring(${1:start}, ${2:end})'),
            this.createMethod('toUpper()', 'string', 'Converts string to uppercase.', 'toUpper()'),
            this.createMethod('toLower()', 'string', 'Converts string to lowercase.', 'toLower()'),
            this.createMethod('trim()', 'string', 'Trims whitespace from both ends.', 'trim()'),
            this.createMethod('split(delim)', 'string[]', 'Splits string by delimiter.', 'split(${1:delim})'),
            this.createMethod('send(msg)', 'void', 'Sends message through channel.', 'send(${1:msg})'),
            this.createMethod('recv()', 'msg', 'Receives message from channel.', 'recv()'),
            this.createMethod('join()', 'result', 'Awaits task completion and returns result.', 'join()'),
            this.createMethod('isDone()', 'bool', 'Returns true if task execution has finished.', 'isDone()'),
        ];
    }

    private getSystemMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('println(msg)', 'void', 'Prints message to standard output with trailing newline.', 'println(${1:"message"});'),
            this.createMethod('print(msg)', 'void', 'Prints message to standard output without newline.', 'print(${1:"message"});'),
            this.createMethod('args()', 'string[]', 'Returns CLI command-line arguments.', 'args()'),
            this.createMethod('exit(code)', 'void', 'Terminates the process with exit code.', 'exit(${1:0});'),
            this.createMethod('timeMs()', 'int', 'Returns current Unix epoch time in milliseconds.', 'timeMs()'),
            this.createMethod('monotonicMs()', 'int', 'Returns milliseconds from a monotonic clock origin.', 'monotonicMs()'),
            this.createMethod('getEnv(key)', 'string', 'Reads an environment variable value.', 'getEnv(${1:"VAR_NAME"})'),
            this.createMethod('arch()', 'string', 'Returns the host CPU architecture string.', 'arch()'),
            this.createMethod('secureRandomBytes(len)', 'int[]', 'Generates CSPRNG random bytes from OS entropy.', 'secureRandomBytes(${1:32})'),
        ];
    }

    private getMathMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('sqrt(x)', 'float', 'Computes the square root of x.', 'sqrt(${1:x})'),
            this.createMethod('pow(base, exp)', 'float', 'Computes base raised to power exp.', 'pow(${1:base}, ${2:exp})'),
            this.createMethod('abs(x)', 'float', 'Returns absolute value of x.', 'abs(${1:x})'),
            this.createMethod('min(a, b)', 'number', 'Returns the smaller of two numbers.', 'min(${1:a}, ${2:b})'),
            this.createMethod('max(a, b)', 'number', 'Returns the greater of two numbers.', 'max(${1:a}, ${2:b})'),
            this.createMethod('floor(x)', 'int', 'Rounds down to nearest integer.', 'floor(${1:x})'),
            this.createMethod('ceil(x)', 'int', 'Rounds up to nearest integer.', 'ceil(${1:x})'),
            this.createMethod('sin(x)', 'float', 'Computes sine of angle in radians.', 'sin(${1:x})'),
            this.createMethod('cos(x)', 'float', 'Computes cosine of angle in radians.', 'cos(${1:x})'),
            this.createMethod('tan(x)', 'float', 'Computes tangent of angle in radians.', 'tan(${1:x})'),
            this.createProperty('PI', 'float', 'The mathematical constant π ≈ 3.141592653589793'),
            this.createProperty('E', 'float', 'Euler\'s number e ≈ 2.718281828459045'),
        ];
    }

    private getFileMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('readText(path)', 'string', 'Reads entire file into a UTF-8 string; runtime errors are catchable.', 'readText(${1:"path/to/file"})'),
            this.createMethod('writeText(path, content)', 'bool', 'Writes string content to target file path.', 'writeText(${1:"path/to/file"}, ${2:content})'),
            this.createMethod('appendText(path, content)', 'bool', 'Appends string content to target file path.', 'appendText(${1:"path/to/file"}, ${2:content})'),
            this.createMethod('readBytes(path)', 'int[]', 'Reads binary file contents as a byte array (up to 64 MiB).', 'readBytes(${1:"path/to/file"})'),
            this.createMethod('writeBytes(path, data)', 'bool', 'Writes raw bytes to target file path.', 'writeBytes(${1:"path/to/file"}, ${2:bytes})'),
            this.createMethod('exists(path)', 'bool', 'Checks if target file exists.', 'exists(${1:"path/to/file"})'),
            this.createMethod('isFile(path)', 'bool', 'Returns true if path is a regular file.', 'isFile(${1:"path/to/file"})'),
            this.createMethod('isDir(path)', 'bool', 'Returns true if path is a directory.', 'isDir(${1:"path/to/dir"})'),
            this.createMethod('delete(path)', 'bool', 'Deletes file at path.', 'delete(${1:"path/to/file"})'),
            this.createMethod('size(path)', 'int', 'Returns file size in bytes, or -1 if missing.', 'size(${1:"path/to/file"})'),
            this.createMethod('modifiedMs(path)', 'int', 'Returns file modification timestamp in Unix epoch ms.', 'modifiedMs(${1:"path/to/file"})'),
            this.createMethod('readLines(path)', 'string[]', 'Reads file and splits into lines.', 'readLines(${1:"path/to/file"})'),
            this.createMethod('canonicalPath(path)', 'string', 'Resolves canonical absolute filesystem path.', 'canonicalPath(${1:"path/to/file"})'),
        ];
    }

    private getDirMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('exists(path)', 'bool', 'Checks if directory exists.', 'exists(${1:"path/to/dir"})'),
            this.createMethod('create(path)', 'bool', 'Creates directory and any missing parent directories.', 'create(${1:"path/to/dir"})'),
            this.createMethod('list(path)', 'string[]', 'Lists sorted directory entry names (excluding . and ..).', 'list(${1:"path/to/dir"})'),
            this.createMethod('remove(path)', 'bool', 'Removes directory at path.', 'remove(${1:"path/to/dir"})'),
        ];
    }

    private getSignalMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('trapShutdown()', 'void', 'Installs async-signal-safe SIGINT/SIGTERM shutdown handler.', 'trapShutdown()'),
            this.createMethod('shouldShutdown()', 'bool', 'Lock-free check whether SIGINT or SIGTERM was received.', 'shouldShutdown()'),
            this.createMethod('reset()', 'void', 'Resets the shutdown signal flag.', 'reset()'),
        ];
    }

    private getMutexMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('lock()', 'void', 'Acquires the mutual exclusion lock (STW-GC safe).', 'lock()'),
            this.createMethod('unlock()', 'void', 'Releases the mutual exclusion lock.', 'unlock()'),
            this.createMethod('tryLock()', 'bool', 'Attempts to acquire the lock without blocking.', 'tryLock()'),
        ];
    }

    private getAtomicIntMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('load()', 'int', 'Atomically loads the 64-bit integer value.', 'load()'),
            this.createMethod('store(val)', 'void', 'Atomically stores a 64-bit integer value.', 'store(${1:val})'),
            this.createMethod('fetchAdd(delta)', 'int', 'Atomically adds delta and returns the previous value.', 'fetchAdd(${1:1})'),
            this.createMethod('fetchSub(delta)', 'int', 'Atomically subtracts delta and returns the previous value.', 'fetchSub(${1:1})'),
            this.createMethod('compareExchange(expected, desired)', 'bool', 'Atomically updates value if equal to expected.', 'compareExchange(${1:expected}, ${2:desired})'),
        ];
    }

    private getCryptoMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('sha256(text)', 'string', 'Computes 64-char lowercase SHA-256 hex digest.', 'sha256(${1:text})'),
            this.createMethod('sha256Bytes(data)', 'int[]', 'Computes raw 32-byte SHA-256 digest.', 'sha256Bytes(${1:data})'),
            this.createMethod('sha512(text)', 'string', 'Computes 128-char lowercase SHA-512 hex digest.', 'sha512(${1:text})'),
            this.createMethod('sha512Bytes(data)', 'int[]', 'Computes raw 64-byte SHA-512 digest.', 'sha512Bytes(${1:data})'),
            this.createMethod('hmacSha256(key, msg)', 'string', 'Computes HMAC-SHA256 lowercase hex MAC.', 'hmacSha256(${1:key}, ${2:msg})'),
            this.createMethod('hmacSha256Bytes(key, msg)', 'int[]', 'Computes raw 32-byte HMAC-SHA256 MAC.', 'hmacSha256Bytes(${1:key}, ${2:msg})'),
            this.createMethod('hmacSha512(key, msg)', 'string', 'Computes HMAC-SHA512 lowercase hex MAC.', 'hmacSha512(${1:key}, ${2:msg})'),
            this.createMethod('pbkdf2Sha256(password, salt, iterations, dkLen)', 'int[]', 'Derives key bytes using PBKDF2-HMAC-SHA256.', 'pbkdf2Sha256(${1:password}, ${2:salt}, ${3:100000}, ${4:32})'),
            this.createMethod('hkdfSha256(ikm, salt, info, outLen)', 'int[]', 'Derives key bytes using RFC 5869 HKDF-SHA256.', 'hkdfSha256(${1:ikm}, ${2:salt}, ${3:info}, ${4:32})'),
            this.createMethod('constantTimeEquals(a, b)', 'bool', 'Constant-time byte/string equality comparison.', 'constantTimeEquals(${1:a}, ${2:b})'),
            this.createMethod('aeadEncrypt(key, nonce, plaintext, aad)', 'int[]', 'Encrypts using RFC 8439 ChaCha20-Poly1305 AEAD.', 'aeadEncrypt(${1:key}, ${2:nonce}, ${3:plaintext}, ${4:aad})'),
            this.createMethod('aeadDecrypt(key, nonce, ctAndTag, aad)', 'int[]', 'Authenticates & decrypts ChaCha20-Poly1305 AEAD.', 'aeadDecrypt(${1:key}, ${2:nonce}, ${3:ctAndTag}, ${4:aad})'),
            this.createMethod('aesGcmEncrypt(key, nonce, plaintext, aad)', 'int[]', 'Encrypts using constant-time AES-256-GCM AEAD.', 'aesGcmEncrypt(${1:key}, ${2:nonce}, ${3:plaintext}, ${4:aad})'),
            this.createMethod('aesGcmDecrypt(key, nonce, ctAndTag, aad)', 'int[]', 'Authenticates & decrypts constant-time AES-256-GCM AEAD.', 'aesGcmDecrypt(${1:key}, ${2:nonce}, ${3:ctAndTag}, ${4:aad})'),
            this.createMethod('ed25519Keypair(seed)', 'int[]', 'Derives 32-byte Ed25519 public key from 32-byte seed.', 'ed25519Keypair(${1:seed})'),
            this.createMethod('ed25519Sign(seed, msg)', 'int[]', 'Signs message bytes with RFC 8032 Ed25519.', 'ed25519Sign(${1:seed}, ${2:msg})'),
            this.createMethod('ed25519Verify(pubKey, msg, sig)', 'bool', 'Verifies RFC 8032 Ed25519 signature.', 'ed25519Verify(${1:pubKey}, ${2:msg}, ${3:sig})'),
            this.createMethod('randomBytes(len)', 'int[]', 'Generates CSPRNG random bytes.', 'randomBytes(${1:32})'),
        ];
    }

    private getSqliteMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('open(path)', 'int', 'Opens SQLite3 database handle.', 'open(${1:":memory:"})'),
            this.createMethod('close(db)', 'void', 'Closes SQLite3 database handle.', 'close(${1:db})'),
            this.createMethod('exec(db, sql)', 'bool', 'Executes SQL statement(s).', 'exec(${1:db}, ${2:sql})'),
            this.createMethod('prepare(db, sql)', 'int', 'Prepares parameterized SQL statement.', 'prepare(${1:db}, ${2:sql})'),
            this.createMethod('bindInt(stmt, idx, val)', 'bool', 'Binds 64-bit int to 1-based parameter index.', 'bindInt(${1:stmt}, ${2:1}, ${3:val})'),
            this.createMethod('bindFloat(stmt, idx, val)', 'bool', 'Binds 64-bit float to 1-based parameter index.', 'bindFloat(${1:stmt}, ${2:1}, ${3:val})'),
            this.createMethod('bindText(stmt, idx, val)', 'bool', 'Binds UTF-8 text to 1-based parameter index.', 'bindText(${1:stmt}, ${2:1}, ${3:val})'),
            this.createMethod('bindBlob(stmt, idx, bytes)', 'bool', 'Binds binary BLOB byte array to 1-based parameter index.', 'bindBlob(${1:stmt}, ${2:1}, ${3:bytes})'),
            this.createMethod('bindNull(stmt, idx)', 'bool', 'Binds SQL NULL to 1-based parameter index.', 'bindNull(${1:stmt}, ${2:1})'),
            this.createMethod('step(stmt)', 'int', 'Steps prepared statement (100=ROW, 101=DONE).', 'step(${1:stmt})'),
            this.createMethod('columnInt(stmt, col)', 'int', 'Reads integer column value.', 'columnInt(${1:stmt}, ${2:0})'),
            this.createMethod('columnFloat(stmt, col)', 'float', 'Reads float column value.', 'columnFloat(${1:stmt}, ${2:0})'),
            this.createMethod('columnText(stmt, col)', 'string', 'Reads UTF-8 text column value.', 'columnText(${1:stmt}, ${2:0})'),
            this.createMethod('columnBlob(stmt, col)', 'int[]', 'Reads binary BLOB column as byte array.', 'columnBlob(${1:stmt}, ${2:0})'),
            this.createMethod('columnIsNull(stmt, col)', 'bool', 'Returns true if column is SQL NULL.', 'columnIsNull(${1:stmt}, ${2:0})'),
            this.createMethod('columnCount(stmt)', 'int', 'Returns number of result columns.', 'columnCount(${1:stmt})'),
            this.createMethod('columnName(stmt, col)', 'string', 'Returns result column name.', 'columnName(${1:stmt}, ${2:0})'),
            this.createMethod('reset(stmt)', 'void', 'Resets prepared statement for reuse.', 'reset(${1:stmt})'),
            this.createMethod('finalize(stmt)', 'void', 'Finalizes and frees prepared statement.', 'finalize(${1:stmt})'),
            this.createMethod('changes(db)', 'int', 'Returns rows modified by last statement.', 'changes(${1:db})'),
            this.createMethod('lastInsertRowId(db)', 'int', 'Returns rowid of most recent INSERT.', 'lastInsertRowId(${1:db})'),
        ];
    }

    private getTcpListenerMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('bind(host, port)', 'TcpListener', 'Binds IPv4/IPv6 TCP listener on host:port.', 'bind(${1:"127.0.0.1"}, ${2:8080})'),
            this.createMethod('bindTls(host, port, certPem, keyPem)', 'TcpListener', 'Binds IPv4/IPv6 TLS listener.', 'bindTls(${1:"127.0.0.1"}, ${2:8443}, ${3:certPem}, ${4:keyPem})'),
            this.createMethod('listen(port)', 'TcpListener', 'Binds TCP listener on port.', 'listen(${1:8080})'),
            this.createMethod('listenTls(port, certPem, keyPem)', 'TcpListener', 'Binds TLS listener on port.', 'listenTls(${1:8443}, ${2:certPem}, ${3:keyPem})'),
            this.createMethod('accept()', 'TcpStream', 'Accepts an incoming connection.', 'accept()'),
            this.createMethod('acceptRaw()', 'TcpStream', 'Accepts raw TCP socket before worker-thread TLS handshake.', 'acceptRaw()'),
            this.createMethod('close()', 'void', 'Closes the listener socket.', 'close()'),
        ];
    }

    private getTcpStreamMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('connect(host, port)', 'TcpStream', 'Opens a TCP connection to host:port.', 'connect(${1:"127.0.0.1"}, ${2:80})'),
            this.createMethod('connectTls(host, port)', 'TcpStream', 'Opens a verified TLS connection to host:port.', 'connectTls(${1:"example.com"}, ${2:443})'),
            this.createMethod('startTls(host)', 'bool', 'Upgrades stream to verified TLS.', 'startTls(${1:host})'),
            this.createMethod('startTlsWithCa(host, caPem)', 'bool', 'Upgrades stream to TLS verified against custom CA PEM.', 'startTlsWithCa(${1:host}, ${2:caPem})'),
            this.createMethod('acceptTls(certPem, keyPem)', 'bool', 'Performs server-side TLS handshake on accepted socket.', 'acceptTls(${1:certPem}, ${2:keyPem})'),
            this.createMethod('setReadTimeout(ms)', 'void', 'Configures socket read timeout in milliseconds (0 disables).', 'setReadTimeout(${1:5000})'),
            this.createMethod('setWriteTimeout(ms)', 'void', 'Configures socket write timeout in milliseconds (0 disables).', 'setWriteTimeout(${1:5000})'),
            this.createMethod('peerAddr()', 'string', 'Returns remote peer IP:port address.', 'peerAddr()'),
            this.createMethod('localAddr()', 'string', 'Returns local bound IP:port address.', 'localAddr()'),
            this.createMethod('lastReadTimedOut()', 'bool', 'Returns true if the last read timed out (vs clean EOF).', 'lastReadTimedOut()'),
            this.createMethod('read(maxBytes)', 'string', 'Reads up to maxBytes UTF-8 string bytes.', 'read(${1:4096})'),
            this.createMethod('readBytes(maxBytes)', 'int[]', 'Reads up to maxBytes raw binary bytes.', 'readBytes(${1:4096})'),
            this.createMethod('write(text)', 'int', 'Writes UTF-8 text to socket.', 'write(${1:data})'),
            this.createMethod('writeBytes(data)', 'int', 'Writes raw binary bytes to socket.', 'writeBytes(${1:bytes})'),
            this.createMethod('readWsFrame()', 'string', 'Reads an RFC 6455 WebSocket frame.', 'readWsFrame()'),
            this.createMethod('writeWsFrame(opcode, payload)', 'bool', 'Writes an RFC 6455 WebSocket frame.', 'writeWsFrame(${1:1}, ${2:payload})'),
            this.createMethod('close()', 'void', 'Closes the socket stream.', 'close()'),
        ];
    }

    private getJsonMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('stringify(obj)', 'string', 'Serializes object or array into RFC 8259 JSON string.', 'stringify(${1:object})'),
            this.createMethod('parse(str)', 'any', 'Parses JSON string into Syntra Map/Array/primitive value.', 'parse(${1:json_string})'),
            this.createMethod('parseObject(str)', 'Map<string, any>', 'Parses a JSON object strictly into a Map.', 'parseObject(${1:json_string})'),
            this.createMethod('parseArray(str)', 'any[]', 'Parses a JSON array strictly into an Array.', 'parseArray(${1:json_string})'),
            this.createMethod('parseValue(str)', 'any', 'Parses any valid RFC 8259 JSON root value.', 'parseValue(${1:json_string})'),
        ];
    }

    private getTaskMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('spawn(func)', 'Task', 'Starts a task on a separate OS thread; each task creates a thread.', 'spawn(() => {\n\t$0\n})'),
            this.createMethod('sleep(ms)', 'void', 'Blocks the current thread for the specified milliseconds.', 'sleep(${1:100})'),
        ];
    }

    private getChannelMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('select(channels)', 'int', 'Multiplexes across channels, returning ready channel index or -1.', 'select([${1:ch1}, ${2:ch2}])'),
        ];
    }

    private getThreadPoolMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('submit(fn, arg)', 'Task', 'Submits a job to the bounded worker pool.', 'submit(${1:workerFn}, ${2:arg})'),
            this.createMethod('trySubmit(fn, arg)', 'bool', 'Attempts non-blocking job admission; returns false if saturated.', 'trySubmit(${1:workerFn}, ${2:arg})'),
            this.createMethod('shutdown()', 'void', 'Gracefully shuts down the worker pool.', 'shutdown()'),
            this.createMethod('workers()', 'int', 'Returns the configured worker count.', 'workers()'),
        ];
    }

    private getCliArgsMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('parse(argv)', 'CliArgs', 'Parses CLI flags, options, and positionals.', 'parse(${1:System.args()})'),
        ];
    }

    private getDateTimeMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('nowUtc()', 'DateTime', 'Returns current UTC DateTime.', 'nowUtc()'),
            this.createMethod('fromEpochMs(ms)', 'DateTime', 'Creates a UTC DateTime from epoch milliseconds.', 'fromEpochMs(${1:ms})'),
            this.createMethod('parseIso(iso)', 'DateTime', 'Parses an ISO-8601 UTC timestamp.', 'parseIso(${1:"2026-01-01T00:00:00Z"})'),
        ];
    }

    private getRegexMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('compile(pattern)', 'Regex', 'Compiles a linear-time Thompson-NFA regular expression.', 'compile(${1:"[a-z]+"})'),
        ];
    }

    private getChecksumMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('computeString(text)', 'int', 'Computes 32-bit checksum over UTF-8 string.', 'computeString(${1:text})'),
            this.createMethod('computeBytes(data)', 'int', 'Computes 32-bit checksum over byte array.', 'computeBytes(${1:data})'),
            this.createMethod('toHex(val)', 'string', 'Formats 32-bit checksum as 8 lowercase hex chars.', 'toHex(${1:val})'),
        ];
    }

    private getLzCodecMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('compressString(text)', 'int[]', 'Compresses UTF-8 string into an SLZ1 frame.', 'compressString(${1:text})'),
            this.createMethod('decompressString(data, maxBytes)', 'string', 'Decompresses an SLZ1 frame with maxOutputBytes cap.', 'decompressString(${1:data}, ${2:65536})'),
            this.createMethod('compressBytes(data)', 'int[]', 'Compresses byte array into an SLZ1 frame.', 'compressBytes(${1:data})'),
            this.createMethod('decompressBytes(data, maxBytes)', 'int[]', 'Decompresses an SLZ1 byte frame with maxOutputBytes cap.', 'decompressBytes(${1:data}, ${2:65536})'),
        ];
    }

    private getTypeCompletions(): vscode.CompletionItem[] {
        const types = [
            { name: 'int', desc: '64-bit signed integer' },
            { name: 'float', desc: '64-bit IEEE-754 floating-point number' },
            { name: 'bool', desc: 'Boolean value (true or false)' },
            { name: 'string', desc: 'UTF-8 string' },
            { name: 'void', desc: 'Unit / void return type' },
            { name: 'Array<T>', desc: 'Generic dynamically sized array', snippet: 'Array<${1:int}>' },
            { name: 'Map<K, V>', desc: 'Generic hash map key-value store', snippet: 'Map<${1:string}, ${2:any}>' },
            { name: 'Task<T>', desc: 'Asynchronous task continuation handle', snippet: 'Task<${1:void}>' },
            { name: 'Channel<T>', desc: 'Synchronization FIFO channel', snippet: 'Channel<${1:string}>' },
            { name: 'ThreadPool', desc: 'Bounded multi-worker concurrency pool' },
            { name: 'Mutex', desc: 'GC-safe mutual exclusion lock' },
            { name: 'AtomicInt', desc: 'Lock-free 64-bit atomic integer' },
            { name: 'TcpListener', desc: 'IPv4/IPv6 TCP & TLS server listener' },
            { name: 'TcpStream', desc: 'TCP, TLS, and WebSocket stream' },
        ];

        return types.map((t) => {
            const item = new vscode.CompletionItem(t.name, vscode.CompletionItemKind.TypeParameter);
            item.detail = t.desc;
            if (t.snippet) {
                item.insertText = new vscode.SnippetString(t.snippet);
            }
            return item;
        });
    }

    private getAllLanguageCompletions(): vscode.CompletionItem[] {
        const items: vscode.CompletionItem[] = [];

        // 1. Keywords & Structural Declarations (strictly valid Syntra syntax)
        items.push(
            this.createSnippet('func', 'Function declaration with typed return', 'func ${1:name}(${2:params}): ${3:void} {\n\t$0\n}', vscode.CompletionItemKind.Keyword),
            this.createSnippet('fn', 'Function declaration (short syntax)', 'fn ${1:name}(${2:params}): ${3:void} {\n\t$0\n}', vscode.CompletionItemKind.Keyword),
            this.createSnippet('class', 'Class declaration with constructor', 'class ${1:ClassName} {\n\tpublic ${2:int} ${3:id};\n\n\tnew(${2:int} ${3:id}) {\n\t\tthis.${3:id} = ${3:id};\n\t}\n\n\t$0\n}', vscode.CompletionItemKind.Class),
            this.createSnippet('interface', 'Interface contract declaration', 'interface ${1:InterfaceName} {\n\tfunc ${2:method_name}(${3:params}): ${4:void};\n}', vscode.CompletionItemKind.Interface),
            this.createSnippet('new', 'Instantiate new class instance', 'new ${1:ClassName}(${2:args})', vscode.CompletionItemKind.Keyword),
            this.createSnippet('if', 'Conditional branch', 'if (${1:condition}) {\n\t$0\n}', vscode.CompletionItemKind.Keyword),
            this.createSnippet('if else', 'Conditional if-else branch', 'if (${1:condition}) {\n\t$1\n} else {\n\t$0\n}', vscode.CompletionItemKind.Keyword),
            this.createSnippet('while', 'While loop', 'while (${1:condition}) {\n\t$0\n}', vscode.CompletionItemKind.Keyword),
            this.createSnippet('for in', 'For-in iteration loop', 'for (${1:item} in ${2:collection}) {\n\t$0\n}', vscode.CompletionItemKind.Keyword),
            this.createSnippet('for loop', 'C-style counted loop', 'for (int ${1:i} = 0; ${1:i} < ${2:10}; ${1:i} = ${1:i} + 1) {\n\t$0\n}', vscode.CompletionItemKind.Keyword),
            this.createSnippet('try catch', 'Try-catch exception handling block', 'try {\n\t$1\n} catch (${2:err}) {\n\t$0\n}', vscode.CompletionItemKind.Keyword),
            this.createSnippet('select', 'Concurrent channel select call', 'int ${1:ready} = Channel.select([${2:ch1}, ${3:ch2}]);', vscode.CompletionItemKind.Keyword),
            this.createSnippet('async func', 'Asynchronous task function', 'async func ${1:name}(): Task<${2:void}> {\n\t$0\n}', vscode.CompletionItemKind.Keyword),
            this.createSnippet('await', 'Await async task completion', 'await ${1:task}', vscode.CompletionItemKind.Keyword),
            this.createSnippet('return', 'Return statement', 'return ${1:value};', vscode.CompletionItemKind.Keyword),
            this.createSnippet('const', 'Constant definition', 'const ${1:int} ${2:NAME} = ${3:value};', vscode.CompletionItemKind.Keyword),
            this.createSnippet('import', 'Import module', 'import ${1:module};', vscode.CompletionItemKind.Keyword),
            this.createSnippet('namespace', 'Namespace container block', 'namespace ${1:NamespaceName} {\n\t$0\n}', vscode.CompletionItemKind.Module),
            this.createKeyword('implements', 'Implements interface contract'),
            this.createKeyword('extends', 'Extends superclass'),
            this.createKeyword('override', 'Overrides superclass method'),
            this.createKeyword('super', 'Superclass reference'),
            this.createKeyword('extern', 'Native C FFI declaration'),
            this.createKeyword('public', 'Public visibility modifier'),
            this.createKeyword('private', 'Private visibility modifier'),
            this.createKeyword('static', 'Static member modifier'),
            this.createKeyword('this', 'Current instance reference'),
            this.createKeyword('throw', 'Throw runtime exception'),
            this.createKeyword('true', 'Boolean literal true'),
            this.createKeyword('false', 'Boolean literal false')
        );

        // 2. Types
        items.push(...this.getTypeCompletions());

        // 3. Built-in Global Functions & Standard Library Modules
        items.push(
            this.createSnippet('println', 'Print value to stdout with newline', 'println(${1:"message"});', vscode.CompletionItemKind.Function),
            this.createSnippet('print', 'Print value to stdout without newline', 'print(${1:"message"});', vscode.CompletionItemKind.Function),
            this.createSnippet('readln', 'Read a line from stdin', 'readln()', vscode.CompletionItemKind.Function),
            this.createSnippet('abs', 'Absolute value of a number', 'abs(${1:x})', vscode.CompletionItemKind.Function),
            this.createModule('System', 'Operating system, I/O, process, and CLI argument interfaces'),
            this.createModule('Math', 'Mathematical operations, trigonometrics, and constants'),
            this.createModule('File', 'File system read, write, binary I/O, and metadata APIs'),
            this.createModule('Dir', 'Directory creation, listing, existence, and removal APIs'),
            this.createModule('Signal', 'Async-signal-safe SIGINT/SIGTERM graceful shutdown APIs'),
            this.createModule('Crypto', 'Constant-time native AEAD, Ed25519, HKDF, PBKDF2, SHA-256/512'),
            this.createModule('Mutex', 'GC-safe mutual exclusion lock primitive'),
            this.createModule('AtomicInt', 'Lock-free 64-bit atomic integer primitive'),
            this.createModule('Sqlite', 'Native parameterized SQLite3 database driver'),
            this.createModule('TcpListener', 'IPv4/IPv6 TCP and TLS server socket listener'),
            this.createModule('TcpStream', 'TCP, TLS, and RFC 6455 WebSocket stream'),
            this.createModule('Json', 'RFC 8259 JSON serialization and parsing engine'),
            this.createModule('Task', 'Asynchronous concurrent execution task manager'),
            this.createModule('Channel', 'Bounded/unbounded FIFO concurrency channel primitive'),
            this.createModule('ThreadPool', 'Bounded thread pool concurrency executor'),
            this.createModule('CliArgs', 'Typed CLI flag & option parser (import cli;)'),
            this.createModule('DateTime', 'UTC calendar & ISO-8601 datetime library (import datetime;)'),
            this.createModule('Regex', 'Linear-time Thompson-NFA regular expression engine (import regex;)'),
            this.createModule('Crc32', 'IEEE 802.3 CRC-32 checksum calculator (import compress;)'),
            this.createModule('Adler32', 'RFC 1950 Adler-32 rolling checksum (import compress;)'),
            this.createModule('LzCodec', 'Bounded SLZ1 LZ77 stream codec with bomb protection (import compress;)'),
            this.createModule('Dependency', 'Package manifest dependency constructor module (Package.syn)')
        );

        return items;
    }

    private createMethod(label: string, returnType: string, doc: string, snippet: string): vscode.CompletionItem {
        const item = new vscode.CompletionItem(label, vscode.CompletionItemKind.Method);
        item.detail = `(method) ${label}: ${returnType}`;
        item.documentation = new vscode.MarkdownString(doc);
        item.insertText = new vscode.SnippetString(snippet);
        return item;
    }

    private createProperty(label: string, type: string, doc: string): vscode.CompletionItem {
        const item = new vscode.CompletionItem(label, vscode.CompletionItemKind.Property);
        item.detail = `(property) ${label}: ${type}`;
        item.documentation = new vscode.MarkdownString(doc);
        return item;
    }

    private createSnippet(label: string, detail: string, snippet: string, kind: vscode.CompletionItemKind): vscode.CompletionItem {
        const item = new vscode.CompletionItem(label, kind);
        item.detail = detail;
        item.insertText = new vscode.SnippetString(snippet);
        return item;
    }

    private createKeyword(label: string, detail: string): vscode.CompletionItem {
        const item = new vscode.CompletionItem(label, vscode.CompletionItemKind.Keyword);
        item.detail = detail;
        return item;
    }

    private createModule(label: string, detail: string): vscode.CompletionItem {
        const item = new vscode.CompletionItem(label, vscode.CompletionItemKind.Module);
        item.detail = `module ${label}`;
        item.documentation = new vscode.MarkdownString(detail);
        return item;
    }
}

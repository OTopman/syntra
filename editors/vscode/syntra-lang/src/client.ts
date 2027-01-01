/**
 * @fileoverview Syntra Language Server Protocol (LSP) Client.
 *
 * Spawns and manages the lifecycle of the background `syn lsp` JSON-RPC process,
 * framing communication via `Content-Length` headers, draining stderr cleanly,
 * synchronizing incremental document states, handling request timeouts and cancellation,
 * and dispatching diagnostics to VS Code's editor surface.
 *
 * @author Syntra Language Engineering Team
 * @version 0.2.0
 */

import * as vscode from 'vscode';
import { spawn, ChildProcess } from 'child_process';
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { TextDecoder } from 'util';

const MAX_LSP_HEADER_BYTES = 8192;
const MAX_LSP_BODY_BYTES = 8 * 1024 * 1024;
const REQUEST_TIMEOUT_MS = 10_000;
const MAX_RESTARTS_PER_WINDOW = 3;
const RESTART_WINDOW_MS = 60_000;
const LSP_UTF8_DECODER = new TextDecoder('utf-8', { fatal: true });

interface PendingRequest {
    resolve: (res: any) => void;
    reject: (err: any) => void;
    timer: NodeJS.Timeout;
    cancelSub?: vscode.Disposable;
}

/**
 * Resolves a configured or candidate path to an executable `syn` binary.
 * If `candidatePath` points to a directory (e.g. `~/.syntra/bin`), automatically probes
 * `<dir>/syn` (or `<dir>/syn.exe` on Windows) so directory paths never fail with `EACCES`.
 * Returns `null` if the path does not resolve to an executable regular file.
 */
export function resolveExecutableCandidate(
    candidatePath: string,
    exeName = process.platform === 'win32' ? 'syn.exe' : 'syn'
): string | null {
    let trimmed = candidatePath.trim();
    if (
        (trimmed.startsWith('"') && trimmed.endsWith('"')) ||
        (trimmed.startsWith("'") && trimmed.endsWith("'"))
    ) {
        trimmed = trimmed.slice(1, -1).trim();
    }
    if (!trimmed) {
        return null;
    }

    const expanded =
        trimmed === '~' || trimmed.startsWith('~/') || trimmed.startsWith('~\\')
            ? path.join(os.homedir(), trimmed.slice(1))
            : trimmed;

    let resolved = expanded;
    try {
        const stat = fs.statSync(resolved);
        if (stat.isDirectory()) {
            resolved = path.join(resolved, exeName);
        }
    } catch (_) {
        return null;
    }

    try {
        const fileStat = fs.statSync(resolved);
        if (!fileStat.isFile()) {
            return null;
        }
        if (process.platform !== 'win32') {
            fs.accessSync(resolved, fs.constants.X_OK);
        }
        return resolved;
    } catch (_) {
        return null;
    }
}

export class SyntraLspClient implements vscode.Disposable {
    private clientProcess: ChildProcess | null = null;
    private diagnosticCollection: vscode.DiagnosticCollection;
    private outputChannel: vscode.OutputChannel;
    private messageId = 1;
    private pendingRequests = new Map<number, PendingRequest>();
    private buffer = Buffer.alloc(0);
    private syncedUris = new Set<string>();
    private initialized = false;
    private readyPromise: Promise<void> | null = null;
    private stoppingIntentionally = false;
    private restartTimestamps: number[] = [];
    private restartTimer: NodeJS.Timeout | null = null;
    private onStatusChangeEmitter = new vscode.EventEmitter<boolean>();

    /** Event triggered whenever the LSP server process status transitions between ready and offline. */
    public readonly onStatusChange = this.onStatusChangeEmitter.event;

    constructor(_context: vscode.ExtensionContext, diagnosticCollection: vscode.DiagnosticCollection) {
        this.diagnosticCollection = diagnosticCollection;
        this.outputChannel = vscode.window.createOutputChannel('Syntra Language Server');
    }

    public getOutputChannel(): vscode.OutputChannel {
        return this.outputChannel;
    }

    /** Returns true only when the LSP server process is alive and has completed initialization. */
    public isRunning(): boolean {
        return this.clientProcess !== null && !this.clientProcess.killed && this.initialized;
    }

    /** Waits briefly for an in-flight initialize handshake to complete before falling back. */
    public async waitUntilReady(timeoutMs = 1500): Promise<boolean> {
        if (this.isRunning()) {
            return true;
        }
        if (!this.readyPromise) {
            return false;
        }
        try {
            await Promise.race([
                this.readyPromise,
                new Promise<void>((resolve) => setTimeout(resolve, timeoutMs)),
            ]);
        } catch (_) {
            return false;
        }
        return this.isRunning();
    }

    /** Ensures the given Syntra document has been opened on the active LSP server. */
    public ensureDocumentSynced(doc: vscode.TextDocument): void {
        if (doc.languageId !== 'syntra' || !this.initialized) return;
        const uri = doc.uri.toString();
        if (!this.syncedUris.has(uri)) {
            this.syncDocumentOpen(doc);
        }
    }

    /** Resolves the absolute path to the `syn` compiler executable on the host system. */
    public resolveSynBinary(): string {
        const config = vscode.workspace.getConfiguration('syntra');
        // Never allow untrusted workspace `.vscode/settings.json` to override the executable path.
        const inspected = config.inspect<string>('lsp.path');
        const configuredRaw = (
            vscode.workspace.isTrusted
                ? config.get<string>('lsp.path')
                : inspected?.globalValue ?? inspected?.defaultValue
        )?.trim();
        const exeName = process.platform === 'win32' ? 'syn.exe' : 'syn';

        if (configuredRaw && configuredRaw !== 'syn' && configuredRaw !== 'syn.exe') {
            let expandedRaw = configuredRaw;
            if (
                vscode.workspace.isTrusted &&
                vscode.workspace.workspaceFolders &&
                vscode.workspace.workspaceFolders.length > 0 &&
                expandedRaw.includes('${workspaceFolder}')
            ) {
                expandedRaw = expandedRaw.replace(
                    /\$\{workspaceFolder\}/g,
                    vscode.workspace.workspaceFolders[0].uri.fsPath
                );
            }
            const resolvedConfigured = resolveExecutableCandidate(expandedRaw, exeName);
            if (resolvedConfigured) {
                if (resolvedConfigured !== configuredRaw) {
                    this.outputChannel.appendLine(
                        `[info] Resolved syntra.lsp.path '${configuredRaw}' to executable '${resolvedConfigured}'.`
                    );
                }
                return resolvedConfigured;
            }
            this.outputChannel.appendLine(
                `[warn] Configured syntra.lsp.path '${configuredRaw}' is not a reachable executable (if you specified a directory, ensure '${exeName}' exists inside it); checking standard locations.`
            );
        }

        // 1. Check workspace target/debug/syn or target/release/syn ONLY in trusted workspaces
        //    to prevent untrusted repositories from executing arbitrary local binaries.
        //    When both exist, pick whichever was rebuilt most recently so `cargo build --release`
        //    is never shadowed by an older `target/debug/syn` binary.
        if (vscode.workspace.isTrusted && vscode.workspace.workspaceFolders) {
            let newestWorkspaceBin: { binPath: string; mtimeMs: number } | null = null;
            for (const folder of vscode.workspace.workspaceFolders) {
                for (const profile of ['release', 'debug']) {
                    const candidate = resolveExecutableCandidate(
                        path.join(folder.uri.fsPath, 'target', profile, exeName),
                        exeName
                    );
                    if (candidate) {
                        try {
                            const stat = fs.statSync(candidate);
                            if (!newestWorkspaceBin || stat.mtimeMs > newestWorkspaceBin.mtimeMs) {
                                newestWorkspaceBin = { binPath: candidate, mtimeMs: stat.mtimeMs };
                            }
                        } catch (_) {}
                    }
                }
            }
            if (newestWorkspaceBin) {
                return newestWorkspaceBin.binPath;
            }
        } else if (!vscode.workspace.isTrusted && vscode.workspace.workspaceFolders) {
            this.outputChannel.appendLine(
                '[security] Workspace is untrusted; skipping workspace-local target/debug/syn and target/release/syn binaries.'
            );
        }

        // 2. Check standard Syntra installer (~/.syntra/bin) and ~/.cargo/bin
        const home = process.env.HOME || process.env.USERPROFILE || os.homedir();
        if (home) {
            const syntraBin = resolveExecutableCandidate(path.join(home, '.syntra', 'bin', exeName), exeName);
            if (syntraBin) return syntraBin;

            const cargoBin = resolveExecutableCandidate(path.join(home, '.cargo', 'bin', exeName), exeName);
            if (cargoBin) return cargoBin;
        }

        // 3. Check standard macOS / Unix install paths (Apple Silicon + Intel Homebrew)
        if (process.platform !== 'win32') {
            for (const rawCandidate of ['/opt/homebrew/bin/syn', '/usr/local/bin/syn']) {
                const candidate = resolveExecutableCandidate(rawCandidate, exeName);
                if (candidate) return candidate;
            }
        }

        // 4. Fallback to PATH 'syn' (never return an unexecutable directory path)
        return exeName;
    }

    /** Spawns the `syn lsp` server child process and completes the initialize handshake. */
    public start(): void {
        if (!vscode.workspace.isTrusted) {
            this.outputChannel.appendLine(
                '[security] Workspace is untrusted; refusing to spawn local syn LSP process until the workspace is trusted.'
            );
            this.stop();
            return;
        }

        const config = vscode.workspace.getConfiguration('syntra');
        if (!config.get<boolean>('lsp.enabled', true)) {
            this.stop();
            return;
        }

        if (this.restartTimer) {
            clearTimeout(this.restartTimer);
            this.restartTimer = null;
        }

        this.stop();
        this.stoppingIntentionally = false;
        this.initialized = false;
        this.syncedUris.clear();

        const binary = this.resolveSynBinary();
        const firstFolder = vscode.workspace.workspaceFolders && vscode.workspace.workspaceFolders.length > 0
            ? vscode.workspace.workspaceFolders[0]
            : undefined;
        const cwd = firstFolder ? firstFolder.uri.fsPath : undefined;

        this.outputChannel.appendLine(`[info] Starting Syntra LSP: ${binary} lsp`);

        let child: ChildProcess;
        try {
            child = spawn(binary, ['lsp'], {
                cwd,
                shell: false,
                windowsHide: true,
                stdio: ['pipe', 'pipe', 'pipe'],
            });
            this.clientProcess = child;
        } catch (err: any) {
            this.outputChannel.appendLine(`[error] Failed to spawn '${binary} lsp': ${err.message}`);
            vscode.window.showWarningMessage(
                `Syntra LSP: Failed to start server '${binary} lsp': ${err.message}`
            );
            return;
        }

        // Always drain stderr so the OS pipe buffer can never deadlock the child process
        child.stderr?.on('data', (chunk: Buffer) => {
            this.outputChannel.append(chunk.toString('utf8'));
        });

        child.stdin?.on('error', (err: Error) => {
            this.outputChannel.appendLine(`[warn] LSP stdin error: ${err.message}`);
        });

        child.on('error', (err: any) => {
            this.outputChannel.appendLine(`[error] LSP process error: ${err.message}`);
            if (this.clientProcess === child) {
                this.rejectPendingRequests(new Error(`Syntra LSP process failed: ${err.message}`));
                this.clientProcess = null;
                this.initialized = false;
                this.readyPromise = null;
                this.syncedUris.clear();
                this.onStatusChangeEmitter.fire(false);
            }
            vscode.window.showWarningMessage(
                `Syntra LSP: Executable '${binary}' not reachable (${err.message}). Rich syntax highlighting and client-side IntelliSense remain active.`
            );
        });

        child.on('exit', (code, signal) => {
            this.outputChannel.appendLine(
                `[info] Syntra LSP exited (code=${code === null ? 'null' : code}, signal=${signal || 'none'})`
            );
            if (this.clientProcess === child) {
                this.rejectPendingRequests(new Error(
                    `Syntra LSP server exited before responding (code ${code === null ? 'unknown' : code}${signal ? `, signal ${signal}` : ''})`
                ));
                this.clientProcess = null;
                this.initialized = false;
                this.readyPromise = null;
                this.syncedUris.clear();
                this.onStatusChangeEmitter.fire(false);

                if (!this.stoppingIntentionally) {
                    this.scheduleCrashRecovery();
                }
            }
        });

        this.buffer = Buffer.alloc(0);

        child.stdout?.on('data', (chunk: Buffer) => {
            if (this.clientProcess !== child) return;
            this.buffer = Buffer.concat([this.buffer, chunk]);
            while (true) {
                const headerEnd = this.buffer.indexOf('\r\n\r\n');
                if (headerEnd === -1) {
                    if (this.buffer.length > MAX_LSP_HEADER_BYTES) {
                        this.failConnection(child, 'LSP response header exceeds the 8 KiB limit');
                        return;
                    }
                    break;
                }
                if (headerEnd > MAX_LSP_HEADER_BYTES) {
                    this.failConnection(child, 'LSP response header exceeds the 8 KiB limit');
                    return;
                }

                const headerBytes = this.buffer.subarray(0, headerEnd);
                if (headerBytes.some((byte) => byte > 0x7f)) {
                    this.failConnection(child, 'LSP response header contains non-ASCII bytes');
                    return;
                }
                const headerStr = headerBytes.toString('ascii');
                let contentLength: number | undefined;
                for (const line of headerStr.split('\r\n')) {
                    const separator = line.indexOf(':');
                    if (separator <= 0) {
                        this.failConnection(child, 'LSP response contains a malformed header');
                        return;
                    }
                    const name = line.slice(0, separator).trim().toLowerCase();
                    const value = line.slice(separator + 1).trim();
                    if (name === 'content-length') {
                        if (contentLength !== undefined || !/^(0|[1-9][0-9]*)$/.test(value)) {
                            this.failConnection(child, 'LSP response has an invalid Content-Length');
                            return;
                        }
                        const parsedLength = Number(value);
                        if (!Number.isSafeInteger(parsedLength) || parsedLength > MAX_LSP_BODY_BYTES) {
                            this.failConnection(child, 'LSP response body exceeds the 8 MiB limit');
                            return;
                        }
                        contentLength = parsedLength;
                    }
                }
                if (contentLength === undefined) {
                    this.failConnection(child, 'LSP response is missing Content-Length');
                    return;
                }

                const bodyStart = headerEnd + 4;
                if (this.buffer.length < bodyStart + contentLength) {
                    break;
                }

                const bodyBuf = this.buffer.subarray(bodyStart, bodyStart + contentLength);
                this.buffer = this.buffer.subarray(bodyStart + contentLength);

                try {
                    const msg = JSON.parse(LSP_UTF8_DECODER.decode(bodyBuf));
                    this.handleRpcMessage(msg);
                } catch (e) {
                    this.failConnection(child, `Malformed LSP response JSON: ${String(e)}`);
                    return;
                }
            }
            if (this.buffer.length > MAX_LSP_HEADER_BYTES + 4 + MAX_LSP_BODY_BYTES) {
                this.failConnection(child, 'Buffered LSP response exceeds the configured frame limit');
            }
        });

        this.readyPromise = this.sendRawRequest(child, 'initialize', {
            processId: process.pid,
            rootUri: firstFolder ? firstFolder.uri.toString() : null,
            workspaceFolders: (vscode.workspace.workspaceFolders || []).map((f) => ({
                uri: f.uri.toString(),
                name: f.name,
            })),
            capabilities: {
                textDocument: {
                    hover: { contentFormat: ['markdown', 'plaintext'] },
                    completion: {
                        completionItem: { snippetSupport: true, documentationFormat: ['markdown', 'plaintext'] },
                    },
                    definition: { linkSupport: true },
                    typeDefinition: { linkSupport: true },
                    implementation: { linkSupport: true },
                    references: {},
                    rename: { prepareSupport: true },
                    documentSymbol: { hierarchicalDocumentSymbolSupport: true },
                    documentHighlight: {},
                    foldingRange: {},
                    selectionRange: {},
                    formatting: {},
                    rangeFormatting: {},
                    signatureHelp: {},
                    codeAction: {
                        codeActionLiteralSupport: {
                            codeActionKind: {
                                valueSet: ['quickfix', 'source.organizeImports'],
                            },
                        },
                    },
                    codeLens: {},
                    inlayHint: {},
                    callHierarchy: {},
                    typeHierarchy: {},
                    semanticTokens: { requests: { full: true } },
                },
                workspace: {
                    symbol: {},
                    workspaceFolders: true,
                    didChangeWatchedFiles: { dynamicRegistration: false },
                },
            },
        })
            .then(() => {
                if (this.clientProcess !== child) return;
                this.initialized = true;
                this.sendRawNotification(child, 'initialized', {});
                this.onStatusChangeEmitter.fire(true);
                vscode.workspace.textDocuments.forEach((doc) => {
                    if (doc.languageId === 'syntra') {
                        this.syncDocumentOpen(doc);
                    }
                });
            })
            .catch((err) => {
                this.outputChannel.appendLine(`[error] LSP initialization failed: ${String(err)}`);
            });
    }

    private scheduleCrashRecovery(): void {
        const now = Date.now();
        this.restartTimestamps = this.restartTimestamps.filter((ts) => now - ts < RESTART_WINDOW_MS);
        if (this.restartTimestamps.length >= MAX_RESTARTS_PER_WINDOW) {
            this.outputChannel.appendLine(
                '[error] Syntra LSP crashed repeatedly; staying in offline mode. Use "Syntra: Restart Language Server" to retry.'
            );
            vscode.window.showWarningMessage(
                'Syntra Language Server stopped unexpectedly multiple times. Client-side IntelliSense remains active.',
                'Restart LSP',
                'Show Output'
            ).then((choice) => {
                if (choice === 'Restart LSP') {
                    this.restartTimestamps = [];
                    this.start();
                } else if (choice === 'Show Output') {
                    this.outputChannel.show(true);
                }
            });
            return;
        }
        const delayMs = 500 * Math.pow(2, this.restartTimestamps.length);
        this.restartTimestamps.push(now);
        this.outputChannel.appendLine(`[info] Scheduling LSP restart in ${delayMs}ms...`);
        this.restartTimer = setTimeout(() => {
            this.restartTimer = null;
            if (!this.stoppingIntentionally) {
                this.start();
            }
        }, delayMs);
    }

    /** Gracefully shuts down the background LSP process and clears diagnostics. */
    public stop(): void {
        this.stoppingIntentionally = true;
        if (this.restartTimer) {
            clearTimeout(this.restartTimer);
            this.restartTimer = null;
        }
        this.rejectPendingRequests(new Error('Syntra LSP client stopped before the request completed'));
        this.diagnosticCollection.clear();
        this.syncedUris.clear();
        this.initialized = false;
        this.readyPromise = null;

        const child = this.clientProcess;
        this.clientProcess = null;
        if (child) {
            try {
                if (child.stdin?.writable) {
                    const id = this.messageId++;
                    const shutdownBody = JSON.stringify({ jsonrpc: '2.0', id, method: 'shutdown', params: null });
                    const exitBody = JSON.stringify({ jsonrpc: '2.0', method: 'exit', params: null });
                    child.stdin.write(
                        `Content-Length: ${Buffer.byteLength(shutdownBody, 'utf8')}\r\n\r\n${shutdownBody}` +
                        `Content-Length: ${Buffer.byteLength(exitBody, 'utf8')}\r\n\r\n${exitBody}`
                    );
                    child.stdin.end();
                }
            } catch (_) {}
            setTimeout(() => {
                try {
                    if (!child.killed) {
                        child.kill();
                    }
                } catch (_) {}
            }, 300);
            this.onStatusChangeEmitter.fire(false);
        }
    }

    public dispose(): void {
        this.stop();
        this.onStatusChangeEmitter.dispose();
        this.outputChannel.dispose();
    }

    /** Sends a JSON-RPC request to the LSP server with timeout and cancellation support. */
    public async sendRequest<T = any>(
        method: string,
        params: any,
        token?: vscode.CancellationToken
    ): Promise<T> {
        if (this.readyPromise && !this.initialized) {
            await this.readyPromise;
        }
        const child = this.clientProcess;
        if (!child || child.killed || !this.initialized) {
            throw new Error('Syntra LSP server is not ready');
        }
        return this.sendRawRequest<T>(child, method, params, token);
    }

    private sendRawRequest<T = any>(
        child: ChildProcess,
        method: string,
        params: any,
        token?: vscode.CancellationToken
    ): Promise<T> {
        return new Promise((resolve, reject) => {
            if (token?.isCancellationRequested) {
                return reject(new Error('Request cancelled'));
            }
            if (!child.stdin?.writable || child.killed) {
                return reject(new Error('Syntra LSP server stdin is not writable'));
            }

            const id = this.messageId++;
            const payload = JSON.stringify({
                jsonrpc: '2.0',
                id,
                method,
                params,
            });
            const header = `Content-Length: ${Buffer.byteLength(payload, 'utf8')}\r\n\r\n`;

            const timer = setTimeout(() => {
                const pending = this.pendingRequests.get(id);
                if (pending) {
                    this.pendingRequests.delete(id);
                    pending.cancelSub?.dispose();
                    reject(new Error(`Syntra LSP request '${method}' timed out after ${REQUEST_TIMEOUT_MS}ms`));
                }
            }, REQUEST_TIMEOUT_MS);

            let cancelSub: vscode.Disposable | undefined;
            if (token) {
                cancelSub = token.onCancellationRequested(() => {
                    const pending = this.pendingRequests.get(id);
                    if (pending) {
                        this.pendingRequests.delete(id);
                        clearTimeout(pending.timer);
                        cancelSub?.dispose();
                        this.sendRawNotification(child, '$/cancelRequest', { id });
                        reject(new Error('Request cancelled'));
                    }
                });
            }

            this.pendingRequests.set(id, { resolve, reject, timer, cancelSub });

            try {
                child.stdin.write(header + payload);
            } catch (err) {
                clearTimeout(timer);
                cancelSub?.dispose();
                this.pendingRequests.delete(id);
                reject(err);
            }
        });
    }

    private rejectPendingRequests(error: Error): void {
        for (const pending of this.pendingRequests.values()) {
            clearTimeout(pending.timer);
            pending.cancelSub?.dispose();
            pending.reject(error);
        }
        this.pendingRequests.clear();
    }

    private failConnection(child: ChildProcess, reason: string): void {
        if (this.clientProcess !== child) return;
        this.outputChannel.appendLine(`[error] ${reason}`);
        this.rejectPendingRequests(new Error(reason));
        this.clientProcess = null;
        this.initialized = false;
        this.readyPromise = null;
        this.syncedUris.clear();
        try {
            child.kill();
        } catch (_) {}
        this.onStatusChangeEmitter.fire(false);
    }

    public sendNotification(method: string, params: any): void {
        if (!this.clientProcess || !this.initialized) {
            return;
        }
        this.sendRawNotification(this.clientProcess, method, params);
    }

    private sendRawNotification(child: ChildProcess, method: string, params: any): void {
        if (child.killed || !child.stdin?.writable) {
            return;
        }
        const payload = JSON.stringify({
            jsonrpc: '2.0',
            method,
            params,
        });
        const header = `Content-Length: ${Buffer.byteLength(payload, 'utf8')}\r\n\r\n`;
        try {
            child.stdin.write(header + payload);
        } catch (_) {}
    }

    public syncDocumentOpen(doc: vscode.TextDocument): void {
        if (doc.languageId !== 'syntra' || !this.initialized) return;
        const uri = doc.uri.toString();
        if (this.syncedUris.has(uri)) return;
        this.syncedUris.add(uri);
        this.sendNotification('textDocument/didOpen', {
            textDocument: {
                uri,
                languageId: 'syntra',
                version: doc.version,
                text: doc.getText(),
            },
        });
    }

    public syncDocumentChange(e: vscode.TextDocumentChangeEvent): void {
        const doc = e.document;
        if (doc.languageId !== 'syntra' || !this.initialized) return;
        const uri = doc.uri.toString();
        if (!this.syncedUris.has(uri)) {
            this.syncDocumentOpen(doc);
            return;
        }
        if (e.contentChanges.length === 0) return;

        const contentChanges = e.contentChanges.map((change) => ({
            range: {
                start: { line: change.range.start.line, character: change.range.start.character },
                end: { line: change.range.end.line, character: change.range.end.character },
            },
            rangeLength: change.rangeLength,
            text: change.text,
        }));

        this.sendNotification('textDocument/didChange', {
            textDocument: {
                uri,
                version: doc.version,
            },
            contentChanges,
        });
    }

    public syncDocumentSave(doc: vscode.TextDocument): void {
        if (doc.languageId !== 'syntra' || !this.initialized) return;
        this.sendNotification('textDocument/didSave', {
            textDocument: { uri: doc.uri.toString() },
            text: doc.getText(),
        });
    }

    public notifyWatchedFilesChanged(changes: Array<{ uri: string; type: number }>): void {
        if (!this.initialized || changes.length === 0) return;
        this.sendNotification('workspace/didChangeWatchedFiles', { changes });
    }

    public notifyWorkspaceFoldersChanged(e: vscode.WorkspaceFoldersChangeEvent): void {
        if (!this.initialized) return;
        this.sendNotification('workspace/didChangeWorkspaceFolders', {
            event: {
                added: e.added.map((f) => ({ uri: f.uri.toString(), name: f.name })),
                removed: e.removed.map((f) => ({ uri: f.uri.toString(), name: f.name })),
            },
        });
    }

    public syncDocumentClose(doc: vscode.TextDocument): void {
        if (doc.languageId !== 'syntra') return;
        const uri = doc.uri.toString();
        this.syncedUris.delete(uri);
        this.diagnosticCollection.delete(doc.uri);
        if (!this.initialized) return;
        this.sendNotification('textDocument/didClose', {
            textDocument: { uri },
        });
    }

    private handleRpcMessage(msg: any): void {
        if (!msg || typeof msg !== 'object') return;

        if (msg.id !== undefined && this.pendingRequests.has(msg.id)) {
            const pending = this.pendingRequests.get(msg.id)!;
            this.pendingRequests.delete(msg.id);
            clearTimeout(pending.timer);
            pending.cancelSub?.dispose();
            if (msg.error) {
                pending.reject(msg.error);
            } else {
                pending.resolve(msg.result);
            }
            return;
        }

        if (msg.method === 'textDocument/publishDiagnostics') {
            const params = msg.params;
            if (!params || typeof params.uri !== 'string' || !Array.isArray(params.diagnostics)) {
                return;
            }
            const uri = vscode.Uri.parse(params.uri);
            const diagnostics: vscode.Diagnostic[] = [];
            for (const d of params.diagnostics) {
                if (!d || !d.range || !d.range.start || !d.range.end || typeof d.message !== 'string') {
                    continue;
                }
                const range = new vscode.Range(
                    Math.max(0, Number(d.range.start.line) || 0),
                    Math.max(0, Number(d.range.start.character) || 0),
                    Math.max(0, Number(d.range.end.line) || 0),
                    Math.max(0, Number(d.range.end.character) || 0)
                );
                let severity = vscode.DiagnosticSeverity.Error;
                if (d.severity === 2) severity = vscode.DiagnosticSeverity.Warning;
                else if (d.severity === 3) severity = vscode.DiagnosticSeverity.Information;
                else if (d.severity === 4) severity = vscode.DiagnosticSeverity.Hint;

                const diag = new vscode.Diagnostic(range, d.message, severity);
                if (d.code !== undefined && d.code !== null) {
                    diag.code = d.code;
                }
                diag.source = d.source || 'syntra';
                diagnostics.push(diag);
            }
            this.diagnosticCollection.set(uri, diagnostics);
        }
    }
}

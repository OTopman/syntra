/**
 * @fileoverview Buffer-based document formatting provider for Syntra.
 *
 * Uses the in-process LSP `textDocument/formatting` handler when connected,
 * falling back to `syn fmt --stdin` with EPIPE protection and no-op suppression.
 */

import * as vscode from 'vscode';
import { spawn } from 'child_process';
import * as path from 'path';
import { SyntraLspClient } from './client';

const MAX_FORMAT_BYTES = 8 * 1024 * 1024;
const MAX_ERROR_BYTES = 64 * 1024;

export class SyntraFormattingProvider implements vscode.DocumentFormattingEditProvider {
    constructor(private readonly client: SyntraLspClient) {}

    public async provideDocumentFormattingEdits(
        document: vscode.TextDocument,
        options: vscode.FormattingOptions,
        token: vscode.CancellationToken
    ): Promise<vscode.TextEdit[]> {
        if (document.languageId !== 'syntra') {
            return [];
        }

        const source = document.getText();
        if (Buffer.byteLength(source, 'utf8') > MAX_FORMAT_BYTES) {
            vscode.window.showErrorMessage('Syntra formatter input exceeds the 8 MiB limit.');
            return [];
        }

        // 1. Prefer LSP in-process formatting when available
        if (this.client.isRunning()) {
            try {
                const res = await this.client.sendRequest(
                    'textDocument/formatting',
                    {
                        textDocument: { uri: document.uri.toString() },
                        options: {
                            tabSize: options.tabSize,
                            insertSpaces: options.insertSpaces,
                        },
                    },
                    token
                );
                if (Array.isArray(res)) {
                    return res
                        .filter((e) => e && e.range && typeof e.newText === 'string')
                        .map((e) => vscode.TextEdit.replace(
                            new vscode.Range(
                                e.range.start.line,
                                e.range.start.character,
                                e.range.end.line,
                                e.range.end.character
                            ),
                            e.newText
                        ));
                }
            } catch (_) {
                if (token.isCancellationRequested) return [];
            }
        }

        // 2. Subprocess fallback: `syn fmt --stdin`
        return new Promise((resolve) => {
            const binary = this.client.resolveSynBinary();
            const cwd = document.uri.scheme === 'file'
                ? path.dirname(document.uri.fsPath)
                : undefined;
            let child: ReturnType<typeof spawn>;
            let outputBytes = 0;
            let errorBytes = 0;
            const output: Buffer[] = [];
            const errors: Buffer[] = [];
            let completed = false;
            let cancellation: vscode.Disposable | undefined;

            const finish = (edits: vscode.TextEdit[]): void => {
                if (completed) return;
                completed = true;
                cancellation?.dispose();
                resolve(edits);
            };

            try {
                child = spawn(binary, ['fmt', '--stdin'], {
                    cwd,
                    shell: false,
                    windowsHide: true,
                    stdio: 'pipe',
                });
            } catch (error: any) {
                vscode.window.showErrorMessage(`Syntra fmt error: ${error.message}`);
                finish([]);
                return;
            }

            // Guard against EPIPE if child exits before consuming stdin
            child.stdin?.on('error', () => {});

            child.stdout?.on('data', (chunk: Buffer) => {
                outputBytes += chunk.length;
                if (outputBytes > MAX_FORMAT_BYTES) {
                    child.kill();
                    vscode.window.showErrorMessage('Syntra formatter output exceeds the 8 MiB limit.');
                    finish([]);
                    return;
                }
                output.push(chunk);
            });
            child.stderr?.on('data', (chunk: Buffer) => {
                if (errorBytes < MAX_ERROR_BYTES) {
                    const remaining = MAX_ERROR_BYTES - errorBytes;
                    const boundedChunk = chunk.subarray(0, remaining);
                    errors.push(boundedChunk);
                    errorBytes += boundedChunk.length;
                }
            });
            child.on('error', (error: Error) => {
                vscode.window.showErrorMessage(`Syntra fmt error: ${error.message}`);
                finish([]);
            });
            child.on('close', (code: number | null) => {
                if (completed) return;
                if (code !== 0) {
                    const detail = Buffer.concat(errors).toString('utf8').trim();
                    vscode.window.showErrorMessage(detail || `Syntra formatter exited with status ${code}.`);
                    finish([]);
                    return;
                }
                const formattedText = Buffer.concat(output).toString('utf8');
                if (formattedText === source) {
                    finish([]);
                    return;
                }
                const fullRange = new vscode.Range(
                    document.positionAt(0),
                    document.positionAt(source.length)
                );
                finish([vscode.TextEdit.replace(fullRange, formattedText)]);
            });

            cancellation = token.onCancellationRequested(() => {
                child.kill();
                finish([]);
            });
            child.stdin?.end(source, 'utf8');
        });
    }
}

export class SyntraRangeFormattingProvider implements vscode.DocumentRangeFormattingEditProvider {
    constructor(private readonly client: SyntraLspClient) {}

    public async provideDocumentRangeFormattingEdits(
        document: vscode.TextDocument,
        range: vscode.Range,
        options: vscode.FormattingOptions,
        token: vscode.CancellationToken
    ): Promise<vscode.TextEdit[]> {
        if (document.languageId !== 'syntra') {
            return [];
        }
        const ready = this.client.isRunning()
            || (typeof this.client.waitUntilReady === 'function' && (await this.client.waitUntilReady(1000)));
        if (!ready) {
            return [];
        }
        try {
            if (typeof this.client.ensureDocumentSynced === 'function') {
                this.client.ensureDocumentSynced(document);
            }
            const res = await this.client.sendRequest(
                'textDocument/rangeFormatting',
                {
                    textDocument: { uri: document.uri.toString() },
                    range: {
                        start: { line: range.start.line, character: range.start.character },
                        end: { line: range.end.line, character: range.end.character },
                    },
                    options: {
                        tabSize: options.tabSize,
                        insertSpaces: options.insertSpaces,
                    },
                },
                token
            );
            if (!Array.isArray(res)) return [];
            return res
                .filter((e) => e && e.range && typeof e.newText === 'string')
                .map((e) => vscode.TextEdit.replace(
                    new vscode.Range(
                        e.range.start.line,
                        e.range.start.character,
                        e.range.end.line,
                        e.range.end.character
                    ),
                    e.newText
                ));
        } catch {
            return [];
        }
    }
}

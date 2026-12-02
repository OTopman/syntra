/**
 * @fileoverview Buffer-based document formatting provider for Syntra.
 */

import * as vscode from 'vscode';
import { spawn } from 'child_process';
import * as path from 'path';
import { SyntraLspClient } from './client';

const MAX_FORMAT_BYTES = 8 * 1024 * 1024;
const MAX_ERROR_BYTES = 64 * 1024;

/** Formats the current editor buffer without reading or modifying its disk copy. */
export class SyntraFormattingProvider implements vscode.DocumentFormattingEditProvider {
    constructor(private readonly client: SyntraLspClient) {}

    public provideDocumentFormattingEdits(
        document: vscode.TextDocument,
        _options: vscode.FormattingOptions,
        token: vscode.CancellationToken
    ): Promise<vscode.TextEdit[]> {
        const source = document.getText();
        if (Buffer.byteLength(source, 'utf8') > MAX_FORMAT_BYTES) {
            vscode.window.showErrorMessage('Syntra formatter input exceeds the 8 MiB limit.');
            return Promise.resolve([]);
        }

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

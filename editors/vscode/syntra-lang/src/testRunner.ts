/**
 * @fileoverview VS Code Test Explorer (`TestController`) for Syntra (`syn test` / `syn test --native`).
 */

import * as vscode from 'vscode';
import { spawn } from 'child_process';
import * as path from 'path';
import { SyntraLspClient } from './client';

/** Extracts top-level `test_*` function names and their 0-based line numbers from Syntra source. */
export function discoverTestFunctions(source: string): Array<{ name: string; line: number }> {
    const results: Array<{ name: string; line: number }> = [];
    const lines = source.split('\n');
    for (let i = 0; i < lines.length; i++) {
        const m = lines[i].match(/^\s*(?:async\s+)?(?:func|fn)\s+(test_[A-Za-z0-9_]+)\s*\(/);
        if (m) {
            results.push({ name: m[1], line: i });
        }
    }
    return results;
}

export function registerTestController(
    context: vscode.ExtensionContext,
    client: SyntraLspClient
): vscode.TestController {
    const controller = vscode.tests.createTestController('syntraTests', 'Syntra Tests');
    context.subscriptions.push(controller);

    const parseFileIntoItems = async (uri: vscode.Uri): Promise<void> => {
        try {
            const doc = await vscode.workspace.openTextDocument(uri);
            const text = doc.getText();
            const testFns = discoverTestFunctions(text);
            const fileId = uri.toString();
            const fileLabel = path.basename(uri.fsPath);
            const fileItem = controller.createTestItem(fileId, fileLabel, uri);
            fileItem.children.replace(
                testFns.map((fn) => {
                    const item = controller.createTestItem(`${fileId}::${fn.name}`, fn.name, uri);
                    item.range = new vscode.Range(fn.line, 0, fn.line, 0);
                    return item;
                })
            );
            controller.items.add(fileItem);
        } catch {
            // Ignore unreadable files
        }
    };

    const discoverWorkspaceTests = async (): Promise<void> => {
        const files = await vscode.workspace.findFiles(
            '{**/*_test.syn,**/test_*.syn,tests/**/*.syn}',
            '{**/target/**,**/.syntra/**,**/node_modules/**}'
        );
        for (const uri of files) {
            await parseFileIntoItems(uri);
        }
    };

    controller.refreshHandler = async () => {
        controller.items.replace([]);
        await discoverWorkspaceTests();
    };

    const watcher = vscode.workspace.createFileSystemWatcher('{**/*_test.syn,**/test_*.syn,tests/**/*.syn}');
    watcher.onDidCreate((uri) => void parseFileIntoItems(uri));
    watcher.onDidChange((uri) => void parseFileIntoItems(uri));
    watcher.onDidDelete((uri) => controller.items.delete(uri.toString()));
    context.subscriptions.push(watcher);

    const runProfile = (nativeMode: boolean) => async (
        request: vscode.TestRunRequest,
        token: vscode.CancellationToken
    ): Promise<void> => {
        const run = controller.createTestRun(request);
        if (!vscode.workspace.isTrusted) {
            vscode.window.showWarningMessage(
                'Syntra Tests: Running tests is disabled in untrusted workspaces.'
            );
            run.end();
            return;
        }
        const queue: vscode.TestItem[] = [];

        if (request.include) {
            request.include.forEach((item) => queue.push(item));
        } else {
            if (controller.items.size === 0) {
                await discoverWorkspaceTests();
            }
            controller.items.forEach((item) => queue.push(item));
        }

        const binary = client.resolveSynBinary();

        for (const item of queue) {
            if (token.isCancellationRequested) {
                run.skipped(item);
                continue;
            }
            if (!item.uri) {
                run.skipped(item);
                continue;
            }

            run.started(item);
            const startedAt = Date.now();
            const isChildTest = item.id.includes('::');
            const args = ['test'];
            if (nativeMode) args.push('--native');
            if (isChildTest) {
                args.push('--filter', item.label);
            }
            args.push(item.uri.fsPath);

            const folder = vscode.workspace.getWorkspaceFolder(item.uri);
            const cwd = folder?.uri.fsPath || path.dirname(item.uri.fsPath);
            const result = await executeTestProcess(binary, args, cwd, token);
            const duration = Date.now() - startedAt;

            if (result.output) {
                run.appendOutput(result.output.replace(/\r?\n/g, '\r\n'), undefined, item);
            }

            if (result.code === 0) {
                run.passed(item, duration);
            } else {
                run.failed(item, new vscode.TestMessage(result.output || `syn test exited with code ${result.code}`), duration);
            }
        }

        run.end();
    };

    controller.createRunProfile('Run (Interpreter)', vscode.TestRunProfileKind.Run, runProfile(false), true);
    controller.createRunProfile('Run (Native)', vscode.TestRunProfileKind.Run, runProfile(true), false);

    return controller;
}

function executeTestProcess(
    binary: string,
    args: string[],
    cwd: string,
    token: vscode.CancellationToken
): Promise<{ code: number; output: string }> {
    return new Promise((resolve) => {
        let child: ReturnType<typeof spawn>;
        try {
            child = spawn(binary, args, { cwd, shell: false, windowsHide: true });
        } catch (err: any) {
            resolve({ code: 1, output: `Failed to spawn '${binary}': ${err.message}` });
            return;
        }
        const MAX_OUTPUT_BYTES = 2 * 1024 * 1024;
        const chunks: Buffer[] = [];
        let totalBytes = 0;
        let truncated = false;
        const pushChunk = (c: Buffer) => {
            if (totalBytes >= MAX_OUTPUT_BYTES) {
                truncated = true;
                return;
            }
            const remaining = MAX_OUTPUT_BYTES - totalBytes;
            if (c.length > remaining) {
                chunks.push(c.subarray(0, remaining));
                totalBytes = MAX_OUTPUT_BYTES;
                truncated = true;
            } else {
                chunks.push(c);
                totalBytes += c.length;
            }
        };
        child.stdout?.on('data', pushChunk);
        child.stderr?.on('data', pushChunk);
        const cancelSub = token.onCancellationRequested(() => {
            try { child.kill(); } catch (_) {}
        });
        child.on('error', (err: Error) => {
            cancelSub.dispose();
            resolve({ code: 1, output: err.message });
        });
        child.on('close', (code) => {
            cancelSub.dispose();
            let text = Buffer.concat(chunks).toString('utf8');
            if (truncated) {
                text += '\n[output truncated at 2 MiB limit]\n';
            }
            resolve({ code: code ?? 1, output: text });
        });
    });
}

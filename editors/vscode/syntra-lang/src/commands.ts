/**
 * @fileoverview Syntra Command Palette Actions & Integrated Terminal/Task Execution.
 *
 * Uses VS Code's Task execution engine for interactive stdin, ANSI colors, clean Ctrl+C
 * termination, and `$syntra` problem-matcher integration, while auto-saving dirty files
 * and guarding untitled buffers.
 */

import * as vscode from 'vscode';
import * as fs from 'fs';
import * as path from 'path';
import { SyntraLspClient } from './client';

export function registerCommands(context: vscode.ExtensionContext, client: SyntraLspClient): void {
    const runTaskCommand = async (label: string, args: string[], cwd: string): Promise<void> => {
        if (!vscode.workspace.isTrusted) {
            vscode.window.showWarningMessage(
                'Syntra CLI commands are disabled in untrusted workspaces. Trust this workspace to run local syn commands.'
            );
            return;
        }
        const binary = client.resolveSynBinary();
        const exec = new vscode.ProcessExecution(binary, args, { cwd });
        const task = new vscode.Task(
            { type: 'syntra', command: args[0] || 'run' },
            vscode.TaskScope.Workspace,
            label,
            'Syntra',
            exec,
            ['$syntra']
        );
        task.presentationOptions = {
            reveal: vscode.TaskRevealKind.Always,
            panel: vscode.TaskPanelKind.Shared,
            clear: true,
        };
        await vscode.tasks.executeTask(task);
    };

    const getSavedActiveSynFile = async (): Promise<string | null> => {
        const editor = vscode.window.activeTextEditor;
        if (!editor || editor.document.languageId !== 'syntra') {
            vscode.window.showWarningMessage('Please open a Syntra (.syn) file to execute this command.');
            return null;
        }
        if (editor.document.isUntitled) {
            vscode.window.showWarningMessage('Please save this Syntra file before running Syntra CLI commands.');
            return null;
        }
        if (editor.document.isDirty) {
            await editor.document.save();
        }
        return editor.document.fileName;
    };

    context.subscriptions.push(
        vscode.commands.registerCommand('syntra.runFile', async () => {
            const file = await getSavedActiveSynFile();
            if (!file) return;
            await runTaskCommand(`Run ${path.basename(file)}`, ['run', file], path.dirname(file));
        }),

        vscode.commands.registerCommand('syntra.runFast', async () => {
            const file = await getSavedActiveSynFile();
            if (!file) return;
            await runTaskCommand(`Run Fast ${path.basename(file)}`, ['run', '--fast', file], path.dirname(file));
        }),

        vscode.commands.registerCommand('syntra.debugFile', async () => {
            const file = await getSavedActiveSynFile();
            if (!file) return;
            const folder = vscode.workspace.getWorkspaceFolder(vscode.Uri.file(file));
            await vscode.debug.startDebugging(folder, {
                type: 'syntra',
                request: 'launch',
                name: `Debug ${path.basename(file)}`,
                program: file,
                stopOnEntry: false,
            });
        }),

        vscode.commands.registerCommand('syntra.runWithSar', async () => {
            const file = await getSavedActiveSynFile();
            if (!file) return;
            const sarEnabled = vscode.workspace.getConfiguration('syntra').get<boolean>('sar.enabled', true);
            if (!sarEnabled) {
                vscode.window.showInformationMessage('Syntra SAR is disabled in settings; running without SAR.');
            }
            const args = sarEnabled ? ['run', file, '--sar'] : ['run', file];
            await runTaskCommand(`Run (SAR) ${path.basename(file)}`, args, path.dirname(file));
        }),

        vscode.commands.registerCommand('syntra.buildNative', async () => {
            const file = await getSavedActiveSynFile();
            if (!file) return;
            await runTaskCommand(`Build ${path.basename(file)}`, ['build', file], path.dirname(file));
        }),

        vscode.commands.registerCommand('syntra.buildRelease', async () => {
            const file = await getSavedActiveSynFile();
            if (!file) return;
            await runTaskCommand(
                `Build Release ${path.basename(file)}`,
                ['build', '--release', file],
                path.dirname(file)
            );
        }),

        vscode.commands.registerCommand('syntra.buildDebug', async () => {
            const file = await getSavedActiveSynFile();
            if (!file) return;
            await runTaskCommand(
                `Build Debug ${path.basename(file)}`,
                ['build', file, '-g', '--debug-map'],
                path.dirname(file)
            );
        }),

        vscode.commands.registerCommand('syntra.checkFile', async () => {
            const file = await getSavedActiveSynFile();
            if (!file) return;
            await runTaskCommand(`Check ${path.basename(file)}`, ['check', file], path.dirname(file));
        }),

        vscode.commands.registerCommand('syntra.testFile', async () => {
            const editor = vscode.window.activeTextEditor;
            if (editor && editor.document.languageId === 'syntra' && !editor.document.isUntitled) {
                if (editor.document.isDirty) await editor.document.save();
                const file = editor.document.fileName;
                const folder = vscode.workspace.getWorkspaceFolder(editor.document.uri);
                await runTaskCommand(`Test ${path.basename(file)}`, ['test', file], folder?.uri.fsPath || path.dirname(file));
            } else {
                const cwd = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath || process.cwd();
                await runTaskCommand('Test Workspace', ['test'], cwd);
            }
        }),

        vscode.commands.registerCommand('syntra.testNative', async () => {
            const editor = vscode.window.activeTextEditor;
            if (editor && editor.document.languageId === 'syntra' && !editor.document.isUntitled) {
                if (editor.document.isDirty) await editor.document.save();
                const file = editor.document.fileName;
                const folder = vscode.workspace.getWorkspaceFolder(editor.document.uri);
                await runTaskCommand(`Test Native ${path.basename(file)}`, ['test', '--native', file], folder?.uri.fsPath || path.dirname(file));
            } else {
                const cwd = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath || process.cwd();
                await runTaskCommand('Test Workspace (Native)', ['test', '--native'], cwd);
            }
        }),

        vscode.commands.registerCommand('syntra.runSingleTest', async (uriStr?: string, testName?: string) => {
            const targetUri = uriStr
                ? vscode.Uri.parse(uriStr)
                : vscode.window.activeTextEditor?.document.uri;
            if (!targetUri || targetUri.scheme !== 'file') return;
            const folder = vscode.workspace.getWorkspaceFolder(targetUri);
            const args = ['test'];
            if (testName) args.push('--filter', testName);
            args.push(targetUri.fsPath);
            await runTaskCommand(
                `Test ${testName || path.basename(targetUri.fsPath)}`,
                args,
                folder?.uri.fsPath || path.dirname(targetUri.fsPath)
            );
        }),

        vscode.commands.registerCommand('syntra.runSingleTestNative', async (uriStr?: string, testName?: string) => {
            const targetUri = uriStr
                ? vscode.Uri.parse(uriStr)
                : vscode.window.activeTextEditor?.document.uri;
            if (!targetUri || targetUri.scheme !== 'file') return;
            const folder = vscode.workspace.getWorkspaceFolder(targetUri);
            const args = ['test', '--native'];
            if (testName) args.push('--filter', testName);
            args.push(targetUri.fsPath);
            await runTaskCommand(
                `Test Native ${testName || path.basename(targetUri.fsPath)}`,
                args,
                folder?.uri.fsPath || path.dirname(targetUri.fsPath)
            );
        }),

        vscode.commands.registerCommand('syntra.showReferences', async (uriStr?: string, line?: number, col?: number) => {
            if (!uriStr || typeof line !== 'number' || typeof col !== 'number') return;
            const uri = vscode.Uri.parse(uriStr);
            const pos = new vscode.Position(line, col);
            let locations: vscode.Location[] = [];
            if (client.isRunning()) {
                try {
                    const res = await client.sendRequest('textDocument/references', {
                        textDocument: { uri: uriStr },
                        position: { line, character: col },
                        context: { includeDeclaration: false },
                    });
                    if (Array.isArray(res)) {
                        locations = res
                            .filter((loc) => loc && typeof loc.uri === 'string' && loc.range)
                            .map((loc) => new vscode.Location(
                                vscode.Uri.parse(loc.uri),
                                new vscode.Range(
                                    loc.range.start.line,
                                    loc.range.start.character,
                                    loc.range.end.line,
                                    loc.range.end.character
                                )
                            ));
                    }
                } catch {}
            }
            await vscode.commands.executeCommand('editor.action.showReferences', uri, pos, locations);
        }),

        vscode.commands.registerCommand('syntra.experiment', async () => {
            const file = await getSavedActiveSynFile();
            if (!file) return;
            await runTaskCommand(
                `Experiment ${path.basename(file)}`,
                ['experiment', file, '--iterations', '10'],
                path.dirname(file)
            );
        }),

        vscode.commands.registerCommand('syntra.generateDocs', async () => {
            const file = await getSavedActiveSynFile();
            if (!file) return;
            await runTaskCommand(`Docs ${path.basename(file)}`, ['doc', file], path.dirname(file));
        }),

        vscode.commands.registerCommand('syntra.installPackages', async () => {
            const activeUri = vscode.window.activeTextEditor?.document.uri;
            const folder = activeUri ? vscode.workspace.getWorkspaceFolder(activeUri) : undefined;
            const cwd = folder?.uri.fsPath || vscode.workspace.workspaceFolders?.[0]?.uri.fsPath || process.cwd();
            await runTaskCommand('Install Packages', ['install'], cwd);
        }),

        vscode.commands.registerCommand('syntra.format', () => {
            vscode.commands.executeCommand('editor.action.formatDocument');
        }),

        vscode.commands.registerCommand('syntra.restartLsp', () => {
            client.start();
            vscode.window.showInformationMessage('Syntra Language Server restarted.');
        }),

        vscode.commands.registerCommand('syntra.showLspOutput', () => {
            client.getOutputChannel().show(true);
        }),

        // ── Kestrel ORM CLI Commands (invoked from schema.kestrel CodeLens or Command Palette) ──
        vscode.commands.registerCommand('syntra.kestrelValidate', async (uriStr?: string) => {
            const ctxInfo = await resolveKestrelProject(uriStr);
            if (!ctxInfo) return;
            await runTaskCommand(
                'Kestrel: Validate Schema',
                ['kestrel', 'validate', '--schema', ctxInfo.schemaRel],
                ctxInfo.projectRoot
            );
        }),

        vscode.commands.registerCommand('syntra.kestrelClient', async (uriStr?: string) => {
            const ctxInfo = await resolveKestrelProject(uriStr);
            if (!ctxInfo) return;
            await runTaskCommand(
                'Kestrel: Generate Client',
                ['kestrel', 'client', '--schema', ctxInfo.schemaRel],
                ctxInfo.projectRoot
            );
        }),

        vscode.commands.registerCommand('syntra.kestrelGenerate', async (uriStr?: string) => {
            const ctxInfo = await resolveKestrelProject(uriStr);
            if (!ctxInfo) return;
            const migName = await vscode.window.showInputBox({
                prompt: 'Migration name (snake_case)',
                value: 'update_schema',
                placeHolder: 'e.g. add_rides_table',
                validateInput: (v) => (/^[a-zA-Z0-9_]+$/.test(v.trim()) ? null : 'Use letters, digits, and underscores only'),
            });
            if (!migName) return;
            await runTaskCommand(
                `Kestrel: Generate Migration (${migName.trim()})`,
                ['kestrel', 'generate', '--name', migName.trim(), '--schema', ctxInfo.schemaRel],
                ctxInfo.projectRoot
            );
        }),

        vscode.commands.registerCommand('syntra.kestrelMigrate', async (uriStr?: string) => {
            const ctxInfo = await resolveKestrelProject(uriStr);
            if (!ctxInfo) return;
            const dbUrl = await vscode.window.showInputBox({
                prompt: 'Database URL (or leave default for local SQLite)',
                value: process.env.DATABASE_URL || 'sqlite://syntraride.db',
                placeHolder: 'sqlite://app.db or postgres://user:pass@localhost:5432/db',
            });
            if (!dbUrl || !dbUrl.trim()) return;
            await runTaskCommand(
                'Kestrel: Run Migrations',
                ['kestrel', 'migrate', '--url', dbUrl.trim()],
                ctxInfo.projectRoot
            );
        })
    );

    async function resolveKestrelProject(uriStr?: string): Promise<{ projectRoot: string; schemaRel: string } | null> {
        const targetUri = uriStr
            ? vscode.Uri.parse(uriStr)
            : vscode.window.activeTextEditor?.document.uri;
        if (!targetUri) {
            vscode.window.showWarningMessage('Open a schema.kestrel file first.');
            return null;
        }
        const openDoc = vscode.workspace.textDocuments.find((d) => d.uri.toString() === targetUri.toString());
        if (openDoc && openDoc.isDirty) {
            await openDoc.save();
        }
        const schemaPath = targetUri.fsPath;
        let dir = path.dirname(schemaPath);
        let projectRoot = path.basename(dir) === 'db' ? path.dirname(dir) : dir;
        for (let i = 0; i < 6; i++) {
            if (fs.existsSync(path.join(dir, 'Package.syn'))) {
                projectRoot = dir;
                break;
            }
            const parent = path.dirname(dir);
            if (parent === dir) break;
            dir = parent;
        }
        const schemaRel = path.relative(projectRoot, schemaPath) || 'db/schema.kestrel';
        return { projectRoot, schemaRel };
    }
}

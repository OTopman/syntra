/**
 * @fileoverview Syntra Command Palette Actions & Integrated Terminal/Task Execution.
 *
 * Uses VS Code's Task execution engine for interactive stdin, ANSI colors, clean Ctrl+C
 * termination, and `$syntra` problem-matcher integration, while auto-saving dirty files
 * and guarding untitled buffers.
 */

import * as vscode from 'vscode';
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
                await runTaskCommand(`Test ${path.basename(file)}`, ['test', file], path.dirname(file));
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
                await runTaskCommand(`Test Native ${path.basename(file)}`, ['test', '--native', file], path.dirname(file));
            } else {
                const cwd = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath || process.cwd();
                await runTaskCommand('Test Workspace (Native)', ['test', '--native'], cwd);
            }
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
            const cwd = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath || process.cwd();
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
        })
    );
}

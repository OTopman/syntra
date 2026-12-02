/**
 * @fileoverview Syntra Command Palette Actions & Terminal Execution.
 *
 * Registers interactive commands for running programs, compiling native binaries,
 * triggering SAR adaptation, executing learning and experimentation benchmarks,
 * and formatting source files.
 *
 * @author Syntra Language Engineering Team
 * @version 0.1.0
 */

import * as vscode from 'vscode';
import { spawn, ChildProcess } from 'child_process';
import * as path from 'path';
import { SyntraLspClient } from './client';

/**
 * Registers all Syntra command palette actions and terminal integrations.
 *
 * Available Commands:
 * - `syntra.runFile`: Fast-execute current file with interpreter (`syn run`)
 * - `syntra.runWithSar`: Execute with Self-Adapting Runtime dynamic governor (`syn run --sar`)
 * - `syntra.buildNative`: Compile to standalone native executable binary (`syn build`)
 * - `syntra.checkFile`: Type-check the active file (`syn check`)
 * - `syntra.experiment`: Run autonomous SECE optimization trial (`syn experiment`)
 * - `syntra.format`: Format active file (`syn fmt`)
 * - `syntra.restartLsp`: Restart language server background process
 *
 * @param context - Extension activation context.
 * @param client - LSP client instance.
 * @since v0.1.0
 */
export function registerCommands(context: vscode.ExtensionContext, client: SyntraLspClient): void {
    const output = vscode.window.createOutputChannel('Syntra Commands');
    context.subscriptions.push(output);

    const runSyntra = (file: string, args: string[]): void => {
        const binary = client.resolveSynBinary();
        const cwd = path.dirname(file);
        output.show(true);
        output.appendLine(`Running Syntra command: ${[binary, ...args].map((arg) => JSON.stringify(arg)).join(' ')}`);

        let child: ChildProcess;
        try {
            child = spawn(binary, args, { cwd, shell: false, windowsHide: true });
        } catch (error: any) {
            output.appendLine(`Failed to start Syntra: ${error.message}`);
            return;
        }
        child.stdout?.on('data', (chunk: Buffer) => output.append(chunk.toString('utf8')));
        child.stderr?.on('data', (chunk: Buffer) => output.append(chunk.toString('utf8')));
        child.on('error', (error: Error) => output.appendLine(`Syntra process error: ${error.message}`));
        child.on('close', (code: number | null, signal: NodeJS.Signals | null) => {
            output.appendLine(`Syntra process ended (exit ${code === null ? 'unknown' : code}${signal ? `, signal ${signal}` : ''}).`);
        });
    };

    const getActiveSynFile = (): string | null => {
        const editor = vscode.window.activeTextEditor;
        if (!editor || (editor.document.languageId !== 'syntra' && !editor.document.fileName.endsWith('.syn'))) {
            vscode.window.showWarningMessage('Please open a Syntra (.syn) file to execute this command.');
            return null;
        }
        return editor.document.fileName;
    };

    // 1. Run File
    context.subscriptions.push(
        vscode.commands.registerCommand('syntra.runFile', () => {
            const file = getActiveSynFile();
            if (!file) return;

            runSyntra(file, ['run', file]);
        })
    );

    // 2. Run with SAR Governor
    context.subscriptions.push(
        vscode.commands.registerCommand('syntra.runWithSar', () => {
            const file = getActiveSynFile();
            if (!file) return;

            const sarEnabled = vscode.workspace
                .getConfiguration('syntra')
                .get<boolean>('sar.enabled', true);
            if (!sarEnabled) {
                vscode.window.showInformationMessage('Syntra SAR is disabled in settings; running without SAR.');
            }
            runSyntra(file, sarEnabled ? ['run', file, '--sar'] : ['run', file]);
        })
    );

    // 3. Build Native Standalone Binary
    context.subscriptions.push(
        vscode.commands.registerCommand('syntra.buildNative', () => {
            const file = getActiveSynFile();
            if (!file) return;

            runSyntra(file, ['build', file]);
        })
    );

    // 4. Check File
    context.subscriptions.push(
        vscode.commands.registerCommand('syntra.checkFile', () => {
            const file = getActiveSynFile();
            if (!file) return;

            runSyntra(file, ['check', file]);
        })
    );

    // 5. Autonomous Experimentation (SECE)
    context.subscriptions.push(
        vscode.commands.registerCommand('syntra.experiment', () => {
            const file = getActiveSynFile();
            if (!file) return;

            runSyntra(file, ['experiment', file, '--iterations', '10']);
        })
    );

    // 6. Format Document
    context.subscriptions.push(
        vscode.commands.registerCommand('syntra.format', () => {
            vscode.commands.executeCommand('editor.action.formatDocument');
        })
    );

    // 7. Restart LSP Server
    context.subscriptions.push(
        vscode.commands.registerCommand('syntra.restartLsp', () => {
            client.start();
            vscode.window.showInformationMessage('Syntra Language Server restarted.');
        })
    );
}

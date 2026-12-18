/**
 * @fileoverview VS Code Debug Adapter Protocol (DAP) integration for Syntra.
 *
 * Connects VS Code's native Run & Debug UI (`F5`, breakpoints, call stack, variables,
 * watch/hover evaluation, Debug Console output) to `syn debug --dap`.
 */

import * as vscode from 'vscode';
import * as path from 'path';
import { SyntraLspClient } from './client';

export class SyntraDebugAdapterDescriptorFactory implements vscode.DebugAdapterDescriptorFactory {
    constructor(private readonly client: SyntraLspClient) {}

    public createDebugAdapterDescriptor(
        _session: vscode.DebugSession,
        _executable: vscode.DebugAdapterExecutable | undefined
    ): vscode.ProviderResult<vscode.DebugAdapterDescriptor> {
        if (!vscode.workspace.isTrusted) {
            vscode.window.showWarningMessage(
                'Syntra Debug: Debugging is disabled in untrusted workspaces. Trust the workspace to launch syn debug --dap.'
            );
            return undefined;
        }
        const binary = this.client.resolveSynBinary();
        return new vscode.DebugAdapterExecutable(binary, ['debug', '--dap']);
    }
}

export class SyntraDebugConfigurationProvider implements vscode.DebugConfigurationProvider {
    public async resolveDebugConfiguration(
        folder: vscode.WorkspaceFolder | undefined,
        config: vscode.DebugConfiguration,
        _token?: vscode.CancellationToken
    ): Promise<vscode.DebugConfiguration | undefined> {
        // Support F5 with no launch.json present
        if (!config.type && !config.request && !config.name) {
            const editor = vscode.window.activeTextEditor;
            if (editor && editor.document.languageId === 'syntra') {
                if (editor.document.isUntitled) {
                    vscode.window.showWarningMessage('Save this Syntra file before starting the debugger.');
                    return undefined;
                }
                if (editor.document.isDirty) {
                    await editor.document.save();
                }
                config.type = 'syntra';
                config.name = 'Debug Current Syntra File';
                config.request = 'launch';
                config.program = editor.document.fileName;
                config.stopOnEntry = false;
            } else {
                vscode.window.showWarningMessage('Open a Syntra (.syn) file to debug.');
                return undefined;
            }
        }

        if (!config.program) {
            const editor = vscode.window.activeTextEditor;
            if (editor && editor.document.languageId === 'syntra' && !editor.document.isUntitled) {
                config.program = editor.document.fileName;
            } else {
                vscode.window.showErrorMessage('Syntra Debug: Missing "program" path in launch configuration.');
                return undefined;
            }
        }

        if (!config.cwd) {
            config.cwd = folder ? folder.uri.fsPath : path.dirname(config.program);
        }

        return config;
    }

    public provideDebugConfigurations(
        _folder: vscode.WorkspaceFolder | undefined,
        _token?: vscode.CancellationToken
    ): vscode.ProviderResult<vscode.DebugConfiguration[]> {
        return [
            {
                type: 'syntra',
                request: 'launch',
                name: 'Debug Current Syntra File',
                program: '${file}',
                stopOnEntry: false,
                args: [],
            },
        ];
    }
}

export function registerDebugger(
    context: vscode.ExtensionContext,
    client: SyntraLspClient
): void {
    context.subscriptions.push(
        vscode.debug.registerDebugAdapterDescriptorFactory(
            'syntra',
            new SyntraDebugAdapterDescriptorFactory(client)
        ),
        vscode.debug.registerDebugConfigurationProvider(
            'syntra',
            new SyntraDebugConfigurationProvider()
        )
    );
}

/**
 * @fileoverview VS Code Task Provider for Syntra (`build`, `test`, `check`, `run`, `doc`).
 */

import * as vscode from 'vscode';
import { SyntraLspClient } from './client';

export interface SyntraTaskDefinition extends vscode.TaskDefinition {
    command: 'run' | 'build' | 'test' | 'check' | 'doc';
    file?: string;
    args?: string[];
}

export class SyntraTaskProvider implements vscode.TaskProvider {
    public static readonly TaskType = 'syntra';

    constructor(private readonly client: SyntraLspClient) {}

    public provideTasks(_token?: vscode.CancellationToken): vscode.Task[] {
        const folders = vscode.workspace.workspaceFolders;
        if (!folders || folders.length === 0) return [];

        const activeDoc = vscode.window.activeTextEditor?.document.languageId === 'syntra'
            ? vscode.window.activeTextEditor.document
            : undefined;
        const activeFile = activeDoc ? activeDoc.fileName : undefined;
        const folder = (activeDoc && vscode.workspace.getWorkspaceFolder(activeDoc.uri)) || folders[0];

        const tasks: vscode.Task[] = [
            this.buildTask(folder, 'test (interpreter)', { type: 'syntra', command: 'test' }, vscode.TaskGroup.Test),
            this.buildTask(
                folder,
                'test (native)',
                { type: 'syntra', command: 'test', args: ['--native'] },
                vscode.TaskGroup.Test
            ),
        ];

        if (activeFile) {
            tasks.push(
                this.buildTask(
                    folder,
                    'build active file',
                    { type: 'syntra', command: 'build', file: activeFile },
                    vscode.TaskGroup.Build
                ),
                this.buildTask(
                    folder,
                    'build active file (debug -g --debug-map)',
                    { type: 'syntra', command: 'build', file: activeFile, args: ['-g', '--debug-map'] },
                    vscode.TaskGroup.Build
                ),
                this.buildTask(
                    folder,
                    'check active file',
                    { type: 'syntra', command: 'check', file: activeFile },
                    vscode.TaskGroup.Build
                ),
                this.buildTask(
                    folder,
                    'run active file',
                    { type: 'syntra', command: 'run', file: activeFile }
                )
            );
        }

        return tasks;
    }

    private static readonly AllowedCommands = new Set(['run', 'build', 'test', 'check', 'doc']);

    public resolveTask(task: vscode.Task, _token?: vscode.CancellationToken): vscode.Task | undefined {
        if (!vscode.workspace.isTrusted) {
            return undefined;
        }
        const def = task.definition as SyntraTaskDefinition;
        if (
            def &&
            def.type === SyntraTaskProvider.TaskType &&
            typeof def.command === 'string' &&
            SyntraTaskProvider.AllowedCommands.has(def.command)
        ) {
            if (def.file !== undefined && typeof def.file !== 'string') {
                return undefined;
            }
            if (def.args !== undefined) {
                if (
                    !Array.isArray(def.args) ||
                    !def.args.every((a) => typeof a === 'string' && a !== '--allow-ffi' && !a.startsWith('--allow-ffi='))
                ) {
                    return undefined;
                }
            }
            const scope = task.scope || vscode.TaskScope.Workspace;
            return this.buildTask(scope, task.name || `syn ${def.command}`, def, task.group);
        }
        return undefined;
    }

    private buildTask(
        scope: vscode.WorkspaceFolder | vscode.TaskScope,
        label: string,
        definition: SyntraTaskDefinition,
        group?: vscode.TaskGroup
    ): vscode.Task {
        const binary = this.client.resolveSynBinary();
        const cliArgs: string[] = [definition.command];
        if (definition.file) {
            cliArgs.push(definition.file);
        }
        if (Array.isArray(definition.args)) {
            cliArgs.push(...definition.args);
        }

        const exec = new vscode.ProcessExecution(binary, cliArgs);
        const task = new vscode.Task(
            definition,
            scope,
            label,
            'Syntra',
            exec,
            ['$syntra']
        );
        if (group) {
            task.group = group;
        }
        return task;
    }
}

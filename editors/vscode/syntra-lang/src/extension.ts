/**
 * @fileoverview Syntra Visual Studio Code / Cursor Extension Entry Point.
 *
 * Bootstraps the Language Server Protocol (LSP) client, registers all language providers,
 * debugger adapter (`syn debug --dap`), workspace task provider, Test Explorer controller,
 * status bar widget, and command palette actions.
 *
 * @author Syntra Language Engineering Team
 * @version 0.2.0
 */

import * as vscode from 'vscode';
import { SyntraLspClient } from './client';
import { SyntraCompletionProvider } from './completion';
import { SyntraHoverProvider } from './hover';
import { SyntraSignatureHelpProvider } from './signatureHelp';
import { SyntraFormattingProvider } from './formatting';
import { SyntraDefinitionProvider } from './definition';
import { SyntraDocumentSymbolProvider } from './symbols';
import {
    SYNTRA_SEMANTIC_TOKENS_LEGEND,
    SyntraCodeActionProvider,
    SyntraDocumentHighlightProvider,
    SyntraFoldingRangeProvider,
    SyntraReferenceProvider,
    SyntraRenameProvider,
    SyntraSemanticTokensProvider,
    SyntraWorkspaceSymbolProvider,
} from './lspProviders';
import { registerDebugger } from './debugger';
import { SyntraTaskProvider } from './tasks';
import { registerTestController } from './testRunner';
import { registerCommands } from './commands';
import { SyntraStatusBar } from './statusbar';

let client: SyntraLspClient | null = null;

export function activate(context: vscode.ExtensionContext): void {
    const diagnosticCollection = vscode.languages.createDiagnosticCollection('syntra');
    context.subscriptions.push(diagnosticCollection);

    client = new SyntraLspClient(context, diagnosticCollection);
    context.subscriptions.push(client);
    client.start();
    if (typeof vscode.workspace.onDidGrantWorkspaceTrust === 'function') {
        context.subscriptions.push(
            vscode.workspace.onDidGrantWorkspaceTrust(() => {
                client?.start();
            })
        );
    }

    const formattingProvider = new SyntraFormattingProvider(client);

    // Document Synchronization & Save Formatting Events
    context.subscriptions.push(
        vscode.workspace.onDidOpenTextDocument((doc) => {
            if (doc.languageId === 'syntra') {
                client?.syncDocumentOpen(doc);
            }
        }),
        vscode.workspace.onDidChangeTextDocument((e) => {
            if (e.document.languageId === 'syntra') {
                client?.syncDocumentChange(e);
            }
        }),
        vscode.workspace.onDidSaveTextDocument((doc) => {
            if (doc.languageId === 'syntra') {
                client?.syncDocumentSave(doc);
            }
        }),
        vscode.workspace.onDidCloseTextDocument((doc) => {
            if (doc.languageId === 'syntra') {
                client?.syncDocumentClose(doc);
            }
        }),
        vscode.workspace.onWillSaveTextDocument((e) => {
            if (e.document.languageId === 'syntra') {
                const config = vscode.workspace.getConfiguration('syntra');
                if (config.get<boolean>('format.onSave', false)) {
                    const tokenSource = new vscode.CancellationTokenSource();
                    e.waitUntil(
                        formattingProvider
                            .provideDocumentFormattingEdits(
                                e.document,
                                { tabSize: 4, insertSpaces: true },
                                tokenSource.token
                            )
                            .finally(() => tokenSource.dispose())
                    );
                }
            }
        }),
        vscode.workspace.onDidChangeConfiguration((e) => {
            if (e.affectsConfiguration('syntra.lsp.path') || e.affectsConfiguration('syntra.lsp.enabled')) {
                const enabled = vscode.workspace.getConfiguration('syntra').get<boolean>('lsp.enabled', true);
                if (enabled) {
                    client?.start();
                } else {
                    client?.stop();
                }
            }
        })
    );

    // 1. Completion Provider (single registration with clean trigger characters)
    const completionProvider = new SyntraCompletionProvider(client);
    context.subscriptions.push(
        vscode.languages.registerCompletionItemProvider('syntra', completionProvider, '.', ':', '"')
    );

    // 2. Hover Provider
    context.subscriptions.push(
        vscode.languages.registerHoverProvider('syntra', new SyntraHoverProvider(client))
    );

    // 3. Signature Help Provider
    context.subscriptions.push(
        vscode.languages.registerSignatureHelpProvider(
            'syntra',
            new SyntraSignatureHelpProvider(client),
            '(',
            ','
        )
    );

    // 4. Document Formatting Provider
    context.subscriptions.push(
        vscode.languages.registerDocumentFormattingEditProvider('syntra', formattingProvider)
    );

    // 5. Definition Provider
    context.subscriptions.push(
        vscode.languages.registerDefinitionProvider('syntra', new SyntraDefinitionProvider(client))
    );

    // 6. Document Symbol Provider (Outline & Breadcrumbs)
    context.subscriptions.push(
        vscode.languages.registerDocumentSymbolProvider('syntra', new SyntraDocumentSymbolProvider(client))
    );

    // 7. Full LSP IDE Providers (References, Rename, Highlights, Folding, Semantic Tokens, Code Actions, Workspace Symbols)
    context.subscriptions.push(
        vscode.languages.registerReferenceProvider('syntra', new SyntraReferenceProvider(client)),
        vscode.languages.registerRenameProvider('syntra', new SyntraRenameProvider(client)),
        vscode.languages.registerDocumentHighlightProvider('syntra', new SyntraDocumentHighlightProvider(client)),
        vscode.languages.registerFoldingRangeProvider('syntra', new SyntraFoldingRangeProvider(client)),
        vscode.languages.registerDocumentSemanticTokensProvider(
            'syntra',
            new SyntraSemanticTokensProvider(client),
            SYNTRA_SEMANTIC_TOKENS_LEGEND
        ),
        vscode.languages.registerCodeActionsProvider(
            'syntra',
            new SyntraCodeActionProvider(client),
            { providedCodeActionKinds: SyntraCodeActionProvider.providedCodeActionKinds }
        ),
        vscode.languages.registerWorkspaceSymbolProvider(new SyntraWorkspaceSymbolProvider(client))
    );

    // 8. Debugger (DAP), Tasks, Test Explorer, Status Bar & Commands
    registerDebugger(context, client);
    context.subscriptions.push(
        vscode.tasks.registerTaskProvider(SyntraTaskProvider.TaskType, new SyntraTaskProvider(client))
    );
    registerTestController(context, client);
    new SyntraStatusBar(context, client);
    registerCommands(context, client);
}

export function deactivate(): void {
    if (client) {
        client.dispose();
        client = null;
    }
}

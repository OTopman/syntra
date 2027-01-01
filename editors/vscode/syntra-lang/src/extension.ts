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
import { SyntraFormattingProvider, SyntraRangeFormattingProvider } from './formatting';
import { SyntraDefinitionProvider } from './definition';
import { SyntraDocumentSymbolProvider } from './symbols';
import {
    SYNTRA_SEMANTIC_TOKENS_LEGEND,
    SyntraCallHierarchyProvider,
    SyntraCodeActionProvider,
    SyntraCodeLensProvider,
    SyntraDocumentHighlightProvider,
    SyntraFoldingRangeProvider,
    SyntraImplementationProvider,
    SyntraInlayHintsProvider,
    SyntraReferenceProvider,
    SyntraRenameProvider,
    SyntraSelectionRangeProvider,
    SyntraSemanticTokensProvider,
    SyntraTypeDefinitionProvider,
    SyntraTypeHierarchyProvider,
    SyntraWorkspaceSymbolProvider,
} from './lspProviders';
import { registerDebugger } from './debugger';
import { SyntraTaskProvider } from './tasks';
import { registerTestController } from './testRunner';
import { registerCommands } from './commands';
import { SyntraStatusBar } from './statusbar';
import { registerKestrelSchemaSupport } from './kestrelSchema';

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
        }),
        vscode.workspace.onDidChangeWorkspaceFolders((e) => {
            client?.notifyWorkspaceFoldersChanged(e);
        })
    );

    // Watch workspace `.syn`, `Package.syn`, `syntra.toml`, and `syntra.lock` changes on disk
    // (e.g. after `syn install` or `syn kestrel generate`) so LSP caches and diagnostics auto-refresh.
    const fileWatcher = vscode.workspace.createFileSystemWatcher('**/*.{syn,sy,toml,lock}');
    context.subscriptions.push(
        fileWatcher,
        fileWatcher.onDidCreate((uri) => client?.notifyWatchedFilesChanged([{ uri: uri.toString(), type: 1 }])),
        fileWatcher.onDidChange((uri) => client?.notifyWatchedFilesChanged([{ uri: uri.toString(), type: 2 }])),
        fileWatcher.onDidDelete((uri) => client?.notifyWatchedFilesChanged([{ uri: uri.toString(), type: 3 }]))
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

    // 4. Document & Range Formatting Providers
    context.subscriptions.push(
        vscode.languages.registerDocumentFormattingEditProvider('syntra', formattingProvider),
        vscode.languages.registerDocumentRangeFormattingEditProvider(
            'syntra',
            new SyntraRangeFormattingProvider(client)
        )
    );

    // 5. Definition, Type Definition & Implementation Providers
    context.subscriptions.push(
        vscode.languages.registerDefinitionProvider('syntra', new SyntraDefinitionProvider(client)),
        vscode.languages.registerTypeDefinitionProvider('syntra', new SyntraTypeDefinitionProvider(client)),
        vscode.languages.registerImplementationProvider('syntra', new SyntraImplementationProvider(client))
    );

    // 6. Document Symbol Provider (Outline & Breadcrumbs)
    context.subscriptions.push(
        vscode.languages.registerDocumentSymbolProvider('syntra', new SyntraDocumentSymbolProvider(client))
    );

    // 7. Full Tier-1 LSP IDE Providers (References, Rename, Highlights, Folding, Selection Range,
    //    Semantic Tokens, Code Actions, Inlay Hints, CodeLens, Call/Type Hierarchy, Workspace Symbols)
    context.subscriptions.push(
        vscode.languages.registerReferenceProvider('syntra', new SyntraReferenceProvider(client)),
        vscode.languages.registerRenameProvider('syntra', new SyntraRenameProvider(client)),
        vscode.languages.registerDocumentHighlightProvider('syntra', new SyntraDocumentHighlightProvider(client)),
        vscode.languages.registerFoldingRangeProvider('syntra', new SyntraFoldingRangeProvider(client)),
        vscode.languages.registerSelectionRangeProvider('syntra', new SyntraSelectionRangeProvider(client)),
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
        vscode.languages.registerInlayHintsProvider('syntra', new SyntraInlayHintsProvider(client)),
        vscode.languages.registerCodeLensProvider('syntra', new SyntraCodeLensProvider(client)),
        vscode.languages.registerCallHierarchyProvider('syntra', new SyntraCallHierarchyProvider(client)),
        vscode.languages.registerTypeHierarchyProvider('syntra', new SyntraTypeHierarchyProvider(client)),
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

    // 9. Full Type-Safe Kestrel Schema (*.kestrel) IntelliSense, Diagnostics, Hover, Definition & Rename
    registerKestrelSchemaSupport(context);
}

export function deactivate(): void {
    if (client) {
        client.dispose();
        client = null;
    }
}

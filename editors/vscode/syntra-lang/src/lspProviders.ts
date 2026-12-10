/**
 * @fileoverview Additional LSP-backed VS Code language providers:
 * References, Rename, Document Highlights, Folding Ranges, Semantic Tokens,
 * Code Actions (Quick Fixes), and Workspace Symbols.
 */

import * as vscode from 'vscode';
import { SyntraLspClient } from './client';

export const SYNTRA_SEMANTIC_TOKENS_LEGEND = new vscode.SemanticTokensLegend(
    ['class', 'interface', 'function', 'method', 'property', 'parameter', 'variable', 'type', 'keyword'],
    ['declaration', 'static']
);

function toVscodeRange(raw: any): vscode.Range {
    return new vscode.Range(
        Math.max(0, Number(raw?.start?.line) || 0),
        Math.max(0, Number(raw?.start?.character) || 0),
        Math.max(0, Number(raw?.end?.line) || 0),
        Math.max(0, Number(raw?.end?.character) || 0)
    );
}

export class SyntraReferenceProvider implements vscode.ReferenceProvider {
    constructor(private readonly client: SyntraLspClient) {}

    public async provideReferences(
        document: vscode.TextDocument,
        position: vscode.Position,
        context: vscode.ReferenceContext,
        token: vscode.CancellationToken
    ): Promise<vscode.Location[]> {
        if (!this.client.isRunning()) return [];
        try {
            const res = await this.client.sendRequest(
                'textDocument/references',
                {
                    textDocument: { uri: document.uri.toString() },
                    position: { line: position.line, character: position.character },
                    context: { includeDeclaration: context.includeDeclaration },
                },
                token
            );
            if (!Array.isArray(res)) return [];
            return res
                .filter((loc) => loc && typeof loc.uri === 'string' && loc.range)
                .map((loc) => new vscode.Location(vscode.Uri.parse(loc.uri), toVscodeRange(loc.range)));
        } catch {
            return [];
        }
    }
}

export class SyntraRenameProvider implements vscode.RenameProvider {
    constructor(private readonly client: SyntraLspClient) {}

    public async prepareRename(
        document: vscode.TextDocument,
        position: vscode.Position,
        token: vscode.CancellationToken
    ): Promise<{ range: vscode.Range; placeholder: string }> {
        if (!this.client.isRunning()) {
            throw new Error('Syntra Language Server is not running.');
        }
        const res = await this.client.sendRequest(
            'textDocument/prepareRename',
            {
                textDocument: { uri: document.uri.toString() },
                position: { line: position.line, character: position.character },
            },
            token
        );
        if (!res || !res.range) {
            throw new Error('Cannot rename this symbol.');
        }
        return {
            range: toVscodeRange(res.range),
            placeholder: String(res.placeholder || ''),
        };
    }

    public async provideRenameEdits(
        document: vscode.TextDocument,
        position: vscode.Position,
        newName: string,
        token: vscode.CancellationToken
    ): Promise<vscode.WorkspaceEdit | null> {
        if (!this.client.isRunning()) return null;
        try {
            const res = await this.client.sendRequest(
                'textDocument/rename',
                {
                    textDocument: { uri: document.uri.toString() },
                    position: { line: position.line, character: position.character },
                    newName,
                },
                token
            );
            if (!res || !res.changes || typeof res.changes !== 'object') return null;
            const edit = new vscode.WorkspaceEdit();
            for (const [uriStr, edits] of Object.entries<any>(res.changes)) {
                if (!Array.isArray(edits)) continue;
                const uri = vscode.Uri.parse(uriStr);
                for (const e of edits) {
                    if (e && e.range && typeof e.newText === 'string') {
                        edit.replace(uri, toVscodeRange(e.range), e.newText);
                    }
                }
            }
            return edit;
        } catch {
            return null;
        }
    }
}

export class SyntraDocumentHighlightProvider implements vscode.DocumentHighlightProvider {
    constructor(private readonly client: SyntraLspClient) {}

    public async provideDocumentHighlights(
        document: vscode.TextDocument,
        position: vscode.Position,
        token: vscode.CancellationToken
    ): Promise<vscode.DocumentHighlight[]> {
        if (!this.client.isRunning()) return [];
        try {
            const res = await this.client.sendRequest(
                'textDocument/documentHighlight',
                {
                    textDocument: { uri: document.uri.toString() },
                    position: { line: position.line, character: position.character },
                },
                token
            );
            if (!Array.isArray(res)) return [];
            return res
                .filter((h) => h && h.range)
                .map((h) => new vscode.DocumentHighlight(toVscodeRange(h.range), vscode.DocumentHighlightKind.Text));
        } catch {
            return [];
        }
    }
}

export class SyntraFoldingRangeProvider implements vscode.FoldingRangeProvider {
    constructor(private readonly client: SyntraLspClient) {}

    public async provideFoldingRanges(
        document: vscode.TextDocument,
        _context: vscode.FoldingContext,
        token: vscode.CancellationToken
    ): Promise<vscode.FoldingRange[]> {
        if (!this.client.isRunning()) return [];
        try {
            const res = await this.client.sendRequest(
                'textDocument/foldingRange',
                { textDocument: { uri: document.uri.toString() } },
                token
            );
            if (!Array.isArray(res)) return [];
            return res
                .filter((r) => r && typeof r.startLine === 'number' && typeof r.endLine === 'number')
                .map((r) => new vscode.FoldingRange(
                    r.startLine,
                    r.endLine,
                    r.kind === 'comment'
                        ? vscode.FoldingRangeKind.Comment
                        : r.kind === 'imports'
                            ? vscode.FoldingRangeKind.Imports
                            : vscode.FoldingRangeKind.Region
                ));
        } catch {
            return [];
        }
    }
}

export class SyntraSemanticTokensProvider implements vscode.DocumentSemanticTokensProvider {
    constructor(private readonly client: SyntraLspClient) {}

    public async provideDocumentSemanticTokens(
        document: vscode.TextDocument,
        token: vscode.CancellationToken
    ): Promise<vscode.SemanticTokens | null> {
        if (!this.client.isRunning()) return null;
        try {
            const res = await this.client.sendRequest(
                'textDocument/semanticTokens/full',
                { textDocument: { uri: document.uri.toString() } },
                token
            );
            if (!res || !Array.isArray(res.data)) return null;
            return new vscode.SemanticTokens(new Uint32Array(res.data));
        } catch {
            return null;
        }
    }
}

export class SyntraCodeActionProvider implements vscode.CodeActionProvider {
    public static readonly providedCodeActionKinds = [vscode.CodeActionKind.QuickFix];

    constructor(private readonly client: SyntraLspClient) {}

    public async provideCodeActions(
        document: vscode.TextDocument,
        range: vscode.Range | vscode.Selection,
        context: vscode.CodeActionContext,
        token: vscode.CancellationToken
    ): Promise<vscode.CodeAction[]> {
        if (!this.client.isRunning()) return [];
        try {
            const res = await this.client.sendRequest(
                'textDocument/codeAction',
                {
                    textDocument: { uri: document.uri.toString() },
                    range: {
                        start: { line: range.start.line, character: range.start.character },
                        end: { line: range.end.line, character: range.end.character },
                    },
                    context: {
                        diagnostics: context.diagnostics.map((d) => ({
                            range: {
                                start: { line: d.range.start.line, character: d.range.start.character },
                                end: { line: d.range.end.line, character: d.range.end.character },
                            },
                            message: d.message,
                            code: typeof d.code === 'object' ? d.code.value : d.code,
                            source: d.source,
                        })),
                    },
                },
                token
            );
            if (!Array.isArray(res)) return [];
            const actions: vscode.CodeAction[] = [];
            for (const raw of res) {
                if (!raw || typeof raw.title !== 'string') continue;
                const action = new vscode.CodeAction(raw.title, vscode.CodeActionKind.QuickFix);
                if (raw.edit && raw.edit.changes && typeof raw.edit.changes === 'object') {
                    const wsEdit = new vscode.WorkspaceEdit();
                    for (const [uriStr, edits] of Object.entries<any>(raw.edit.changes)) {
                        if (!Array.isArray(edits)) continue;
                        const targetUri = vscode.Uri.parse(uriStr);
                        for (const e of edits) {
                            if (e && e.range && typeof e.newText === 'string') {
                                wsEdit.replace(targetUri, toVscodeRange(e.range), e.newText);
                            }
                        }
                    }
                    action.edit = wsEdit;
                }
                actions.push(action);
            }
            return actions;
        } catch {
            return [];
        }
    }
}

export class SyntraWorkspaceSymbolProvider implements vscode.WorkspaceSymbolProvider {
    constructor(private readonly client: SyntraLspClient) {}

    public async provideWorkspaceSymbols(
        query: string,
        token: vscode.CancellationToken
    ): Promise<vscode.SymbolInformation[]> {
        if (!this.client.isRunning()) return [];
        try {
            const res = await this.client.sendRequest('workspace/symbol', { query }, token);
            if (!Array.isArray(res)) return [];
            return res
                .filter((s) => s && typeof s.name === 'string' && s.location?.uri && s.location?.range)
                .map((s) => new vscode.SymbolInformation(
                    s.name,
                    Math.max(0, (Number(s.kind) || 1) - 1),
                    s.containerName || '',
                    new vscode.Location(vscode.Uri.parse(s.location.uri), toVscodeRange(s.location.range))
                ));
        } catch {
            return [];
        }
    }
}

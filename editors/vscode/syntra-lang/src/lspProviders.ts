/**
 * @fileoverview Additional LSP-backed VS Code language providers:
 * References, Rename, Document Highlights, Folding Ranges, Semantic Tokens,
 * Code Actions (Quick Fixes), and Workspace Symbols.
 */

import * as vscode from 'vscode';
import { SyntraLspClient } from './client';

export const SYNTRA_SEMANTIC_TOKENS_LEGEND = new vscode.SemanticTokensLegend(
    ['class', 'interface', 'enum', 'enumMember', 'namespace', 'function', 'method', 'property', 'parameter', 'variable', 'type', 'keyword'],
    ['declaration', 'static', 'readonly', 'async']
);

function toVscodeRange(raw: any): vscode.Range {
    return new vscode.Range(
        Math.max(0, Number(raw?.start?.line) || 0),
        Math.max(0, Number(raw?.start?.character) || 0),
        Math.max(0, Number(raw?.end?.line) || 0),
        Math.max(0, Number(raw?.end?.character) || 0)
    );
}

function toLocationOrLinkList(res: any): vscode.Location[] | vscode.LocationLink[] | null {
    const items = Array.isArray(res) ? res : (res ? [res] : []);
    if (items.length === 0) return null;
    const links: vscode.LocationLink[] = [];
    const locs: vscode.Location[] = [];
    for (const item of items) {
        if (!item || typeof item !== 'object') continue;
        if (typeof item.targetUri === 'string' && (item.targetRange || item.targetSelectionRange)) {
            const link: vscode.LocationLink = {
                targetUri: vscode.Uri.parse(item.targetUri),
                targetRange: toVscodeRange(item.targetRange || item.targetSelectionRange),
            };
            if (item.targetSelectionRange) {
                link.targetSelectionRange = toVscodeRange(item.targetSelectionRange);
            }
            if (item.originSelectionRange) {
                link.originSelectionRange = toVscodeRange(item.originSelectionRange);
            }
            links.push(link);
        } else if (typeof item.uri === 'string' && item.range) {
            locs.push(new vscode.Location(vscode.Uri.parse(item.uri), toVscodeRange(item.range)));
        }
    }
    if (links.length > 0) return links;
    if (locs.length > 0) return locs;
    return null;
}

async function prepareLsp(client: SyntraLspClient, document?: vscode.TextDocument): Promise<boolean> {
    const ready = client.isRunning()
        || (typeof client.waitUntilReady === 'function' && (await client.waitUntilReady(1000)));
    if (!ready) return false;
    if (document && typeof client.ensureDocumentSynced === 'function') {
        client.ensureDocumentSynced(document);
    }
    return true;
}

export class SyntraReferenceProvider implements vscode.ReferenceProvider {
    constructor(private readonly client: SyntraLspClient) {}

    public async provideReferences(
        document: vscode.TextDocument,
        position: vscode.Position,
        context: vscode.ReferenceContext,
        token: vscode.CancellationToken
    ): Promise<vscode.Location[]> {
        if (!(await prepareLsp(this.client, document))) return [];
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
        if (!(await prepareLsp(this.client, document))) {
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
        if (!(await prepareLsp(this.client, document))) return null;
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
        if (!(await prepareLsp(this.client, document))) return [];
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
        if (!(await prepareLsp(this.client, document))) return [];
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
        if (!(await prepareLsp(this.client, document))) return null;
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
    public static readonly providedCodeActionKinds = [
        vscode.CodeActionKind.QuickFix,
        vscode.CodeActionKind.SourceOrganizeImports,
    ];

    constructor(private readonly client: SyntraLspClient) {}

    public async provideCodeActions(
        document: vscode.TextDocument,
        range: vscode.Range | vscode.Selection,
        context: vscode.CodeActionContext,
        token: vscode.CancellationToken
    ): Promise<vscode.CodeAction[]> {
        if (!(await prepareLsp(this.client, document))) return [];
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
                const kind = raw.kind === 'source.organizeImports'
                    ? vscode.CodeActionKind.SourceOrganizeImports
                    : vscode.CodeActionKind.QuickFix;
                const action = new vscode.CodeAction(raw.title, kind);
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
        if (!(await prepareLsp(this.client))) return [];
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

export class SyntraTypeDefinitionProvider implements vscode.TypeDefinitionProvider {
    constructor(private readonly client: SyntraLspClient) {}

    public async provideTypeDefinition(
        document: vscode.TextDocument,
        position: vscode.Position,
        token: vscode.CancellationToken
    ): Promise<vscode.Location[] | vscode.LocationLink[] | null> {
        if (!(await prepareLsp(this.client, document))) return null;
        try {
            const res = await this.client.sendRequest(
                'textDocument/typeDefinition',
                {
                    textDocument: { uri: document.uri.toString() },
                    position: { line: position.line, character: position.character },
                },
                token
            );
            return toLocationOrLinkList(res);
        } catch {
            return null;
        }
    }
}

export class SyntraImplementationProvider implements vscode.ImplementationProvider {
    constructor(private readonly client: SyntraLspClient) {}

    public async provideImplementation(
        document: vscode.TextDocument,
        position: vscode.Position,
        token: vscode.CancellationToken
    ): Promise<vscode.Location[] | vscode.LocationLink[] | null> {
        if (!(await prepareLsp(this.client, document))) return null;
        try {
            const res = await this.client.sendRequest(
                'textDocument/implementation',
                {
                    textDocument: { uri: document.uri.toString() },
                    position: { line: position.line, character: position.character },
                },
                token
            );
            return toLocationOrLinkList(res);
        } catch {
            return null;
        }
    }
}

export class SyntraInlayHintsProvider implements vscode.InlayHintsProvider {
    constructor(private readonly client: SyntraLspClient) {}

    public async provideInlayHints(
        document: vscode.TextDocument,
        range: vscode.Range,
        token: vscode.CancellationToken
    ): Promise<vscode.InlayHint[]> {
        const enabled = vscode.workspace
            .getConfiguration('syntra')
            .get<boolean>('inlayHints.enabled', true);
        if (!enabled || !(await prepareLsp(this.client, document))) return [];
        try {
            const res = await this.client.sendRequest(
                'textDocument/inlayHint',
                {
                    textDocument: { uri: document.uri.toString() },
                    range: {
                        start: { line: range.start.line, character: range.start.character },
                        end: { line: range.end.line, character: range.end.character },
                    },
                },
                token
            );
            if (!Array.isArray(res)) return [];
            const hints: vscode.InlayHint[] = [];
            for (const h of res) {
                if (!h || !h.position || typeof h.label !== 'string') continue;
                const pos = new vscode.Position(
                    Math.max(0, Number(h.position.line) || 0),
                    Math.max(0, Number(h.position.character) || 0)
                );
                const kind = h.kind === 1
                    ? vscode.InlayHintKind.Type
                    : h.kind === 2
                        ? vscode.InlayHintKind.Parameter
                        : undefined;
                const hint = new vscode.InlayHint(pos, h.label, kind);
                hint.paddingLeft = Boolean(h.paddingLeft);
                hint.paddingRight = Boolean(h.paddingRight);
                hints.push(hint);
            }
            return hints;
        } catch {
            return [];
        }
    }
}

export class SyntraCodeLensProvider implements vscode.CodeLensProvider {
    constructor(private readonly client: SyntraLspClient) {}

    public async provideCodeLenses(
        document: vscode.TextDocument,
        token: vscode.CancellationToken
    ): Promise<vscode.CodeLens[]> {
        const enabled = vscode.workspace
            .getConfiguration('syntra')
            .get<boolean>('codeLens.enabled', true);
        if (!enabled || !(await prepareLsp(this.client, document))) return [];
        try {
            const res = await this.client.sendRequest(
                'textDocument/codeLens',
                { textDocument: { uri: document.uri.toString() } },
                token
            );
            if (!Array.isArray(res)) return [];
            const lenses: vscode.CodeLens[] = [];
            for (const l of res) {
                if (!l || !l.range || !l.command || typeof l.command.title !== 'string') continue;
                const lens = new vscode.CodeLens(toVscodeRange(l.range), {
                    title: l.command.title,
                    command: String(l.command.command || ''),
                    arguments: Array.isArray(l.command.arguments) ? l.command.arguments : undefined,
                });
                lenses.push(lens);
            }
            return lenses;
        } catch {
            return [];
        }
    }
}

function toVscodeSelectionRange(raw: any): vscode.SelectionRange | null {
    if (!raw || !raw.range) return null;
    const parent = raw.parent ? toVscodeSelectionRange(raw.parent) : undefined;
    return new vscode.SelectionRange(toVscodeRange(raw.range), parent || undefined);
}

export class SyntraSelectionRangeProvider implements vscode.SelectionRangeProvider {
    constructor(private readonly client: SyntraLspClient) {}

    public async provideSelectionRanges(
        document: vscode.TextDocument,
        positions: readonly vscode.Position[],
        token: vscode.CancellationToken
    ): Promise<vscode.SelectionRange[]> {
        if (!(await prepareLsp(this.client, document))) return [];
        try {
            const res = await this.client.sendRequest(
                'textDocument/selectionRange',
                {
                    textDocument: { uri: document.uri.toString() },
                    positions: positions.map((p) => ({ line: p.line, character: p.character })),
                },
                token
            );
            if (!Array.isArray(res)) return [];
            return res
                .map(toVscodeSelectionRange)
                .filter((s): s is vscode.SelectionRange => s !== null);
        } catch {
            return [];
        }
    }
}

interface RawHierarchyItem {
    name: string;
    kind: number;
    detail?: string;
    uri: string;
    range: any;
    selectionRange: any;
    data?: any;
}

class SyntraCallHierarchyItem extends vscode.CallHierarchyItem {
    public readonly rawData?: any;
    constructor(raw: RawHierarchyItem) {
        super(
            Math.max(0, (Number(raw.kind) || 12) - 1),
            raw.name,
            raw.detail || '',
            vscode.Uri.parse(raw.uri),
            toVscodeRange(raw.range),
            toVscodeRange(raw.selectionRange)
        );
        this.rawData = raw.data;
    }

    public toLsp(): RawHierarchyItem {
        return {
            name: this.name,
            kind: Number(this.kind) + 1,
            detail: this.detail,
            uri: this.uri.toString(),
            range: {
                start: { line: this.range.start.line, character: this.range.start.character },
                end: { line: this.range.end.line, character: this.range.end.character },
            },
            selectionRange: {
                start: { line: this.selectionRange.start.line, character: this.selectionRange.start.character },
                end: { line: this.selectionRange.end.line, character: this.selectionRange.end.character },
            },
            data: this.rawData,
        };
    }
}

export class SyntraCallHierarchyProvider implements vscode.CallHierarchyProvider {
    constructor(private readonly client: SyntraLspClient) {}

    public async prepareCallHierarchy(
        document: vscode.TextDocument,
        position: vscode.Position,
        token: vscode.CancellationToken
    ): Promise<vscode.CallHierarchyItem[] | null> {
        if (!(await prepareLsp(this.client, document))) return null;
        try {
            const res = await this.client.sendRequest(
                'textDocument/prepareCallHierarchy',
                {
                    textDocument: { uri: document.uri.toString() },
                    position: { line: position.line, character: position.character },
                },
                token
            );
            if (!Array.isArray(res) || res.length === 0) return null;
            return res
                .filter((i) => i && typeof i.name === 'string' && typeof i.uri === 'string')
                .map((i) => new SyntraCallHierarchyItem(i));
        } catch {
            return null;
        }
    }

    public async provideCallHierarchyIncomingCalls(
        item: vscode.CallHierarchyItem,
        token: vscode.CancellationToken
    ): Promise<vscode.CallHierarchyIncomingCall[]> {
        if (!(await prepareLsp(this.client))) return [];
        try {
            const rawItem = item instanceof SyntraCallHierarchyItem
                ? item.toLsp()
                : {
                    name: item.name,
                    kind: Number(item.kind) + 1,
                    detail: item.detail,
                    uri: item.uri.toString(),
                    range: { start: item.range.start, end: item.range.end },
                    selectionRange: { start: item.selectionRange.start, end: item.selectionRange.end },
                };
            const res = await this.client.sendRequest(
                'callHierarchy/incomingCalls',
                { item: rawItem },
                token
            );
            if (!Array.isArray(res)) return [];
            return res
                .filter((c) => c && c.from && Array.isArray(c.fromRanges))
                .map((c) => new vscode.CallHierarchyIncomingCall(
                    new SyntraCallHierarchyItem(c.from),
                    c.fromRanges.map(toVscodeRange)
                ));
        } catch {
            return [];
        }
    }

    public async provideCallHierarchyOutgoingCalls(
        item: vscode.CallHierarchyItem,
        token: vscode.CancellationToken
    ): Promise<vscode.CallHierarchyOutgoingCall[]> {
        if (!(await prepareLsp(this.client))) return [];
        try {
            const rawItem = item instanceof SyntraCallHierarchyItem
                ? item.toLsp()
                : {
                    name: item.name,
                    kind: Number(item.kind) + 1,
                    detail: item.detail,
                    uri: item.uri.toString(),
                    range: { start: item.range.start, end: item.range.end },
                    selectionRange: { start: item.selectionRange.start, end: item.selectionRange.end },
                };
            const res = await this.client.sendRequest(
                'callHierarchy/outgoingCalls',
                { item: rawItem },
                token
            );
            if (!Array.isArray(res)) return [];
            return res
                .filter((c) => c && c.to && Array.isArray(c.fromRanges))
                .map((c) => new vscode.CallHierarchyOutgoingCall(
                    new SyntraCallHierarchyItem(c.to),
                    c.fromRanges.map(toVscodeRange)
                ));
        } catch {
            return [];
        }
    }
}

function toTypeHierarchyItem(raw: RawHierarchyItem): vscode.TypeHierarchyItem {
    return new vscode.TypeHierarchyItem(
        Math.max(0, (Number(raw.kind) || 5) - 1),
        raw.name,
        raw.detail || '',
        vscode.Uri.parse(raw.uri),
        toVscodeRange(raw.range),
        toVscodeRange(raw.selectionRange)
    );
}

function fromTypeHierarchyItem(item: vscode.TypeHierarchyItem): RawHierarchyItem {
    return {
        name: item.name,
        kind: Number(item.kind) + 1,
        detail: item.detail,
        uri: item.uri.toString(),
        range: {
            start: { line: item.range.start.line, character: item.range.start.character },
            end: { line: item.range.end.line, character: item.range.end.character },
        },
        selectionRange: {
            start: { line: item.selectionRange.start.line, character: item.selectionRange.start.character },
            end: { line: item.selectionRange.end.line, character: item.selectionRange.end.character },
        },
    };
}

export class SyntraTypeHierarchyProvider implements vscode.TypeHierarchyProvider {
    constructor(private readonly client: SyntraLspClient) {}

    public async prepareTypeHierarchy(
        document: vscode.TextDocument,
        position: vscode.Position,
        token: vscode.CancellationToken
    ): Promise<vscode.TypeHierarchyItem[] | null> {
        if (!(await prepareLsp(this.client, document))) return null;
        try {
            const res = await this.client.sendRequest(
                'textDocument/prepareTypeHierarchy',
                {
                    textDocument: { uri: document.uri.toString() },
                    position: { line: position.line, character: position.character },
                },
                token
            );
            if (!Array.isArray(res) || res.length === 0) return null;
            return res
                .filter((i) => i && typeof i.name === 'string' && typeof i.uri === 'string')
                .map(toTypeHierarchyItem);
        } catch {
            return null;
        }
    }

    public async provideTypeHierarchySupertypes(
        item: vscode.TypeHierarchyItem,
        token: vscode.CancellationToken
    ): Promise<vscode.TypeHierarchyItem[]> {
        if (!(await prepareLsp(this.client))) return [];
        try {
            const res = await this.client.sendRequest(
                'typeHierarchy/supertypes',
                { item: fromTypeHierarchyItem(item) },
                token
            );
            if (!Array.isArray(res)) return [];
            return res
                .filter((i) => i && typeof i.name === 'string' && typeof i.uri === 'string')
                .map(toTypeHierarchyItem);
        } catch {
            return [];
        }
    }

    public async provideTypeHierarchySubtypes(
        item: vscode.TypeHierarchyItem,
        token: vscode.CancellationToken
    ): Promise<vscode.TypeHierarchyItem[]> {
        if (!(await prepareLsp(this.client))) return [];
        try {
            const res = await this.client.sendRequest(
                'typeHierarchy/subtypes',
                { item: fromTypeHierarchyItem(item) },
                token
            );
            if (!Array.isArray(res)) return [];
            return res
                .filter((i) => i && typeof i.name === 'string' && typeof i.uri === 'string')
                .map(toTypeHierarchyItem);
        } catch {
            return [];
        }
    }
}

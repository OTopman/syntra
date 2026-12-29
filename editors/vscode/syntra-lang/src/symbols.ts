/**
 * @fileoverview Syntra Document Symbol Provider (Breadcrumbs & Outline).
 *
 * Queries the native LSP server (preserving nested children hierarchy) and falls back
 * to a block-comment-safe client-side outline extractor when offline.
 */

import * as vscode from 'vscode';
import { SyntraLspClient } from './client';
import { isManifestDocument, getManifestSymbols } from './manifest';

function structuralBraceDelta(
    line: string,
    inBlockComment: boolean
): { delta: number; closingCount: number; inBlockComment: boolean } {
    let openingCount = 0;
    let closingCount = 0;
    let inString = false;
    let escaped = false;
    let blockComment = inBlockComment;

    for (let index = 0; index < line.length; index++) {
        const character = line[index];
        if (blockComment) {
            if (character === '*' && line[index + 1] === '/') {
                blockComment = false;
                index++;
            }
            continue;
        }
        if (inString) {
            if (escaped) {
                escaped = false;
            } else if (character === '\\') {
                escaped = true;
            } else if (character === '"') {
                inString = false;
            }
            continue;
        }

        if (character === '"') {
            inString = true;
        } else if (character === '/' && line[index + 1] === '/') {
            break;
        } else if (character === '/' && line[index + 1] === '*') {
            blockComment = true;
            index++;
        } else if (character === '{') {
            openingCount++;
        } else if (character === '}') {
            closingCount++;
        }
    }

    return { delta: openingCount - closingCount, closingCount, inBlockComment: blockComment };
}

function mapLspSymbol(sym: any): vscode.DocumentSymbol | null {
    if (!sym || typeof sym.name !== 'string' || !sym.range || !sym.selectionRange) {
        return null;
    }
    const range = new vscode.Range(
        sym.range.start.line,
        sym.range.start.character,
        sym.range.end.line,
        sym.range.end.character
    );
    const selectionRange = new vscode.Range(
        sym.selectionRange.start.line,
        sym.selectionRange.start.character,
        sym.selectionRange.end.line,
        sym.selectionRange.end.character
    );
    const kind = Math.max(0, (Number(sym.kind) || 1) - 1);
    const docSym = new vscode.DocumentSymbol(sym.name, sym.detail || '', kind, range, selectionRange);
    if (Array.isArray(sym.children)) {
        docSym.children = sym.children
            .map(mapLspSymbol)
            .filter((c: vscode.DocumentSymbol | null): c is vscode.DocumentSymbol => c !== null);
    }
    return docSym;
}

export class SyntraDocumentSymbolProvider implements vscode.DocumentSymbolProvider {
    private client: SyntraLspClient;

    constructor(client: SyntraLspClient) {
        this.client = client;
    }

    public async provideDocumentSymbols(
        document: vscode.TextDocument,
        token: vscode.CancellationToken
    ): Promise<vscode.DocumentSymbol[]> {
        if (isManifestDocument(document)) {
            return getManifestSymbols(document);
        }

        if (this.client.isRunning()) {
            try {
                const res = await this.client.sendRequest(
                    'textDocument/documentSymbol',
                    { textDocument: { uri: document.uri.toString() } },
                    token
                );

                if (Array.isArray(res) && res.length > 0) {
                    const mapped = res
                        .map(mapLspSymbol)
                        .filter((s: vscode.DocumentSymbol | null): s is vscode.DocumentSymbol => s !== null);
                    if (mapped.length > 0) return mapped;
                }
            } catch (_) {}
        }

        const symbols: vscode.DocumentSymbol[] = [];
        const lines = document.getText().split('\n');

        let currentClass: vscode.DocumentSymbol | null = null;
        let currentClassBraceDepth = 0;
        let inBlockComment = false;

        for (let l = 0; l < lines.length; l++) {
            const line = lines[l];
            const trimmed = line.trim();
            const wasInBlockComment = inBlockComment;
            const braceDelta = structuralBraceDelta(line, inBlockComment);
            inBlockComment = braceDelta.inBlockComment;

            if (!wasInBlockComment) {
                const classMatch = trimmed.match(/^(?:public\s+|private\s+)?class\s+([a-zA-Z0-9_]+)/);
                const ifaceMatch = classMatch ? null : trimmed.match(/^(?:public\s+|private\s+)?interface\s+([a-zA-Z0-9_]+)/);
                const enumMatch = classMatch || ifaceMatch ? null : trimmed.match(/^(?:public\s+|private\s+)?enum\s+([a-zA-Z0-9_]+)/);
                const nsMatch = classMatch || ifaceMatch || enumMatch ? null : trimmed.match(/^(?:public\s+|private\s+)?namespace\s+([a-zA-Z0-9_]+)/);
                const fnMatch = classMatch || ifaceMatch || enumMatch || nsMatch
                    ? null
                    : trimmed.match(/^(?:public\s+|private\s+|static\s+|override\s+|async\s+)*(?:func|fn)\s+([a-zA-Z0-9_]+)\s*\(/);
                const ctorMatch = classMatch || ifaceMatch || enumMatch || nsMatch || fnMatch
                    ? null
                    : trimmed.match(/^new\s*\(/);

                if (classMatch) {
                    const range = new vscode.Range(l, 0, l, line.length);
                    const sym = new vscode.DocumentSymbol(classMatch[1], 'class', vscode.SymbolKind.Class, range, range);
                    symbols.push(sym);
                    currentClass = sym;
                    currentClassBraceDepth = 0;
                } else if (ifaceMatch) {
                    const range = new vscode.Range(l, 0, l, line.length);
                    const sym = new vscode.DocumentSymbol(ifaceMatch[1], 'interface', vscode.SymbolKind.Interface, range, range);
                    symbols.push(sym);
                    currentClass = sym;
                    currentClassBraceDepth = 0;
                } else if (enumMatch) {
                    const range = new vscode.Range(l, 0, l, line.length);
                    symbols.push(new vscode.DocumentSymbol(enumMatch[1], 'enum', vscode.SymbolKind.Enum, range, range));
                } else if (nsMatch) {
                    const range = new vscode.Range(l, 0, l, line.length);
                    symbols.push(new vscode.DocumentSymbol(nsMatch[1], 'namespace', vscode.SymbolKind.Namespace, range, range));
                } else if (fnMatch) {
                    const range = new vscode.Range(l, 0, l, line.length);
                    const kind = currentClass ? vscode.SymbolKind.Method : vscode.SymbolKind.Function;
                    const sym = new vscode.DocumentSymbol(fnMatch[1], '()', kind, range, range);
                    if (currentClass) {
                        currentClass.children.push(sym);
                    } else {
                        symbols.push(sym);
                    }
                } else if (ctorMatch && currentClass) {
                    const range = new vscode.Range(l, 0, l, line.length);
                    currentClass.children.push(
                        new vscode.DocumentSymbol('constructor', 'new()', vscode.SymbolKind.Constructor, range, range)
                    );
                }
            }

            if (currentClass) {
                currentClassBraceDepth += braceDelta.delta;
            }

            if (currentClass && currentClassBraceDepth <= 0 && braceDelta.closingCount > 0) {
                currentClass.range = new vscode.Range(currentClass.range.start.line, 0, l, line.length);
                currentClass = null;
                currentClassBraceDepth = 0;
            }
        }

        return symbols;
    }
}

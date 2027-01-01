/**
 * @fileoverview Go to Definition Provider for Syntra.
 *
 * Delegates to the LSP server (supporting Location, Location[], and LocationLink[])
 * and falls back to safe escaped-regex lexical scanning when offline.
 */

import * as vscode from 'vscode';
import { SyntraLspClient } from './client';

function escapeRegExp(value: string): string {
    return value.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

function toVscodeRange(raw: any): vscode.Range {
    return new vscode.Range(
        Math.max(0, Number(raw?.start?.line) || 0),
        Math.max(0, Number(raw?.start?.character) || 0),
        Math.max(0, Number(raw?.end?.line) || 0),
        Math.max(0, Number(raw?.end?.character) || 0)
    );
}

function isLocationLink(item: any): boolean {
    return Boolean(
        item &&
        typeof item === 'object' &&
        typeof item.targetUri === 'string' &&
        (item.targetRange || item.targetSelectionRange)
    );
}

function toLocationLink(item: any): vscode.LocationLink | null {
    if (!isLocationLink(item)) return null;
    const targetRange = toVscodeRange(item.targetRange || item.targetSelectionRange);
    const link: vscode.LocationLink = {
        targetUri: vscode.Uri.parse(item.targetUri),
        targetRange,
    };
    if (item.targetSelectionRange) {
        link.targetSelectionRange = toVscodeRange(item.targetSelectionRange);
    }
    if (item.originSelectionRange) {
        link.originSelectionRange = toVscodeRange(item.originSelectionRange);
    }
    return link;
}

function toLocation(item: any): vscode.Location | null {
    if (!item || typeof item !== 'object') return null;
    if (typeof item.uri === 'string' && item.range) {
        return new vscode.Location(vscode.Uri.parse(item.uri), toVscodeRange(item.range));
    }
    return null;
}

export class SyntraDefinitionProvider implements vscode.DefinitionProvider {
    private client: SyntraLspClient;

    constructor(client: SyntraLspClient) {
        this.client = client;
    }

    public async provideDefinition(
        document: vscode.TextDocument,
        position: vscode.Position,
        token: vscode.CancellationToken
    ): Promise<vscode.Location | vscode.Location[] | vscode.LocationLink[] | null> {
        const ready = this.client.isRunning()
            || (typeof this.client.waitUntilReady === 'function' && (await this.client.waitUntilReady(1000)));
        if (ready) {
            try {
                if (typeof this.client.ensureDocumentSynced === 'function') {
                    this.client.ensureDocumentSynced(document);
                }
                const res = await this.client.sendRequest(
                    'textDocument/definition',
                    {
                        textDocument: { uri: document.uri.toString() },
                        position: { line: position.line, character: position.character },
                    },
                    token
                );

                if (Array.isArray(res)) {
                    const links = res.map(toLocationLink).filter((l): l is vscode.LocationLink => l !== null);
                    if (links.length > 0) return links;
                    const locs = res.map(toLocation).filter((l): l is vscode.Location => l !== null);
                    if (locs.length > 0) return locs;
                } else if (isLocationLink(res)) {
                    const link = toLocationLink(res);
                    if (link) return [link];
                } else {
                    const loc = toLocation(res);
                    if (loc) return loc;
                }
            } catch (_) {}
        }

        const wordRange = document.getWordRangeAtPosition(position);
        if (!wordRange) return null;
        const targetWord = document.getText(wordRange);
        const escaped = escapeRegExp(targetWord);

        const lines = document.getText().split('\n');
        const patterns = [
            new RegExp(`\\b(?:class|custom|enum)\\s+(${escaped})\\b`),
            new RegExp(`\\binterface\\s+(${escaped})\\b`),
            new RegExp(`\\bnamespace\\s+(${escaped})\\b`),
            new RegExp(`\\b(?:async\\s+)?(?:func|fn)\\s+(${escaped})\\b`),
            new RegExp(`\\bconst\\s+[^=]+\\b(${escaped})\\s*=`),
            new RegExp(`\\blet\\s+(${escaped})\\s*=`),
            new RegExp(`^\\s*(?:[A-Z][A-Za-z0-9_.]*|int|float|bool|string|any)(?:<[^>()]*>)?(?:\\[\\])?\\??\\s+(${escaped})\\s*=`),
        ];

        for (let l = 0; l < lines.length; l++) {
            const line = lines[l];
            for (const pat of patterns) {
                const match = pat.exec(line);
                if (match && match.index !== undefined) {
                    const col = line.indexOf(targetWord, match.index);
                    if (col !== -1) {
                        return new vscode.Location(document.uri, new vscode.Position(l, col));
                    }
                }
            }
        }

        return null;
    }
}

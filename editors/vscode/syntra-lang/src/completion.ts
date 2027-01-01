/**
 * @fileoverview Syntra IntelliSense Autocompletion Provider.
 *
 * Provides context-aware completions for language keywords, standard library modules,
 * static member methods, type annotations, and Package.syn manifest configurations.
 *
 * @author Syntra Language Engineering Team
 * @version 0.1.0
 */

import * as vscode from 'vscode';
import { SyntraLspClient } from './client';
import { isManifestDocument, getManifestCompletions, getDependencyStaticMethods } from './manifest';

/**
 * Autocompletion provider for Syntra source files and package manifests.
 *
 * Combines dynamic LSP server completions with rich client-side static analysis
 * and standard library symbol catalogues.
 *
 * @since v0.1.0
 */
export class SyntraCompletionProvider implements vscode.CompletionItemProvider {
    private client: SyntraLspClient;

    constructor(client: SyntraLspClient) {
        this.client = client;
    }

    public async provideCompletionItems(
        document: vscode.TextDocument,
        position: vscode.Position,
        token: vscode.CancellationToken,
        context: vscode.CompletionContext
    ): Promise<vscode.CompletionItem[] | vscode.CompletionList> {
        const clientCompletionsEnabled = vscode.workspace
            .getConfiguration('syntra')
            .get<boolean>('intellisense.clientSideCompletions', true);
        const linePrefix = document.lineAt(position).text.substring(0, position.character);
        const trimmed = linePrefix.trim();

        // 1. Manifest Document IntelliSense (Package.syn)
        if (clientCompletionsEnabled && isManifestDocument(document)) {
            const manifestCompletions = getManifestCompletions(document, position, linePrefix);
            if (manifestCompletions.length > 0) {
                return manifestCompletions;
            }
        }

        // 2. Always query LSP server first when connected (including after '.', ':', and '"')
        let lspItems: vscode.CompletionItem[] = [];
        const lspReady = this.client.isRunning()
            || (typeof this.client.waitUntilReady === 'function' && (await this.client.waitUntilReady(1500)));
        if (lspReady) {
            try {
                if (typeof this.client.ensureDocumentSynced === 'function') {
                    this.client.ensureDocumentSynced(document);
                }
                const res = await this.client.sendRequest(
                    'textDocument/completion',
                    {
                        textDocument: { uri: document.uri.toString() },
                        position: { line: position.line, character: position.character },
                    },
                    token
                );

                let rawItems: any[] = [];
                if (Array.isArray(res)) {
                    rawItems = res;
                } else if (res && Array.isArray(res.items)) {
                    rawItems = res.items;
                }

                lspItems = rawItems
                    .filter((item) => item && typeof item.label === 'string')
                    .map((item) => {
                        let kind = vscode.CompletionItemKind.Property;
                        if (typeof item.kind === 'number') {
                            kind = Math.max(0, item.kind - 1);
                        }
                        const ci = new vscode.CompletionItem(item.label, kind);
                        ci.detail = item.detail;
                        if (typeof item.insertText === 'string') {
                            ci.insertText = item.insertTextFormat === 2
                                ? new vscode.SnippetString(item.insertText)
                                : item.insertText;
                        }
                        if (item.documentation) {
                            ci.documentation = new vscode.MarkdownString(
                                typeof item.documentation === 'object'
                                    ? item.documentation.value
                                    : String(item.documentation)
                            );
                        }
                        if (typeof item.sortText === 'string') {
                            ci.sortText = item.sortText;
                        }
                        if (typeof item.filterText === 'string') {
                            ci.filterText = item.filterText;
                        }
                        if (Array.isArray(item.additionalTextEdits)) {
                            const edits: vscode.TextEdit[] = [];
                            for (const edit of item.additionalTextEdits) {
                                if (
                                    edit &&
                                    edit.range &&
                                    edit.range.start &&
                                    edit.range.end &&
                                    typeof edit.newText === 'string'
                                ) {
                                    const range = new vscode.Range(
                                        Math.max(0, Number(edit.range.start.line) || 0),
                                        Math.max(0, Number(edit.range.start.character) || 0),
                                        Math.max(0, Number(edit.range.end.line) || 0),
                                        Math.max(0, Number(edit.range.end.character) || 0)
                                    );
                                    edits.push(vscode.TextEdit.replace(range, edit.newText));
                                }
                            }
                            if (edits.length > 0) {
                                ci.additionalTextEdits = edits;
                            }
                        }
                        return ci;
                    });
            } catch (err: any) {
                const msg = err?.message ? String(err.message) : String(err);
                if (!msg.includes('Request cancelled') && typeof this.client.getOutputChannel === 'function') {
                    this.client.getOutputChannel().appendLine(`[warn] completion request failed: ${msg}`);
                }
            }
        }

        if (!clientCompletionsEnabled) {
            return lspItems;
        }

        // 3. Context-specific client-side completions merged with LSP results
        const isSelectiveImportContext = /^\s*import\s+\{[^}]*$/.test(linePrefix);
        if (isSelectiveImportContext) {
            return lspItems;
        }
        const isImportContext = /^\s*import\s+(?:"[^"]*)?$/.test(linePrefix)
            || /^\s*import\s+\{[^}]*\}\s+from\s+"[^"]*$/.test(linePrefix);
        if (isImportContext) {
            if (lspItems.length > 0) {
                return lspItems;
            }
            return this.getImportModuleCompletions(linePrefix.includes('"'));
        }

        const isMemberAccess = /(?:[!?]?\.)[A-Za-z0-9_]*$/.test(linePrefix);
        // When LSP resolved receiver-specific members (e.g. `hero.`, `this.`, `ctx.`, `db.`, `obj!.`),
        // return them directly without polluting with unrelated generic methods.
        if (isMemberAccess && lspItems.length > 0) {
            return lspItems;
        }

        let localItems: vscode.CompletionItem[];
        if (isMemberAccess) {
            localItems = this.getMemberAccessCompletions(document, position, linePrefix, !lspReady);
        } else if (linePrefix.endsWith(':') || trimmed.endsWith(':') || /:\s*$/.test(linePrefix)) {
            localItems = lspItems.length > 0
                ? this.getTypeCompletions()
                : [
                    ...this.extractDocumentTypeItems(document),
                    ...this.getTypeCompletions(),
                ];
        } else {
            // When live LSP returned scope-accurate results, avoid merging offline
            // regex-scanned locals (which could reintroduce shadowed/out-of-scope names);
            // only merge rich client snippets and keywords not already provided by LSP.
            localItems = lspItems.length > 0
                ? this.getAllLanguageCompletions()
                : [
                    ...this.extractDocumentScopeItems(document, position),
                    ...this.getAllLanguageCompletions(),
                ];
        }

        const existingLabels = new Set(lspItems.map((i) => (typeof i.label === 'string' ? i.label : i.label.label)));
        const merged: vscode.CompletionItem[] = [...lspItems];
        for (const item of localItems) {
            const labelStr = typeof item.label === 'string' ? item.label : item.label.label;
            const baseName = labelStr.replace(/\([^)]*\)$/, '');
            if (!existingLabels.has(labelStr) && !existingLabels.has(baseName)) {
                merged.push(item);
            }
        }

        return merged;
    }

    private getImportModuleCompletions(quoted: boolean): vscode.CompletionItem[] {
        const modules: Array<[string, string]> = [
            ['web', 'HTTP web framework, App, Context, Router, WebSocket, OpenAPI & Swagger'],
            ['http', 'RFC 9110/9112 HTTP/1.1 server, client, request/response codec'],
            ['sqlite', 'Native SQLite3 driver (SqliteDb, SqliteStmt, SqliteParam)'],
            ['postgres', 'PostgreSQL v3.0 wire driver with TLS, SCRAM-SHA-256 & pooling'],
            ['json', 'RFC 8259 JSON helpers (JsonHelper)'],
            ['crypto', 'SHA-256/512, HMAC, PBKDF2, HKDF, AES-256-GCM, ChaCha20-Poly1305, Ed25519, Base64, Hex'],
            ['email', 'RFC 5322 email builder, MIME parser, DKIM, SMTP & API transports'],
            ['regex', 'Linear-time Thompson-NFA regular expression engine (Regex, RegexMatch)'],
            ['cli', 'Typed CLI flag & option parser (CliArgs, CliParser)'],
            ['datetime', 'UTC calendar & ISO-8601 datetime library (DateTime)'],
            ['compress', 'CRC-32, Adler-32, and bounded SLZ1 LZ77 compression (LzCodec)'],
            ['string_builder', 'Amortized O(n) mutable string builder (StringBuilder)'],
            ['io', 'High-level file & directory helpers'],
            ['file', 'File namespace utilities'],
            ['net', 'TCP/TLS networking helpers & IoEvents constants'],
            ['event_loop', 'Non-blocking kqueue/epoll/IOCP EventLoop & min-heap timers'],
            ['concurrency', 'Channels, ThreadPool, Mutex, AtomicInt helpers'],
            ['map', 'Map entry helpers'],
            ['system', 'System namespace utilities'],
        ];
        return modules.map(([name, desc]) => {
            const item = new vscode.CompletionItem(name, vscode.CompletionItemKind.Module);
            item.detail = desc;
            item.insertText = quoted ? name : `"${name}";`;
            return item;
        });
    }

    private extractDocumentClasses(document: vscode.TextDocument): Map<string, vscode.CompletionItem[]> {
        const text = document.getText();
        const classes = new Map<string, vscode.CompletionItem[]>();
        const classRe = /\b(?:class|custom)\s+([A-Z][A-Za-z0-9_]*)[^{]*\{/g;
        let cm: RegExpExecArray | null;
        while ((cm = classRe.exec(text)) !== null) {
            const clsName = cm[1];
            const isCustom = cm[0].trimStart().startsWith('custom');
            const bodyStart = cm.index + cm[0].length;
            let depth = 1;
            let i = bodyStart;
            while (i < text.length && depth > 0) {
                const ch = text[i];
                if (ch === '{') depth++;
                else if (ch === '}') depth--;
                i++;
            }
            const body = text.slice(bodyStart, Math.max(bodyStart, i - 1));
            const members: vscode.CompletionItem[] = [];
            const seen = new Set<string>();

            if (isCustom) {
                const dtoFieldRe = /^\s*([a-zA-Z_][A-Za-z0-9_]*)\s*:\s*([A-Za-z0-9_<>\[\],\s]+)/gm;
                let fm: RegExpExecArray | null;
                while ((fm = dtoFieldRe.exec(body)) !== null) {
                    if (seen.has(fm[1])) continue;
                    seen.add(fm[1]);
                    members.push(this.createProperty(fm[1], fm[2].trim(), `Field of custom DTO ${clsName}.`));
                }
            } else {
                const methodRe = /\b(?:public\s+|private\s+)?(?:static\s+)?(?:override\s+)?(?:async\s+)?(?:func|fn)\s+([A-Za-z_][A-Za-z0-9_]*)\s*\(([^)]*)\)(?:\s*:\s*([A-Za-z0-9_<>\[\],\s=>()]+))?/g;
                let mm: RegExpExecArray | null;
                while ((mm = methodRe.exec(body)) !== null) {
                    const name = mm[1];
                    if (seen.has(name)) continue;
                    seen.add(name);
                    const params = (mm[2] || '').trim();
                    const ret = (mm[3] || 'void').trim();
                    const argNames = params
                        ? params.split(',').map((p, idx) => `\${${idx + 1}:${p.trim().split(/\s+/).pop() || 'arg'}}`).join(', ')
                        : '';
                    members.push(this.createMethod(`${name}(${params})`, ret, `Method of class ${clsName}.`, `${name}(${argNames})`));
                }

                // Class fields at depth 0 inside the class body
                let brace = 0;
                for (const rawLine of body.split('\n')) {
                    const stripped = rawLine.replace(/\/\/.*$/, '').trim();
                    if (brace === 0 && stripped.endsWith(';') && !stripped.includes('(')) {
                        const fieldMatch = stripped.match(/^(?:public\s+|private\s+)?(?:static\s+)?([A-Za-z_][A-Za-z0-9_<>\[\],\s]*?)\s+([a-zA-Z_][A-Za-z0-9_]*)\s*(?:=.*)?;$/);
                        if (fieldMatch && !seen.has(fieldMatch[2])) {
                            seen.add(fieldMatch[2]);
                            members.push(this.createProperty(fieldMatch[2], fieldMatch[1].trim(), `Field of class ${clsName}.`));
                        }
                    }
                    for (const ch of stripped) {
                        if (ch === '{') brace++;
                        else if (ch === '}') brace = Math.max(0, brace - 1);
                    }
                }
            }
            classes.set(clsName, members);
        }
        const enumRe = /\b(?:public\s+|private\s+)?enum\s+([A-Z][A-Za-z0-9_]*)[^{]*\{/g;
        let em: RegExpExecArray | null;
        while ((em = enumRe.exec(text)) !== null) {
            const enumName = em[1];
            const bodyStart = em.index + em[0].length;
            let depth = 1;
            let i = bodyStart;
            while (i < text.length && depth > 0) {
                const ch = text[i];
                if (ch === '{') depth++;
                else if (ch === '}') depth--;
                i++;
            }
            const body = text.slice(bodyStart, Math.max(bodyStart, i - 1));
            const members: vscode.CompletionItem[] = [];
            const seen = new Set<string>();
            for (const line of body.split('\n')) {
                const stripped = line.trim();
                if (!stripped || stripped.startsWith('//') || stripped.startsWith('/*')) continue;
                const mMatch = stripped.match(/^(?:public\s+|private\s+)?(?:static\s+)?(?:func|fn)\s+([A-Za-z_][A-Za-z0-9_]*)\s*\(([^)]*)\)(?:\s*:\s*([A-Za-z0-9_<>\[\]\?,\s=>()]+))?/);
                if (mMatch) {
                    if (!seen.has(mMatch[1])) {
                        seen.add(mMatch[1]);
                        const ret = (mMatch[3] || 'void').trim();
                        members.push(this.createMethod(`${mMatch[1]}(${mMatch[2].trim()})`, ret, `Method of enum ${enumName}.`, `${mMatch[1]}($0)`));
                    }
                    continue;
                }
                const vMatch = stripped.match(/^([A-Z][A-Za-z0-9_]*)(?:\s*\(([^)]*)\))?\s*,?$/);
                if (vMatch && !seen.has(vMatch[1])) {
                    seen.add(vMatch[1]);
                    const payload = vMatch[2]?.trim();
                    const item = new vscode.CompletionItem(
                        payload ? `${vMatch[1]}(${payload})` : vMatch[1],
                        vscode.CompletionItemKind.EnumMember
                    );
                    item.detail = payload ? `${enumName}.${vMatch[1]}(${payload})` : `${enumName}.${vMatch[1]}`;
                    item.insertText = payload ? new vscode.SnippetString(`${vMatch[1]}($0)`) : vMatch[1];
                    members.push(item);
                }
            }
            if (!seen.has('toString')) {
                members.push(this.createMethod('toString()', 'string', `Formats ${enumName} variant as a string.`, 'toString()'));
            }
            classes.set(enumName, members);
        }

        return classes;
    }

    private extractDocumentTypeItems(document: vscode.TextDocument): vscode.CompletionItem[] {
        const text = document.getText();
        const items: vscode.CompletionItem[] = [];
        const seen = new Set<string>();
        const declRe = /\b(class|custom|interface)\s+([A-Z][A-Za-z0-9_]*)/g;
        let m: RegExpExecArray | null;
        while ((m = declRe.exec(text)) !== null) {
            if (seen.has(m[2])) continue;
            seen.add(m[2]);
            const kind = m[1] === 'interface'
                ? vscode.CompletionItemKind.Interface
                : vscode.CompletionItemKind.Class;
            const item = new vscode.CompletionItem(m[2], kind);
            item.detail = `${m[1]} ${m[2]}`;
            items.push(item);
        }
        return items;
    }

    private scanBraceScopedLocals(
        document: vscode.TextDocument,
        position: vscode.Position
    ): Array<{ name: string; typeName: string; isArray: boolean; isConst: boolean; isParam: boolean }> {
        const keywords = new Set([
            'if', 'else', 'while', 'for', 'return', 'throw', 'try', 'catch', 'finally',
            'func', 'fn', 'async', 'await', 'class', 'custom', 'interface', 'namespace',
            'import', 'new', 'public', 'private', 'static', 'override', 'extends',
            'implements', 'const', 'break', 'continue', 'in', 'true', 'false', 'this', 'super',
        ]);
        const textBefore = document.getText(new vscode.Range(new vscode.Position(0, 0), position));
        type Binding = { name: string; typeName: string; isArray: boolean; isConst: boolean; isParam: boolean };
        const scopes: Binding[][] = [[]];
        let pendingParams: Binding[] = [];

        const parsePair = (seg: string): { typeName: string; isArray: boolean; name: string; isConst: boolean } | null => {
            const cleaned = seg.trim();
            const isConst = /^const\s+/.test(cleaned);
            const noConst = cleaned.replace(/^const\s+/, '').trim();
            const m = noConst.match(/^([A-Z][A-Za-z0-9_]*|[a-zA-Z_][A-Za-z0-9_]*\.[A-Z][A-Za-z0-9_]*|string|int|float|bool|any|func|fn)(?:<[^>()]*>)?(\[\])?\??\s+([a-zA-Z_][A-Za-z0-9_]*)$/);
            if (!m || keywords.has(m[3])) return null;
            return { typeName: m[1].replace(/\./g, '_'), isArray: Boolean(m[2]), name: m[3], isConst };
        };

        for (const rawLine of textBefore.split('\n')) {
            // Strip single-line comment outside strings
            let code = rawLine;
            let inS = false;
            let esc = false;
            for (let i = 0; i < rawLine.length; i++) {
                const ch = rawLine[i];
                if (inS) {
                    if (esc) esc = false;
                    else if (ch === '\\') esc = true;
                    else if (ch === '"') inS = false;
                } else if (ch === '"') {
                    inS = true;
                } else if (ch === '/' && rawLine[i + 1] === '/') {
                    code = rawLine.slice(0, i);
                    break;
                }
            }
            const trimmed = code.trim();

            // Extract typed parameters from `func (...)`, `new(...)`, or `(Type param) =>`
            if (trimmed.includes('(') && (trimmed.includes('func ') || trimmed.includes('fn ') || trimmed.includes('new(') || trimmed.includes('=>'))) {
                let pos = 0;
                while (pos < trimmed.length) {
                    const openIdx = trimmed.indexOf('(', pos);
                    if (openIdx === -1) break;
                    let depth = 0;
                    let closeIdx = -1;
                    for (let i = openIdx; i < trimmed.length; i++) {
                        if (trimmed[i] === '(') depth++;
                        else if (trimmed[i] === ')') {
                            depth--;
                            if (depth === 0) {
                                closeIdx = i;
                                break;
                            }
                        }
                    }
                    if (closeIdx === -1) {
                        pos = openIdx + 1;
                        continue;
                    }
                    const after = trimmed.slice(closeIdx + 1).trimStart();
                    if (after.startsWith('=>') || after.startsWith(':') || after.startsWith('{')) {
                        const inner = trimmed.slice(openIdx + 1, closeIdx);
                        for (const part of inner.split(',')) {
                            const parsed = parsePair(part);
                            if (parsed) {
                                pendingParams.push({ ...parsed, isParam: true });
                            }
                        }
                    }
                    pos = closeIdx + 1;
                }
            }

            // Extract local variable declarations `Type varName = ...`
            const eqIdx = trimmed.indexOf('=');
            if (eqIdx > 0 && trimmed[eqIdx + 1] !== '=' && trimmed[eqIdx + 1] !== '>' && !trimmed.slice(0, eqIdx).includes('(')) {
                const parsed = parsePair(trimmed.slice(0, eqIdx));
                if (parsed) {
                    scopes[scopes.length - 1].push({ ...parsed, isParam: false });
                }
            }

            // Update brace stack outside strings
            inS = false;
            esc = false;
            for (let i = 0; i < trimmed.length; i++) {
                const ch = trimmed[i];
                if (inS) {
                    if (esc) esc = false;
                    else if (ch === '\\') esc = true;
                    else if (ch === '"') inS = false;
                    continue;
                }
                if (ch === '"') inS = true;
                else if (ch === '{') {
                    scopes.push(pendingParams);
                    pendingParams = [];
                } else if (ch === '}') {
                    if (scopes.length > 1) scopes.pop();
                }
            }
            if (!trimmed.includes('{') && !trimmed.endsWith(',') && !trimmed.includes('=>') && !trimmed.includes('func ') && !trimmed.includes('fn ')) {
                pendingParams = [];
            }
        }

        const out: Binding[] = [];
        for (const s of scopes) {
            out.push(...s);
        }
        return out;
    }

    private extractDocumentScopeItems(
        document: vscode.TextDocument,
        position: vscode.Position
    ): vscode.CompletionItem[] {
        const items: vscode.CompletionItem[] = [];
        const seen = new Set<string>();

        // 1. Brace-scoped in-scope local variables, constants, function parameters, and closure parameters
        const locals = this.scanBraceScopedLocals(document, position);
        for (let i = locals.length - 1; i >= 0; i--) {
            const b = locals[i];
            if (seen.has(b.name)) continue;
            seen.add(b.name);
            const ty = b.isArray ? `${b.typeName}[]` : b.typeName;
            const item = new vscode.CompletionItem(
                b.name,
                b.isConst ? vscode.CompletionItemKind.Constant : vscode.CompletionItemKind.Variable
            );
            item.detail = b.isConst ? `const ${ty} ${b.name}` : b.isParam ? `(parameter) ${ty} ${b.name}` : `${ty} ${b.name}`;
            item.sortText = `0_${b.name}`;
            items.push(item);
        }

        // 2. Top-level functions, classes, custom DTOs, interfaces, namespaces in the active file
        const fullText = document.getText();
        const fnRe = /^\s*(?:async\s+)?(?:func|fn)\s+([A-Za-z_][A-Za-z0-9_]*)\s*\(([^)]*)\)(?:\s*:\s*([A-Za-z0-9_<>\[\],\s]+))?/gm;
        let m: RegExpExecArray | null;
        while ((m = fnRe.exec(fullText)) !== null) {
            const name = m[1];
            if (seen.has(name)) continue;
            seen.add(name);
            const params = (m[2] || '').trim();
            const ret = (m[3] || 'void').trim();
            const item = new vscode.CompletionItem(name, vscode.CompletionItemKind.Function);
            item.detail = `func ${name}(${params}): ${ret}`;
            item.sortText = `1_${name}`;
            items.push(item);
        }

        for (const t of this.extractDocumentTypeItems(document)) {
            const label = typeof t.label === 'string' ? t.label : t.label.label;
            if (seen.has(label)) continue;
            seen.add(label);
            t.sortText = `1_${label}`;
            items.push(t);
        }

        return items;
    }

    private resolveLocalReceiverType(
        document: vscode.TextDocument,
        position: vscode.Position,
        receiver: string,
        isIndexed = false
    ): string | null {
        if (!receiver) return null;
        const locals = this.scanBraceScopedLocals(document, position);
        for (let i = locals.length - 1; i >= 0; i--) {
            if (locals[i].name === receiver) {
                return locals[i].isArray ? (isIndexed ? locals[i].typeName : 'Array') : locals[i].typeName;
            }
        }
        return null;
    }

    private resolveFluentChainType(
        document: vscode.TextDocument,
        position: vscode.Position,
        linePrefix: string
    ): string | null {
        // Handle array indexing like `items[0].`
        const indexMatch = linePrefix.match(/([A-Za-z_][A-Za-z0-9_]*)\[[^\]]*\]\.[A-Za-z0-9_]*$/);
        if (indexMatch) {
            return this.resolveLocalReceiverType(document, position, indexMatch[1], true);
        }

        // Handle balanced-paren call tails including nested calls like `ctx.json(Json.stringify(ok)).`
        const beforeDot = linePrefix.replace(/\.[A-Za-z0-9_]*$/, '').trimEnd();
        if (beforeDot.endsWith(')')) {
            let depth = 0;
            let openIdx = -1;
            let inStr = false;
            for (let i = beforeDot.length - 1; i >= 0; i--) {
                const ch = beforeDot[i];
                if (inStr) {
                    if (ch === '"' && beforeDot[i - 1] !== '\\') inStr = false;
                    continue;
                }
                if (ch === '"') inStr = true;
                else if (ch === ')') depth++;
                else if (ch === '(') {
                    depth--;
                    if (depth === 0) {
                        openIdx = i;
                        break;
                    }
                }
            }
            if (openIdx > 0) {
                const calleePrefix = beforeDot.slice(0, openIdx).trimEnd();
                const nameMatch = calleePrefix.match(/([A-Za-z_][A-Za-z0-9_]*)$/);
                if (nameMatch) {
                    const method = nameMatch[1];
                    const routeMethods = new Set(['get', 'post', 'put', 'patch', 'delete', 'tag', 'summary', 'description', 'request', 'body', 'response', 'responseSimple', 'with']);
                    const contextChainMethods = new Set(['status', 'setHeader', 'text', 'json', 'html', 'bytes', 'noContent', 'badRequest', 'notFound', 'sse', 'event']);
                    const stringReturnMethods = new Set(['param', 'query', 'header', 'body', 'trim', 'toUpper', 'toUpperCase', 'toLower', 'toLowerCase', 'replace', 'slice', 'substring', 'charAt', 'getText', 'columnName', 'readText', 'stringify', 'toString', 'toJson']);
                    const stmtChainMethods = new Set(['prepare', 'bindInt', 'bindFloat', 'bindText', 'bindBlob', 'bindNull', 'reset']);
                    const sbChainMethods = new Set(['append', 'appendLine', 'appendInt', 'appendFloat', 'appendBool']);
                    if (routeMethods.has(method)) return 'Route';
                    if (contextChainMethods.has(method)) return 'Context';
                    if (stmtChainMethods.has(method)) return 'SqliteStmt';
                    if (sbChainMethods.has(method)) return 'StringBuilder';
                    if (stringReturnMethods.has(method)) return 'string';
                    if (method === 'open' || method === 'openMemory') return 'SqliteDb';
                }
            }
        }
        return null;
    }

    private getMemberAccessCompletions(
        document: vscode.TextDocument,
        position: vscode.Position,
        linePrefix: string,
        allowGenericFallback = true
    ): vscode.CompletionItem[] {
        const match = linePrefix.match(/([a-zA-Z0-9_]+)[!?]?\.[a-zA-Z0-9_]*$/);
        const receiver = match ? match[1] : '';
        let resolvedType: string | null = null;
        if (receiver) {
            resolvedType = this.resolveLocalReceiverType(document, position, receiver) || receiver;
        } else {
            resolvedType = this.resolveFluentChainType(document, position, linePrefix);
        }
        if (resolvedType && resolvedType.endsWith('?')) {
            resolvedType = resolvedType.slice(0, -1);
        }

        // Check user-defined classes / custom DTOs declared in the active document first
        if (resolvedType) {
            const docClasses = this.extractDocumentClasses(document);
            const userMembers = docClasses.get(resolvedType);
            if (userMembers && userMembers.length > 0) {
                return userMembers;
            }
        }

        // Standard Modules, Stdlib Classes & Phase 3 Native Built-ins
        if (resolvedType === 'string') {
            return [
                this.createMethod('length()', 'int', 'Returns UTF-8 character count.', 'length()'),
                this.createMethod('byteLength()', 'int', 'Returns UTF-8 byte length.', 'byteLength()'),
                this.createMethod('isEmpty()', 'bool', 'Returns true if string is empty.', 'isEmpty()'),
                this.createMethod('trim()', 'string', 'Trims leading and trailing whitespace.', 'trim()'),
                this.createMethod('slice(start, end)', 'string', 'Returns substring slice.', 'slice(${1:start}, ${2:end})'),
                this.createMethod('substring(start, end)', 'string', 'Returns substring from start to end.', 'substring(${1:start}, ${2:end})'),
                this.createMethod('contains(sub)', 'bool', 'Checks if substring exists.', 'contains(${1:sub})'),
                this.createMethod('startsWith(prefix)', 'bool', 'Checks prefix.', 'startsWith(${1:prefix})'),
                this.createMethod('endsWith(suffix)', 'bool', 'Checks suffix.', 'endsWith(${1:suffix})'),
                this.createMethod('indexOf(sub)', 'int', 'Returns index of substring or -1.', 'indexOf(${1:sub})'),
                this.createMethod('replace(old, new)', 'string', 'Replaces occurrences.', 'replace(${1:old}, ${2:new})'),
                this.createMethod('split(delim)', 'string[]', 'Splits string by delimiter.', 'split(${1:delim})'),
                this.createMethod('charAt(index)', 'string', 'Returns character at index.', 'charAt(${1:index})'),
                this.createMethod('charCodeAt(index)', 'int', 'Returns Unicode code point at index.', 'charCodeAt(${1:index})'),
                this.createMethod('toUpper()', 'string', 'Converts to uppercase.', 'toUpper()'),
                this.createMethod('toLower()', 'string', 'Converts to lowercase.', 'toLower()'),
                this.createMethod('toInt()', 'int', 'Parses base-10 integer.', 'toInt()'),
            ];
        } else if (resolvedType === 'Array') {
            return [
                this.createMethod('length()', 'int', 'Returns element count.', 'length()'),
                this.createMethod('isEmpty()', 'bool', 'Returns true if empty.', 'isEmpty()'),
                this.createMethod('push(item)', 'int', 'Appends element to array.', 'push(${1:item})'),
                this.createMethod('pop()', 'T', 'Removes and returns last element.', 'pop()'),
                this.createMethod('get(index)', 'T', 'Returns element at index.', 'get(${1:index})'),
                this.createMethod('getOrNull(index)', 'T?', 'Returns element at index, or null if out of bounds.', 'getOrNull(${1:index})'),
                this.createMethod('firstOrNull()', 'T?', 'Returns the first element, or null if empty.', 'firstOrNull()'),
                this.createMethod('lastOrNull()', 'T?', 'Returns the last element, or null if empty.', 'lastOrNull()'),
                this.createMethod('set(index, value)', 'void', 'Sets element at index.', 'set(${1:index}, ${2:value})'),
                this.createMethod('join(sep)', 'string', 'Joins string elements with separator.', 'join(${1:","})'),
                this.createMethod('contains(item)', 'bool', 'Checks if element exists.', 'contains(${1:item})'),
                this.createMethod('map(fn)', 'Array', 'Transforms elements.', 'map(${1:fn})'),
                this.createMethod('filter(fn)', 'Array', 'Filters elements.', 'filter(${1:fn})'),
                this.createMethod('reduce(init, fn)', 'T', 'Reduces elements.', 'reduce(${1:init}, ${2:fn})'),
                this.createMethod('forEach(fn)', 'void', 'Iterates over elements.', 'forEach(${1:fn})'),
            ];
        } else if (resolvedType === 'Map') {
            return [
                this.createMethod('set(key, value)', 'void', 'Inserts or updates entry.', 'set(${1:key}, ${2:value})'),
                this.createMethod('get(key)', 'V', 'Gets value for key.', 'get(${1:key})'),
                this.createMethod('getOrNull(key)', 'V?', 'Gets value for key, or null if absent.', 'getOrNull(${1:key})'),
                this.createMethod('has(key)', 'bool', 'Checks if key exists.', 'has(${1:key})'),
                this.createMethod('delete(key)', 'bool', 'Removes key.', 'delete(${1:key})'),
                this.createMethod('remove(key)', 'bool', 'Removes key.', 'remove(${1:key})'),
                this.createMethod('len()', 'int', 'Returns number of entries.', 'len()'),
                this.createMethod('size()', 'int', 'Returns number of entries.', 'size()'),
                this.createMethod('keys()', 'K[]', 'Returns array of keys.', 'keys()'),
                this.createMethod('values()', 'V[]', 'Returns array of values.', 'values()'),
                this.createMethod('clear()', 'void', 'Clears all entries.', 'clear()'),
            ];
        } else if (resolvedType === 'System') {
            return this.getSystemMembers();
        } else if (resolvedType === 'Math') {
            return this.getMathMembers();
        } else if (resolvedType === 'File') {
            return this.getFileMembers();
        } else if (resolvedType === 'Dir') {
            return this.getDirMembers();
        } else if (resolvedType === 'Signal') {
            return this.getSignalMembers();
        } else if (resolvedType === 'Crypto') {
            return this.getCryptoMembers();
        } else if (resolvedType === 'Mutex') {
            return this.getMutexMembers();
        } else if (resolvedType === 'AtomicInt') {
            return this.getAtomicIntMembers();
        } else if (resolvedType === 'Sqlite') {
            return this.getSqliteMembers();
        } else if (resolvedType === 'TcpListener') {
            return this.getTcpListenerMembers();
        } else if (resolvedType === 'TcpStream') {
            return this.getTcpStreamMembers();
        } else if (resolvedType === 'IoPoller') {
            return this.getIoPollerMembers();
        } else if (resolvedType === 'Json') {
            return this.getJsonMembers();
        } else if (
            resolvedType === 'Error' ||
            resolvedType === 'NullReferenceError' ||
            resolvedType === 'IndexOutOfBoundsError' ||
            resolvedType === 'DivisionByZeroError' ||
            resolvedType === 'ValueError' ||
            resolvedType === 'IoError' ||
            resolvedType === 'NetworkError' ||
            resolvedType === 'TimeoutError' ||
            resolvedType === 'DatabaseError'
        ) {
            return this.getErrorMembers();
        } else if (resolvedType === 'StackFrame') {
            return this.getStackFrameMembers();
        } else if (resolvedType === 'Task') {
            return this.getTaskMembers();
        } else if (resolvedType === 'Channel') {
            return this.getChannelMembers();
        } else if (resolvedType === 'ThreadPool') {
            return this.getThreadPoolMembers();
        } else if (resolvedType === 'CliArgs') {
            return this.getCliArgsMembers();
        } else if (resolvedType === 'DateTime') {
            return this.getDateTimeMembers();
        } else if (resolvedType === 'Regex') {
            return this.getRegexMembers();
        } else if (resolvedType === 'Crc32' || resolvedType === 'Adler32') {
            return this.getChecksumMembers();
        } else if (resolvedType === 'LzCodec') {
            return this.getLzCodecMembers();
        } else if (resolvedType === 'App') {
            return this.getAppMembers();
        } else if (resolvedType === 'Context') {
            return this.getContextMembers();
        } else if (resolvedType === 'Route') {
            return this.getRouteMembers();
        } else if (resolvedType === 'SqliteDb') {
            return this.getSqliteDbMembers();
        } else if (resolvedType === 'SqliteStmt') {
            return this.getSqliteStmtMembers();
        } else if (resolvedType === 'SqliteParam') {
            return this.getSqliteParamMembers();
        } else if (resolvedType === 'PgClient' || resolvedType === 'PgPool') {
            return this.getPgMembers();
        } else if (resolvedType === 'HttpClient' || resolvedType === 'HttpServer' || resolvedType === 'HttpRequest' || resolvedType === 'HttpResponse') {
            return this.getHttpStdlibMembers(resolvedType);
        } else if (resolvedType === 'StringBuilder') {
            return this.getStringBuilderMembers();
        } else if (resolvedType === 'Sha256' || resolvedType === 'Sha512' || resolvedType === 'HmacSha256' || resolvedType === 'Hex' || resolvedType === 'Base64' || resolvedType === 'Ed25519' || resolvedType === 'Aes256Gcm' || resolvedType === 'ChaCha20Poly1305') {
            return this.getCryptoStdlibMembers(resolvedType);
        } else if (receiver === 'Dependency') {
            return getDependencyStaticMethods();
        }

        if (!allowGenericFallback) {
            return [];
        }

        // Generic collection / string methods (offline fallback only)
        return [
            this.createMethod('length()', 'int', 'Returns the length or element count.', 'length()'),
            this.createMethod('push(item)', 'void', 'Appends an element to the array.', 'push(${1:item})'),
            this.createMethod('pop()', 'item', 'Removes and returns the last element.', 'pop()'),
            this.createMethod('get(key_or_index)', 'value', 'Retrieves value by index or map key.', 'get(${1:index})'),
            this.createMethod('set(key_or_index, value)', 'void', 'Sets value at index or map key.', 'set(${1:key}, ${2:val})'),
            this.createMethod('has(key)', 'bool', 'Checks if key exists in map or set.', 'has(${1:key})'),
            this.createMethod('delete(key)', 'bool', 'Deletes key from map.', 'delete(${1:key})'),
            this.createMethod('contains(item)', 'bool', 'Checks if item exists in collection or substring in string.', 'contains(${1:item})'),
            this.createMethod('keys()', 'string[]', 'Returns array of map keys.', 'keys()'),
            this.createMethod('values()', 'any[]', 'Returns array of map values.', 'values()'),
            this.createMethod('substring(start, end)', 'string', 'Returns substring from start to end index.', 'substring(${1:start}, ${2:end})'),
            this.createMethod('toUpper()', 'string', 'Converts string to uppercase.', 'toUpper()'),
            this.createMethod('toLower()', 'string', 'Converts string to lowercase.', 'toLower()'),
            this.createMethod('trim()', 'string', 'Trims whitespace from both ends.', 'trim()'),
            this.createMethod('split(delim)', 'string[]', 'Splits string by delimiter.', 'split(${1:delim})'),
            this.createMethod('send(msg)', 'void', 'Sends message through channel.', 'send(${1:msg})'),
            this.createMethod('recv()', 'msg', 'Receives message from channel.', 'recv()'),
            this.createMethod('join()', 'result', 'Awaits task completion and returns result.', 'join()'),
            this.createMethod('isDone()', 'bool', 'Returns true if task execution has finished.', 'isDone()'),
        ];
    }

    private getSystemMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('println(msg)', 'void', 'Prints message to standard output with trailing newline.', 'println(${1:"message"});'),
            this.createMethod('print(msg)', 'void', 'Prints message to standard output without newline.', 'print(${1:"message"});'),
            this.createMethod('args()', 'string[]', 'Returns CLI command-line arguments.', 'args()'),
            this.createMethod('exit(code)', 'void', 'Terminates the process with exit code.', 'exit(${1:0});'),
            this.createMethod('timeMs()', 'int', 'Returns current Unix epoch time in milliseconds.', 'timeMs()'),
            this.createMethod('monotonicMs()', 'int', 'Returns milliseconds from a monotonic clock origin.', 'monotonicMs()'),
            this.createMethod('getEnv(key)', 'string', 'Reads an environment variable value.', 'getEnv(${1:"VAR_NAME"})'),
            this.createMethod('getEnvOrNull(key)', 'string?', 'Reads an environment variable value, or null if unset.', 'getEnvOrNull(${1:"VAR_NAME"})'),
            this.createMethod('arch()', 'string', 'Returns the host CPU architecture string.', 'arch()'),
            this.createMethod('secureRandomBytes(len)', 'int[]', 'Generates CSPRNG random bytes from OS entropy.', 'secureRandomBytes(${1:32})'),
        ];
    }

    private getMathMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('sqrt(x)', 'float', 'Computes the square root of x.', 'sqrt(${1:x})'),
            this.createMethod('pow(base, exp)', 'float', 'Computes base raised to power exp.', 'pow(${1:base}, ${2:exp})'),
            this.createMethod('abs(x)', 'float', 'Returns absolute value of x.', 'abs(${1:x})'),
            this.createMethod('min(a, b)', 'number', 'Returns the smaller of two numbers.', 'min(${1:a}, ${2:b})'),
            this.createMethod('max(a, b)', 'number', 'Returns the greater of two numbers.', 'max(${1:a}, ${2:b})'),
            this.createMethod('floor(x)', 'int', 'Rounds down to nearest integer.', 'floor(${1:x})'),
            this.createMethod('ceil(x)', 'int', 'Rounds up to nearest integer.', 'ceil(${1:x})'),
            this.createMethod('sin(x)', 'float', 'Computes sine of angle in radians.', 'sin(${1:x})'),
            this.createMethod('cos(x)', 'float', 'Computes cosine of angle in radians.', 'cos(${1:x})'),
            this.createMethod('tan(x)', 'float', 'Computes tangent of angle in radians.', 'tan(${1:x})'),
            this.createProperty('PI', 'float', 'The mathematical constant π ≈ 3.141592653589793'),
            this.createProperty('E', 'float', 'Euler\'s number e ≈ 2.718281828459045'),
        ];
    }

    private getFileMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('readText(path)', 'string', 'Reads entire file into a UTF-8 string; runtime errors are catchable.', 'readText(${1:"path/to/file"})'),
            this.createMethod('writeText(path, content)', 'bool', 'Writes string content to target file path.', 'writeText(${1:"path/to/file"}, ${2:content})'),
            this.createMethod('appendText(path, content)', 'bool', 'Appends string content to target file path.', 'appendText(${1:"path/to/file"}, ${2:content})'),
            this.createMethod('readBytes(path)', 'int[]', 'Reads binary file contents as a byte array (up to 64 MiB).', 'readBytes(${1:"path/to/file"})'),
            this.createMethod('writeBytes(path, data)', 'bool', 'Writes raw bytes to target file path.', 'writeBytes(${1:"path/to/file"}, ${2:bytes})'),
            this.createMethod('exists(path)', 'bool', 'Checks if target file exists.', 'exists(${1:"path/to/file"})'),
            this.createMethod('isFile(path)', 'bool', 'Returns true if path is a regular file.', 'isFile(${1:"path/to/file"})'),
            this.createMethod('isDir(path)', 'bool', 'Returns true if path is a directory.', 'isDir(${1:"path/to/dir"})'),
            this.createMethod('delete(path)', 'bool', 'Deletes file at path.', 'delete(${1:"path/to/file"})'),
            this.createMethod('size(path)', 'int', 'Returns file size in bytes, or -1 if missing.', 'size(${1:"path/to/file"})'),
            this.createMethod('modifiedMs(path)', 'int', 'Returns file modification timestamp in Unix epoch ms.', 'modifiedMs(${1:"path/to/file"})'),
            this.createMethod('readLines(path)', 'string[]', 'Reads file and splits into lines.', 'readLines(${1:"path/to/file"})'),
            this.createMethod('canonicalPath(path)', 'string', 'Resolves canonical absolute filesystem path.', 'canonicalPath(${1:"path/to/file"})'),
        ];
    }

    private getDirMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('exists(path)', 'bool', 'Checks if directory exists.', 'exists(${1:"path/to/dir"})'),
            this.createMethod('create(path)', 'bool', 'Creates directory and any missing parent directories.', 'create(${1:"path/to/dir"})'),
            this.createMethod('list(path)', 'string[]', 'Lists sorted directory entry names (excluding . and ..).', 'list(${1:"path/to/dir"})'),
            this.createMethod('remove(path)', 'bool', 'Removes directory at path.', 'remove(${1:"path/to/dir"})'),
        ];
    }

    private getSignalMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('trapShutdown()', 'void', 'Installs async-signal-safe SIGINT/SIGTERM shutdown handler.', 'trapShutdown()'),
            this.createMethod('shouldShutdown()', 'bool', 'Lock-free check whether SIGINT or SIGTERM was received.', 'shouldShutdown()'),
            this.createMethod('reset()', 'void', 'Resets the shutdown signal flag.', 'reset()'),
        ];
    }

    private getMutexMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('lock()', 'void', 'Acquires the mutual exclusion lock (STW-GC safe).', 'lock()'),
            this.createMethod('unlock()', 'void', 'Releases the mutual exclusion lock.', 'unlock()'),
            this.createMethod('tryLock()', 'bool', 'Attempts to acquire the lock without blocking.', 'tryLock()'),
        ];
    }

    private getAtomicIntMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('load()', 'int', 'Atomically loads the 64-bit integer value.', 'load()'),
            this.createMethod('store(val)', 'void', 'Atomically stores a 64-bit integer value.', 'store(${1:val})'),
            this.createMethod('fetchAdd(delta)', 'int', 'Atomically adds delta and returns the previous value.', 'fetchAdd(${1:1})'),
            this.createMethod('fetchSub(delta)', 'int', 'Atomically subtracts delta and returns the previous value.', 'fetchSub(${1:1})'),
            this.createMethod('compareExchange(expected, desired)', 'bool', 'Atomically updates value if equal to expected.', 'compareExchange(${1:expected}, ${2:desired})'),
        ];
    }

    private getCryptoMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('sha256(text)', 'string', 'Computes 64-char lowercase SHA-256 hex digest.', 'sha256(${1:text})'),
            this.createMethod('sha256Bytes(data)', 'int[]', 'Computes raw 32-byte SHA-256 digest.', 'sha256Bytes(${1:data})'),
            this.createMethod('sha512(text)', 'string', 'Computes 128-char lowercase SHA-512 hex digest.', 'sha512(${1:text})'),
            this.createMethod('sha512Bytes(data)', 'int[]', 'Computes raw 64-byte SHA-512 digest.', 'sha512Bytes(${1:data})'),
            this.createMethod('hmacSha256(key, msg)', 'string', 'Computes HMAC-SHA256 lowercase hex MAC.', 'hmacSha256(${1:key}, ${2:msg})'),
            this.createMethod('hmacSha256Bytes(key, msg)', 'int[]', 'Computes raw 32-byte HMAC-SHA256 MAC.', 'hmacSha256Bytes(${1:key}, ${2:msg})'),
            this.createMethod('hmacSha512(key, msg)', 'string', 'Computes HMAC-SHA512 lowercase hex MAC.', 'hmacSha512(${1:key}, ${2:msg})'),
            this.createMethod('pbkdf2Sha256(password, salt, iterations, dkLen)', 'int[]', 'Derives key bytes using PBKDF2-HMAC-SHA256.', 'pbkdf2Sha256(${1:password}, ${2:salt}, ${3:100000}, ${4:32})'),
            this.createMethod('hkdfSha256(ikm, salt, info, outLen)', 'int[]', 'Derives key bytes using RFC 5869 HKDF-SHA256.', 'hkdfSha256(${1:ikm}, ${2:salt}, ${3:info}, ${4:32})'),
            this.createMethod('constantTimeEquals(a, b)', 'bool', 'Constant-time byte/string equality comparison.', 'constantTimeEquals(${1:a}, ${2:b})'),
            this.createMethod('aeadEncrypt(key, nonce, plaintext, aad)', 'int[]', 'Encrypts using RFC 8439 ChaCha20-Poly1305 AEAD.', 'aeadEncrypt(${1:key}, ${2:nonce}, ${3:plaintext}, ${4:aad})'),
            this.createMethod('aeadDecrypt(key, nonce, ctAndTag, aad)', 'int[]', 'Authenticates & decrypts ChaCha20-Poly1305 AEAD.', 'aeadDecrypt(${1:key}, ${2:nonce}, ${3:ctAndTag}, ${4:aad})'),
            this.createMethod('aesGcmEncrypt(key, nonce, plaintext, aad)', 'int[]', 'Encrypts using constant-time AES-256-GCM AEAD.', 'aesGcmEncrypt(${1:key}, ${2:nonce}, ${3:plaintext}, ${4:aad})'),
            this.createMethod('aesGcmDecrypt(key, nonce, ctAndTag, aad)', 'int[]', 'Authenticates & decrypts constant-time AES-256-GCM AEAD.', 'aesGcmDecrypt(${1:key}, ${2:nonce}, ${3:ctAndTag}, ${4:aad})'),
            this.createMethod('ed25519Keypair(seed)', 'int[]', 'Derives 32-byte Ed25519 public key from 32-byte seed.', 'ed25519Keypair(${1:seed})'),
            this.createMethod('ed25519Sign(seed, msg)', 'int[]', 'Signs message bytes with RFC 8032 Ed25519.', 'ed25519Sign(${1:seed}, ${2:msg})'),
            this.createMethod('ed25519Verify(pubKey, msg, sig)', 'bool', 'Verifies RFC 8032 Ed25519 signature.', 'ed25519Verify(${1:pubKey}, ${2:msg}, ${3:sig})'),
            this.createMethod('randomBytes(len)', 'int[]', 'Generates CSPRNG random bytes.', 'randomBytes(${1:32})'),
        ];
    }

    private getSqliteMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('open(path)', 'int', 'Opens SQLite3 database handle.', 'open(${1:":memory:"})'),
            this.createMethod('close(db)', 'void', 'Closes SQLite3 database handle.', 'close(${1:db})'),
            this.createMethod('exec(db, sql)', 'bool', 'Executes SQL statement(s).', 'exec(${1:db}, ${2:sql})'),
            this.createMethod('prepare(db, sql)', 'int', 'Prepares parameterized SQL statement.', 'prepare(${1:db}, ${2:sql})'),
            this.createMethod('bindInt(stmt, idx, val)', 'bool', 'Binds 64-bit int to 1-based parameter index.', 'bindInt(${1:stmt}, ${2:1}, ${3:val})'),
            this.createMethod('bindFloat(stmt, idx, val)', 'bool', 'Binds 64-bit float to 1-based parameter index.', 'bindFloat(${1:stmt}, ${2:1}, ${3:val})'),
            this.createMethod('bindText(stmt, idx, val)', 'bool', 'Binds UTF-8 text to 1-based parameter index.', 'bindText(${1:stmt}, ${2:1}, ${3:val})'),
            this.createMethod('bindBlob(stmt, idx, bytes)', 'bool', 'Binds binary BLOB byte array to 1-based parameter index.', 'bindBlob(${1:stmt}, ${2:1}, ${3:bytes})'),
            this.createMethod('bindNull(stmt, idx)', 'bool', 'Binds SQL NULL to 1-based parameter index.', 'bindNull(${1:stmt}, ${2:1})'),
            this.createMethod('step(stmt)', 'int', 'Steps prepared statement (100=ROW, 101=DONE).', 'step(${1:stmt})'),
            this.createMethod('columnInt(stmt, col)', 'int', 'Reads integer column value.', 'columnInt(${1:stmt}, ${2:0})'),
            this.createMethod('columnFloat(stmt, col)', 'float', 'Reads float column value.', 'columnFloat(${1:stmt}, ${2:0})'),
            this.createMethod('columnText(stmt, col)', 'string', 'Reads UTF-8 text column value.', 'columnText(${1:stmt}, ${2:0})'),
            this.createMethod('columnBlob(stmt, col)', 'int[]', 'Reads binary BLOB column as byte array.', 'columnBlob(${1:stmt}, ${2:0})'),
            this.createMethod('columnIsNull(stmt, col)', 'bool', 'Returns true if column is SQL NULL.', 'columnIsNull(${1:stmt}, ${2:0})'),
            this.createMethod('columnCount(stmt)', 'int', 'Returns number of result columns.', 'columnCount(${1:stmt})'),
            this.createMethod('columnName(stmt, col)', 'string', 'Returns result column name.', 'columnName(${1:stmt}, ${2:0})'),
            this.createMethod('reset(stmt)', 'void', 'Resets prepared statement for reuse.', 'reset(${1:stmt})'),
            this.createMethod('finalize(stmt)', 'void', 'Finalizes and frees prepared statement.', 'finalize(${1:stmt})'),
            this.createMethod('changes(db)', 'int', 'Returns rows modified by last statement.', 'changes(${1:db})'),
            this.createMethod('lastInsertRowId(db)', 'int', 'Returns rowid of most recent INSERT.', 'lastInsertRowId(${1:db})'),
        ];
    }

    private getTcpListenerMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('bind(host, port)', 'TcpListener', 'Binds IPv4/IPv6 TCP listener on host:port.', 'bind(${1:"127.0.0.1"}, ${2:8080})'),
            this.createMethod('bindTls(host, port, certPem, keyPem)', 'TcpListener', 'Binds IPv4/IPv6 TLS listener.', 'bindTls(${1:"127.0.0.1"}, ${2:8443}, ${3:certPem}, ${4:keyPem})'),
            this.createMethod('listen(port)', 'TcpListener', 'Binds TCP listener on port.', 'listen(${1:8080})'),
            this.createMethod('listenTls(port, certPem, keyPem)', 'TcpListener', 'Binds TLS listener on port.', 'listenTls(${1:8443}, ${2:certPem}, ${3:keyPem})'),
            this.createMethod('accept()', 'TcpStream', 'Accepts an incoming connection.', 'accept()'),
            this.createMethod('acceptRaw()', 'TcpStream', 'Accepts raw TCP socket before worker-thread TLS handshake.', 'acceptRaw()'),
            this.createMethod('setNonBlocking(enabled)', 'void', 'Toggles non-blocking mode on the listening socket.', 'setNonBlocking(${1:true})'),
            this.createMethod('tryAccept()', 'TcpStream?', 'Non-blocking accept; returns null on EAGAIN/EWOULDBLOCK.', 'tryAccept()'),
            this.createMethod('port()', 'int', 'Returns the bound local TCP port.', 'port()'),
            this.createMethod('close()', 'void', 'Closes the listener socket.', 'close()'),
        ];
    }

    private getTcpStreamMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('connect(host, port)', 'TcpStream', 'Opens a TCP connection to host:port.', 'connect(${1:"127.0.0.1"}, ${2:80})'),
            this.createMethod('connectTls(host, port)', 'TcpStream', 'Opens a verified TLS connection to host:port.', 'connectTls(${1:"example.com"}, ${2:443})'),
            this.createMethod('startTls(host)', 'void', 'Upgrades stream to verified TLS.', 'startTls(${1:host})'),
            this.createMethod('startTlsWithCa(host, caPem)', 'void', 'Upgrades stream to TLS verified against custom CA PEM.', 'startTlsWithCa(${1:host}, ${2:caPem})'),
            this.createMethod('acceptTls(certPem, keyPem)', 'void', 'Performs server-side TLS handshake on accepted socket.', 'acceptTls(${1:certPem}, ${2:keyPem})'),
            this.createMethod('setNonBlocking(enabled)', 'void', 'Toggles non-blocking mode on this stream.', 'setNonBlocking(${1:true})'),
            this.createMethod('tryReadBytes(maxLen)', 'int[]?', 'Non-blocking binary read: int[] data, [] EOF, or null on EAGAIN.', 'tryReadBytes(${1:65536})'),
            this.createMethod('tryWriteBytes(data, offset, len)', 'int', 'Non-blocking partial binary write; returns bytes written (>= 0).', 'tryWriteBytes(${1:buf}, ${2:0}, ${3:len})'),
            this.createMethod('tryWrite(text, offset)', 'int', 'Non-blocking UTF-8 byte-offset write; returns bytes written (>= 0).', 'tryWrite(${1:text}, ${2:0})'),
            this.createMethod('startAcceptTls(certPem, keyPem)', 'int', 'Starts non-blocking server TLS handshake (0=done, 1=read, 2=write).', 'startAcceptTls(${1:certPem}, ${2:keyPem})'),
            this.createMethod('stepTlsHandshake()', 'int', 'Advances non-blocking TLS handshake (0=done, 1=read, 2=write).', 'stepTlsHandshake()'),
            this.createMethod('tlsPendingInterest()', 'int', 'Returns TLS non-blocking wait direction (0=none, 1=read, 2=write).', 'tlsPendingInterest()'),
            this.createMethod('setReadTimeout(ms)', 'void', 'Configures socket read timeout in milliseconds (0 disables).', 'setReadTimeout(${1:5000})'),
            this.createMethod('setWriteTimeout(ms)', 'void', 'Configures socket write timeout in milliseconds (0 disables).', 'setWriteTimeout(${1:5000})'),
            this.createMethod('peerAddr()', 'string', 'Returns remote peer IP:port address.', 'peerAddr()'),
            this.createMethod('localAddr()', 'string', 'Returns local bound IP:port address.', 'localAddr()'),
            this.createMethod('lastReadTimedOut()', 'bool', 'Returns true if the last read timed out (vs clean EOF).', 'lastReadTimedOut()'),
            this.createMethod('read(maxBytes)', 'string', 'Reads up to maxBytes UTF-8 string bytes.', 'read(${1:4096})'),
            this.createMethod('readBytes(maxBytes)', 'int[]', 'Reads up to maxBytes raw binary bytes.', 'readBytes(${1:4096})'),
            this.createMethod('write(text)', 'int', 'Writes UTF-8 text to socket.', 'write(${1:data})'),
            this.createMethod('writeBytes(data)', 'int', 'Writes raw binary bytes to socket.', 'writeBytes(${1:bytes})'),
            this.createMethod('readWsFrame()', 'string', 'Reads an RFC 6455 WebSocket frame.', 'readWsFrame()'),
            this.createMethod('writeWsFrame(payload)', 'int', 'Writes an RFC 6455 WebSocket text frame.', 'writeWsFrame(${1:payload})'),
            this.createMethod('close()', 'void', 'Closes the socket stream.', 'close()'),
        ];
    }

    private getIoPollerMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('backend()', 'string', 'Returns active OS poller backend ("kqueue", "epoll", or "iocp").', 'backend()'),
            this.createMethod('registerListener(listener, token, interest)', 'void', 'Registers a non-blocking TcpListener with this poller.', 'registerListener(${1:listener}, ${2:1}, ${3:1})'),
            this.createMethod('registerStream(stream, token, interest)', 'void', 'Registers a non-blocking TcpStream with this poller.', 'registerStream(${1:stream}, ${2:2}, ${3:1})'),
            this.createMethod('modifyStream(stream, token, interest)', 'void', 'Updates readiness interest mask for a registered TcpStream.', 'modifyStream(${1:stream}, ${2:2}, ${3:3})'),
            this.createMethod('deregisterListener(listener)', 'void', 'Removes a TcpListener before closing it.', 'deregisterListener(${1:listener})'),
            this.createMethod('deregisterStream(stream)', 'void', 'Removes a TcpStream before closing it.', 'deregisterStream(${1:stream})'),
            this.createMethod('poll(maxEvents, timeoutMs)', 'int[]', 'Polls ready events as packed [token0, flags0, ...] pairs.', 'poll(${1:256}, ${2:100})'),
            this.createMethod('wake()', 'void', 'Thread-safely interrupts a blocked poll() call.', 'wake()'),
            this.createMethod('close()', 'void', 'Closes the OS poller handle.', 'close()'),
        ];
    }

    private getJsonMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('stringify(obj)', 'string', 'Serializes object or array into RFC 8259 JSON string.', 'stringify(${1:object})'),
            this.createMethod('parse(str)', 'any', 'Parses JSON string into Syntra Map/Array/primitive value.', 'parse(${1:json_string})'),
            this.createMethod('parseObject(str)', 'Map<string, any>', 'Parses a JSON object strictly into a Map.', 'parseObject(${1:json_string})'),
            this.createMethod('parseArray(str)', 'any[]', 'Parses a JSON array strictly into an Array.', 'parseArray(${1:json_string})'),
            this.createMethod('parseValue(str)', 'any', 'Parses any valid RFC 8259 JSON root value.', 'parseValue(${1:json_string})'),
        ];
    }

    private getTaskMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('spawn(func)', 'Task', 'Starts a task on a separate OS thread; each task creates a thread.', 'spawn(() => {\n\t$0\n})'),
            this.createMethod('sleep(ms)', 'void', 'Blocks the current thread for the specified milliseconds.', 'sleep(${1:100})'),
        ];
    }

    private getChannelMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('select(channels)', 'int', 'Multiplexes across channels, returning ready channel index or -1.', 'select([${1:ch1}, ${2:ch2}])'),
        ];
    }

    private getThreadPoolMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('submit(fn, arg)', 'Task', 'Submits a job to the bounded worker pool.', 'submit(${1:workerFn}, ${2:arg})'),
            this.createMethod('trySubmit(fn, arg)', 'bool', 'Attempts non-blocking job admission; returns false if saturated.', 'trySubmit(${1:workerFn}, ${2:arg})'),
            this.createMethod('shutdown()', 'void', 'Gracefully shuts down the worker pool.', 'shutdown()'),
            this.createMethod('workers()', 'int', 'Returns the configured worker count.', 'workers()'),
        ];
    }

    private getCliArgsMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('parse(argv)', 'CliArgs', 'Parses CLI flags, options, and positionals.', 'parse(${1:System.args()})'),
        ];
    }

    private getDateTimeMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('nowUtc()', 'DateTime', 'Returns current UTC DateTime.', 'nowUtc()'),
            this.createMethod('fromEpochMs(ms)', 'DateTime', 'Creates a UTC DateTime from epoch milliseconds.', 'fromEpochMs(${1:ms})'),
            this.createMethod('parseIso(iso)', 'DateTime', 'Parses an ISO-8601 UTC timestamp.', 'parseIso(${1:"2026-01-01T00:00:00Z"})'),
        ];
    }

    private getRegexMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('compile(pattern)', 'Regex', 'Compiles a linear-time Thompson-NFA regular expression.', 'compile(${1:"[a-z]+"})'),
        ];
    }

    private getChecksumMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('computeString(text)', 'int', 'Computes 32-bit checksum over UTF-8 string.', 'computeString(${1:text})'),
            this.createMethod('computeBytes(data)', 'int', 'Computes 32-bit checksum over byte array.', 'computeBytes(${1:data})'),
            this.createMethod('toHex(val)', 'string', 'Formats 32-bit checksum as 8 lowercase hex chars.', 'toHex(${1:val})'),
        ];
    }

    private getLzCodecMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('compressString(text)', 'int[]', 'Compresses UTF-8 string into an SLZ1 frame.', 'compressString(${1:text})'),
            this.createMethod('decompressString(data, maxBytes)', 'string', 'Decompresses an SLZ1 frame with maxOutputBytes cap.', 'decompressString(${1:data}, ${2:65536})'),
            this.createMethod('compressBytes(data)', 'int[]', 'Compresses byte array into an SLZ1 frame.', 'compressBytes(${1:data})'),
            this.createMethod('decompressBytes(data, maxBytes)', 'int[]', 'Decompresses an SLZ1 byte frame with maxOutputBytes cap.', 'decompressBytes(${1:data}, ${2:65536})'),
        ];
    }

    private getAppMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('get(path, handler)', 'Route', 'Registers an HTTP GET route handler.', 'get(${1:"/path"}, (Context ctx) => {\n\t$0\n})'),
            this.createMethod('post(path, handler)', 'Route', 'Registers an HTTP POST route handler.', 'post(${1:"/path"}, (Context ctx) => {\n\t$0\n})'),
            this.createMethod('put(path, handler)', 'Route', 'Registers an HTTP PUT route handler.', 'put(${1:"/path"}, (Context ctx) => {\n\t$0\n})'),
            this.createMethod('patch(path, handler)', 'Route', 'Registers an HTTP PATCH route handler.', 'patch(${1:"/path"}, (Context ctx) => {\n\t$0\n})'),
            this.createMethod('delete(path, handler)', 'Route', 'Registers an HTTP DELETE route handler.', 'delete(${1:"/path"}, (Context ctx) => {\n\t$0\n})'),
            this.createMethod('use(middleware)', 'App', 'Registers global middleware executed before routes.', 'use((Context ctx) => {\n\t$0\n})'),
            this.createMethod('ws(path, handler)', 'App', 'Registers an RFC 6455 WebSocket endpoint.', 'ws(${1:"/ws"}, (WebSocket ws) => {\n\t$0\n})'),
            this.createMethod('enableOpenApi(path)', 'App', 'Exposes OpenAPI 3.0 JSON specification at path.', 'enableOpenApi(${1:"/openapi.json"})'),
            this.createMethod('enableSwagger(path)', 'App', 'Exposes interactive Swagger UI documentation at path.', 'enableSwagger(${1:"/docs"})'),
            this.createMethod('handle(req)', 'HttpResponse', 'Dispatches an HttpRequest in-process (ideal for tests).', 'handle(${1:req})'),
            this.createMethod('listen(port)', 'void', 'Starts the HTTP server on port.', 'listen(${1:8080})'),
            this.createMethod('bind(host, port)', 'void', 'Binds and starts the HTTP server on host:port.', 'bind(${1:"127.0.0.1"}, ${2:8080})'),
            this.createMethod('listenTls(port, certPem, keyPem)', 'void', 'Starts an HTTPS server on port.', 'listenTls(${1:8443}, ${2:certPem}, ${3:keyPem})'),
        ];
    }

    private getContextMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('param(name)', 'string', 'Reads a matched route path parameter.', 'param(${1:"id"})'),
            this.createMethod('query(name)', 'string', 'Reads a URL query parameter.', 'query(${1:"q"})'),
            this.createMethod('header(name)', 'string', 'Reads an HTTP request header (case-insensitive).', 'header(${1:"Authorization"})'),
            this.createMethod('body()', 'string', 'Returns the UTF-8 HTTP request body.', 'body()'),
            this.createMethod('bodyBytes()', 'int[]', 'Returns raw HTTP request body bytes.', 'bodyBytes()'),
            this.createMethod('status(code)', 'Context', 'Sets the HTTP response status code (chainable).', 'status(${1:200})'),
            this.createMethod('setHeader(name, val)', 'Context', 'Sets an HTTP response header (chainable).', 'setHeader(${1:"Content-Type"}, ${2:"application/json"})'),
            this.createMethod('json(jsonContent)', 'Context', 'Sends an application/json response.', 'json(${1:payload})'),
            this.createMethod('text(content)', 'Context', 'Sends a text/plain response.', 'text(${1:"ok"})'),
            this.createMethod('html(htmlContent)', 'Context', 'Sends a text/html response.', 'html(${1:"<h1>Hello</h1>"})'),
            this.createMethod('bytes(data, contentType)', 'Context', 'Sends a binary response.', 'bytes(${1:data}, ${2:"application/octet-stream"})'),
            this.createMethod('noContent()', 'Context', 'Sends HTTP 204 No Content.', 'noContent()'),
            this.createMethod('badRequest(message)', 'Context', 'Sends HTTP 400 Bad Request.', 'badRequest(${1:"Invalid input"})'),
            this.createMethod('notFound(message)', 'Context', 'Sends HTTP 404 Not Found.', 'notFound(${1:"Not found"})'),
            this.createMethod('sse()', 'Context', 'Configures Server-Sent Events headers.', 'sse()'),
            this.createMethod('event(eventName, data)', 'Context', 'Appends an SSE event frame.', 'event(${1:"message"}, ${2:data})'),
            this.createProperty('req', 'HttpRequest', 'Incoming HTTP request object'),
            this.createProperty('res', 'HttpResponse', 'Outgoing HTTP response object'),
        ];
    }

    private getRouteMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('tag(t)', 'Route', 'Adds an OpenAPI tag to this route.', 'tag(${1:"Tasks"})'),
            this.createMethod('summary(s)', 'Route', 'Sets the OpenAPI summary for this route.', 'summary(${1:"Summary"})'),
            this.createMethod('description(d)', 'Route', 'Sets the OpenAPI description for this route.', 'description(${1:"Description"})'),
            this.createMethod('request(schemaRef)', 'Route', 'Registers an OpenAPI request body DTO schema.', 'request(${1:Schema})'),
            this.createMethod('response(statusCode, schemaRef, desc)', 'Route', 'Registers an OpenAPI response schema.', 'response(${1:200}, ${2:Schema}, ${3:"Success"})'),
            this.createMethod('responseSimple(statusCode, desc)', 'Route', 'Registers an OpenAPI response description.', 'responseSimple(${1:204}, ${2:"No Content"})'),
            this.createMethod('with(middleware)', 'Route', 'Attaches route-level middleware.', 'with((Context ctx) => {\n\t$0\n})'),
        ];
    }

    private getSqliteDbMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('open(path)', 'SqliteDb', 'Opens a SQLite3 database file (static).', 'open(${1:"app.db"})'),
            this.createMethod('openMemory()', 'SqliteDb', 'Opens an in-memory SQLite3 database (static).', 'openMemory()'),
            this.createMethod('exec(sql)', 'void', 'Executes a SQL DDL/DML statement.', 'exec(${1:sql})'),
            this.createMethod('prepare(sql)', 'SqliteStmt', 'Prepares a parameterized SQL statement.', 'prepare(${1:sql})'),
            this.createMethod('query(sql, params)', 'Map<string, string>[]', 'Executes a parameterized query returning rows.', 'query(${1:sql}, [${2}])'),
            this.createMethod('queryTyped(sql, params)', 'Map<string, string>[]', 'Executes a typed SqliteParam[] query.', 'queryTyped(${1:sql}, [${2}])'),
            this.createMethod('executeParams(sql, params)', 'int', 'Executes parameterized DML and returns rows changed.', 'executeParams(${1:sql}, [${2}])'),
            this.createMethod('executeTyped(sql, params)', 'int', 'Executes typed SqliteParam[] DML.', 'executeTyped(${1:sql}, [${2}])'),
            this.createMethod('enableWal()', 'void', 'Enables SQLite WAL journal mode.', 'enableWal()'),
            this.createMethod('begin()', 'void', 'Begins a SQLite transaction.', 'begin()'),
            this.createMethod('commit()', 'void', 'Commits the active SQLite transaction.', 'commit()'),
            this.createMethod('rollback()', 'void', 'Rolls back the active SQLite transaction.', 'rollback()'),
            this.createMethod('changes()', 'int', 'Returns rows affected by last statement.', 'changes()'),
            this.createMethod('lastInsertRowId()', 'int', 'Returns rowid of last INSERT.', 'lastInsertRowId()'),
            this.createMethod('close()', 'void', 'Closes the SQLite database connection.', 'close()'),
        ];
    }

    private getSqliteStmtMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('bindInt(index, val)', 'SqliteStmt', 'Binds 64-bit integer to 1-based placeholder.', 'bindInt(${1:1}, ${2:val})'),
            this.createMethod('bindFloat(index, val)', 'SqliteStmt', 'Binds float to 1-based placeholder.', 'bindFloat(${1:1}, ${2:val})'),
            this.createMethod('bindText(index, val)', 'SqliteStmt', 'Binds UTF-8 string to 1-based placeholder.', 'bindText(${1:1}, ${2:val})'),
            this.createMethod('bindBlob(index, data)', 'SqliteStmt', 'Binds binary blob to 1-based placeholder.', 'bindBlob(${1:1}, ${2:bytes})'),
            this.createMethod('bindNull(index)', 'SqliteStmt', 'Binds SQL NULL to 1-based placeholder.', 'bindNull(${1:1})'),
            this.createMethod('step()', 'bool', 'Advances to next row; returns true if a row is available.', 'step()'),
            this.createMethod('run()', 'void', 'Executes statement to completion.', 'run()'),
            this.createMethod('getInt(col)', 'int', 'Reads integer column at 0-based index.', 'getInt(${1:0})'),
            this.createMethod('getFloat(col)', 'float', 'Reads float column at 0-based index.', 'getFloat(${1:0})'),
            this.createMethod('getText(col)', 'string', 'Reads string column at 0-based index.', 'getText(${1:0})'),
            this.createMethod('getBlob(col)', 'int[]', 'Reads binary blob column at 0-based index.', 'getBlob(${1:0})'),
            this.createMethod('isNull(col)', 'bool', 'Returns true if column is SQL NULL.', 'isNull(${1:0})'),
            this.createMethod('columnCount()', 'int', 'Returns column count.', 'columnCount()'),
            this.createMethod('columnName(col)', 'string', 'Returns column name at index.', 'columnName(${1:0})'),
            this.createMethod('rowMap()', 'Map<string, string>', 'Reads current row as column-name map.', 'rowMap()'),
            this.createMethod('reset()', 'SqliteStmt', 'Resets prepared statement for re-execution.', 'reset()'),
            this.createMethod('close()', 'void', 'Finalizes and closes the prepared statement.', 'close()'),
        ];
    }

    private getSqliteParamMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('ofInt(v)', 'SqliteParam', 'Creates an integer SQLite parameter.', 'ofInt(${1:v})'),
            this.createMethod('ofFloat(v)', 'SqliteParam', 'Creates a float SQLite parameter.', 'ofFloat(${1:v})'),
            this.createMethod('ofText(v)', 'SqliteParam', 'Creates a text SQLite parameter.', 'ofText(${1:v})'),
            this.createMethod('ofBlob(v)', 'SqliteParam', 'Creates a binary blob SQLite parameter.', 'ofBlob(${1:bytes})'),
            this.createMethod('ofNull()', 'SqliteParam', 'Creates a SQL NULL parameter.', 'ofNull()'),
        ];
    }

    private getPgMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('connect(host, port, user, password, db)', 'PgClient', 'Connects to PostgreSQL server.', 'connect(${1:"127.0.0.1"}, ${2:5432}, ${3:user}, ${4:password}, ${5:db})'),
            this.createMethod('connectTls(host, port, user, password, db)', 'PgClient', 'Connects to PostgreSQL over TLS.', 'connectTls(${1:host}, ${2:5432}, ${3:user}, ${4:password}, ${5:db})'),
            this.createMethod('query(sql)', 'PgResult', 'Executes a SQL query.', 'query(${1:sql})'),
            this.createMethod('queryParams(sql, params)', 'PgResult', 'Executes an Extended Query with typed PgParam[] bindings.', 'queryParams(${1:sql}, [${2}])'),
            this.createMethod('close()', 'void', 'Closes the PostgreSQL connection or pool.', 'close()'),
        ];
    }

    private getHttpStdlibMembers(typeName: string): vscode.CompletionItem[] {
        if (typeName === 'HttpResponse') {
            return [
                this.createMethod('ok(content, contentType)', 'HttpResponse', 'Builds 200 OK response.', 'ok(${1:body}, ${2:"text/plain"})'),
                this.createMethod('json(jsonContent)', 'HttpResponse', 'Builds 200 JSON response.', 'json(${1:json})'),
                this.createMethod('text(content)', 'HttpResponse', 'Builds 200 text/plain response.', 'text(${1:text})'),
                this.createMethod('created(content, contentType)', 'HttpResponse', 'Builds 201 Created response.', 'created(${1:body}, ${2:"application/json"})'),
                this.createMethod('noContent()', 'HttpResponse', 'Builds 204 No Content response.', 'noContent()'),
                this.createMethod('badRequest(msg)', 'HttpResponse', 'Builds 400 Bad Request response.', 'badRequest(${1:msg})'),
                this.createMethod('notFound(msg)', 'HttpResponse', 'Builds 404 Not Found response.', 'notFound(${1:msg})'),
                this.createMethod('getHeader(name)', 'string', 'Reads response header.', 'getHeader(${1:"Content-Type"})'),
                this.createMethod('setHeader(name, val)', 'void', 'Sets response header.', 'setHeader(${1:name}, ${2:val})'),
                this.createProperty('statusCode', 'int', 'HTTP status code'),
                this.createProperty('body', 'string', 'HTTP response body'),
            ];
        }
        if (typeName === 'HttpRequest') {
            return [
                this.createMethod('parse(raw)', 'HttpRequest', 'Parses raw HTTP/1.1 request.', 'parse(${1:raw})'),
                this.createMethod('getHeader(name)', 'string', 'Reads request header (case-insensitive).', 'getHeader(${1:"Host"})'),
                this.createProperty('method', 'string', 'HTTP method (GET, POST, etc.)'),
                this.createProperty('path', 'string', 'HTTP request path'),
                this.createProperty('body', 'string', 'HTTP request body'),
            ];
        }
        return [
            this.createMethod('get(url)', 'HttpResponse', 'Performs an HTTP/HTTPS GET request.', 'get(${1:"https://example.com"})'),
            this.createMethod('post(url, body, contentType)', 'HttpResponse', 'Performs an HTTP/HTTPS POST request.', 'post(${1:url}, ${2:body}, ${3:"application/json"})'),
            this.createMethod('send(req)', 'HttpResponse', 'Sends an HttpRequest and returns HttpResponse.', 'send(${1:req})'),
        ];
    }

    private getStringBuilderMembers(): vscode.CompletionItem[] {
        return [
            this.createMethod('append(text)', 'StringBuilder', 'Appends text (chainable).', 'append(${1:text})'),
            this.createMethod('appendLine(line)', 'StringBuilder', 'Appends text followed by newline.', 'appendLine(${1:line})'),
            this.createMethod('appendInt(value)', 'StringBuilder', 'Appends integer value.', 'appendInt(${1:value})'),
            this.createMethod('appendFloat(value)', 'StringBuilder', 'Appends float value.', 'appendFloat(${1:value})'),
            this.createMethod('appendBool(value)', 'StringBuilder', 'Appends boolean value.', 'appendBool(${1:value})'),
            this.createMethod('toString()', 'string', 'Materializes final concatenated string.', 'toString()'),
            this.createMethod('clear()', 'void', 'Clears the builder buffer.', 'clear()'),
        ];
    }

    private getCryptoStdlibMembers(typeName: string): vscode.CompletionItem[] {
        if (typeName === 'Hex') {
            return [
                this.createMethod('encode(bytes)', 'string', 'Encodes bytes as lowercase hex string.', 'encode(${1:bytes})'),
                this.createMethod('decode(hex)', 'int[]', 'Decodes hex string to bytes.', 'decode(${1:hex})'),
            ];
        }
        if (typeName === 'Base64') {
            return [
                this.createMethod('encode(data)', 'string', 'Base64-encodes bytes.', 'encode(${1:data})'),
                this.createMethod('encodeString(str)', 'string', 'Base64-encodes UTF-8 string.', 'encodeString(${1:str})'),
                this.createMethod('decode(b64)', 'int[]', 'Decodes Base64 string to bytes.', 'decode(${1:b64})'),
                this.createMethod('decodeString(b64)', 'string', 'Decodes Base64 string to UTF-8 string.', 'decodeString(${1:b64})'),
            ];
        }
        if (typeName === 'Ed25519') {
            return [
                this.createMethod('generateSeed()', 'int[]', 'Generates a 32-byte CSPRNG Ed25519 seed.', 'generateSeed()'),
                this.createMethod('publicKey(seed32)', 'int[]', 'Derives 32-byte Ed25519 public key.', 'publicKey(${1:seed})'),
                this.createMethod('sign(seed32, message)', 'int[]', 'Signs message bytes with Ed25519.', 'sign(${1:seed}, ${2:msg})'),
                this.createMethod('verify(publicKey32, message, signature64)', 'bool', 'Verifies Ed25519 signature.', 'verify(${1:pubKey}, ${2:msg}, ${3:sig})'),
            ];
        }
        if (typeName === 'Aes256Gcm' || typeName === 'ChaCha20Poly1305') {
            return [
                this.createMethod('seal(key32, nonce12, aad, plaintext)', 'int[]', 'Authenticated AEAD encryption.', 'seal(${1:key}, ${2:nonce}, ${3:aad}, ${4:plaintext})'),
                this.createMethod('open(key32, nonce12, aad, ciphertextAndTag)', 'int[]', 'Authenticated AEAD decryption.', 'open(${1:key}, ${2:nonce}, ${3:aad}, ${4:ciphertext})'),
            ];
        }
        if (typeName === 'HmacSha256') {
            return [
                this.createMethod('compute(key, message)', 'string', 'Computes HMAC-SHA256 hex MAC.', 'compute(${1:key}, ${2:msg})'),
                this.createMethod('computeBytes(keyBytes, msgBytes)', 'int[]', 'Computes raw 32-byte HMAC-SHA256.', 'computeBytes(${1:key}, ${2:msg})'),
                this.createMethod('verify(key, message, expectedHex)', 'bool', 'Constant-time HMAC-SHA256 verification.', 'verify(${1:key}, ${2:msg}, ${3:expected})'),
            ];
        }
        return [
            this.createMethod('hash(input)', 'string', 'Computes hex digest of UTF-8 string.', 'hash(${1:input})'),
            this.createMethod('digest(data)', 'int[]', 'Computes raw byte digest.', 'digest(${1:data})'),
        ];
    }

    private getErrorMembers(): vscode.CompletionItem[] {
        return [
            this.createProperty('name', 'string', 'Runtime exception class name.'),
            this.createProperty('message', 'string', 'Human-readable error description.'),
            this.createProperty('code', 'string', 'Optional machine-readable error code.'),
            this.createProperty('stack', 'string', 'Formatted multi-line stack trace.'),
            this.createProperty('frames', 'StackFrame[]', 'Structured call stack frames (most recent call first).'),
            this.createProperty('cause', 'Error?', 'Underlying wrapped cause error, or null if none (check with != null or ?.).'),
            this.createMethod('withCode(code)', 'Error', 'Attaches a machine-readable error code and returns this.', 'withCode(${1:"E_CODE"})'),
            this.createMethod('withCause(cause)', 'Error', 'Chains an underlying cause Error and returns this.', 'withCause(${1:cause})'),
            this.createMethod('hasCause()', 'bool', 'Returns true if this Error wraps an underlying cause.', 'hasCause()'),
            this.createMethod('toString()', 'string', 'Formats the error header, stack trace, and cause chain.', 'toString()'),
            this.createMethod('wrap(message, cause)', 'Error', 'Static helper creating a new Error wrapping a cause.', 'wrap(${1:"context"}, ${2:cause})'),
        ];
    }

    private getStackFrameMembers(): vscode.CompletionItem[] {
        return [
            this.createProperty('function', 'string', 'Function or Class.method name for this stack frame.'),
            this.createProperty('file', 'string', 'Source file path for this stack frame.'),
            this.createProperty('line', 'int', '1-based source line number.'),
            this.createProperty('column', 'int', '1-based source column number.'),
            this.createMethod('toString()', 'string', 'Formats the frame as "at fn (file:line:col)".', 'toString()'),
        ];
    }

    private getTypeCompletions(): vscode.CompletionItem[] {
        const types = [
            { name: 'int', desc: '64-bit signed integer' },
            { name: 'float', desc: '64-bit IEEE-754 floating-point number' },
            { name: 'bool', desc: 'Boolean value (true or false)' },
            { name: 'string', desc: 'UTF-8 string' },
            { name: 'void', desc: 'Unit / void return type' },
            { name: 'Error', desc: 'Built-in structured exception base class' },
            { name: 'StackFrame', desc: 'Structured call stack frame (Error.frames)' },
            { name: 'NullReferenceError', desc: 'Built-in Error: null dereference' },
            { name: 'IndexOutOfBoundsError', desc: 'Built-in Error: index out of bounds' },
            { name: 'DivisionByZeroError', desc: 'Built-in Error: division or modulo by zero' },
            { name: 'ValueError', desc: 'Built-in Error: invalid value or parse error' },
            { name: 'IoError', desc: 'Built-in Error: filesystem I/O failure' },
            { name: 'NetworkError', desc: 'Built-in Error: TCP/TLS/HTTP/WebSocket/SMTP failure' },
            { name: 'TimeoutError', desc: 'Built-in Error: operation timed out' },
            { name: 'DatabaseError', desc: 'Built-in Error: SQLite/PostgreSQL/MySQL failure' },
            { name: 'Array<T>', desc: 'Generic dynamically sized array', snippet: 'Array<${1:int}>' },
            { name: 'Map<K, V>', desc: 'Generic hash map key-value store', snippet: 'Map<${1:string}, ${2:any}>' },
            { name: 'Task<T>', desc: 'Asynchronous task continuation handle', snippet: 'Task<${1:void}>' },
            { name: 'Channel<T>', desc: 'Synchronization FIFO channel', snippet: 'Channel<${1:string}>' },
            { name: 'ThreadPool', desc: 'Bounded multi-worker concurrency pool' },
            { name: 'Mutex', desc: 'GC-safe mutual exclusion lock' },
            { name: 'AtomicInt', desc: 'Lock-free 64-bit atomic integer' },
            { name: 'TcpListener', desc: 'IPv4/IPv6 TCP & TLS server listener' },
            { name: 'TcpStream', desc: 'TCP, TLS, and WebSocket stream' },
            { name: 'IoPoller', desc: 'OS non-blocking event poller (kqueue / epoll / iocp)' },
            { name: 'EventLoop', desc: 'Non-blocking event loop with min-heap timers (import "event_loop")' },
            { name: 'AsyncWebSocket', desc: 'Event-driven non-blocking WebSocket (import "web")' },
            { name: 'WsCallbacks', desc: 'Callback builder for App.wsAsync (import "web")' },
            { name: 'App', desc: 'HTTP web framework application (import "web")' },
            { name: 'Context', desc: 'HTTP route request/response context (import "web")' },
            { name: 'Route', desc: 'Registered HTTP route metadata builder (import "web")' },
            { name: 'HttpRequest', desc: 'HTTP/1.1 request model (import "http")' },
            { name: 'HttpResponse', desc: 'HTTP/1.1 response model (import "http")' },
            { name: 'SqliteDb', desc: 'SQLite3 database connection (import "sqlite")' },
            { name: 'SqliteStmt', desc: 'SQLite3 prepared statement (import "sqlite")' },
            { name: 'SqliteParam', desc: 'Typed SQLite3 bind parameter (import "sqlite")' },
            { name: 'PgClient', desc: 'PostgreSQL client connection (import "postgres")' },
            { name: 'PgPool', desc: 'PostgreSQL connection pool (import "postgres")' },
            { name: 'StringBuilder', desc: 'Mutable string builder (import "string_builder")' },
            { name: 'DateTime', desc: 'UTC calendar datetime (import "datetime")' },
            { name: 'Regex', desc: 'Compiled regular expression (import "regex")' },
        ];

        return types.map((t) => {
            const item = new vscode.CompletionItem(t.name, vscode.CompletionItemKind.TypeParameter);
            item.detail = t.desc;
            if (t.snippet) {
                item.insertText = new vscode.SnippetString(t.snippet);
            }
            return item;
        });
    }

    private getAllLanguageCompletions(): vscode.CompletionItem[] {
        const items: vscode.CompletionItem[] = [];

        // 1. Keywords & Structural Declarations (strictly valid Syntra syntax)
        items.push(
            this.createSnippet('func', 'Function declaration with typed return', 'func ${1:name}(${2:params}): ${3:void} {\n\t$0\n}', vscode.CompletionItemKind.Keyword),
            this.createSnippet('func lambda', 'Inferred lambda variable declaration', 'func ${1:name} = (${2:int x}) => ${3:x};', vscode.CompletionItemKind.Keyword),
            this.createSnippet('fn', 'Function declaration (short syntax)', 'fn ${1:name}(${2:params}): ${3:void} {\n\t$0\n}', vscode.CompletionItemKind.Keyword),
            this.createSnippet('class', 'Class declaration with constructor', 'class ${1:ClassName} {\n\tpublic ${2:int} ${3:id};\n\n\tnew(${2:int} ${3:id}) {\n\t\tthis.${3:id} = ${3:id};\n\t}\n\n\t$0\n}', vscode.CompletionItemKind.Class),
            this.createSnippet('custom', 'Custom DTO schema declaration', 'custom ${1:RequestDto} {\n\t${2:name}: ${3:string}\n}', vscode.CompletionItemKind.Struct),
            this.createSnippet('interface', 'Interface contract declaration', 'interface ${1:InterfaceName} {\n\tfunc ${2:method_name}(${3:params}): ${4:void};\n}', vscode.CompletionItemKind.Interface),
            this.createSnippet('enum', 'Tagged-union enum declaration', 'enum ${1:EnumName} {\n\t${2:VariantA},\n\t${3:VariantB}(${4:int} ${5:value}),\n}', vscode.CompletionItemKind.Enum),
            this.createSnippet('match', 'Exhaustive pattern match expression/statement', 'match (${1:value}) {\n\t${2:pattern} => ${3:result},\n\t_ => $0,\n}', vscode.CompletionItemKind.Keyword),
            this.createSnippet('new', 'Instantiate new class instance', 'new ${1:ClassName}(${2:args})', vscode.CompletionItemKind.Keyword),
            this.createSnippet('if', 'Conditional branch', 'if (${1:condition}) {\n\t$0\n}', vscode.CompletionItemKind.Keyword),
            this.createSnippet('if else', 'Conditional if-else branch', 'if (${1:condition}) {\n\t$1\n} else {\n\t$0\n}', vscode.CompletionItemKind.Keyword),
            this.createSnippet('while', 'While loop', 'while (${1:condition}) {\n\t$0\n}', vscode.CompletionItemKind.Keyword),
            this.createSnippet('for in', 'For-in iteration loop', 'for (${1:item} in ${2:collection}) {\n\t$0\n}', vscode.CompletionItemKind.Keyword),
            this.createSnippet('for loop', 'C-style counted loop', 'for (int ${1:i} = 0; ${1:i} < ${2:10}; ${1:i} = ${1:i} + 1) {\n\t$0\n}', vscode.CompletionItemKind.Keyword),
            this.createSnippet('try catch', 'Try-catch exception handling block', 'try {\n\t$1\n} catch (${2:err}) {\n\t$0\n}', vscode.CompletionItemKind.Keyword),
            this.createSnippet('select', 'Concurrent channel select call', 'int ${1:ready} = Channel.select([${2:ch1}, ${3:ch2}]);', vscode.CompletionItemKind.Keyword),
            this.createSnippet('async func', 'Asynchronous task function', 'async func ${1:name}(): Task<${2:void}> {\n\t$0\n}', vscode.CompletionItemKind.Keyword),
            this.createSnippet('await', 'Await async task completion', 'await ${1:task}', vscode.CompletionItemKind.Keyword),
            this.createSnippet('return', 'Return statement', 'return ${1:value};', vscode.CompletionItemKind.Keyword),
            this.createSnippet('const', 'Constant definition', 'const ${1:int} ${2:NAME} = ${3:value};', vscode.CompletionItemKind.Keyword),
            this.createSnippet('import', 'Import module', 'import ${1:module};', vscode.CompletionItemKind.Keyword),
            this.createSnippet('namespace', 'Namespace container block', 'namespace ${1:NamespaceName} {\n\t$0\n}', vscode.CompletionItemKind.Module),
            this.createKeyword('implements', 'Implements interface contract'),
            this.createKeyword('extends', 'Extends superclass'),
            this.createKeyword('override', 'Overrides superclass method'),
            this.createKeyword('super', 'Superclass reference'),
            this.createKeyword('extern', 'Native C FFI declaration'),
            this.createKeyword('public', 'Public visibility modifier'),
            this.createKeyword('private', 'Private visibility modifier'),
            this.createKeyword('static', 'Static member modifier'),
            this.createKeyword('this', 'Current instance reference'),
            this.createKeyword('throw', 'Throw runtime exception'),
            this.createKeyword('true', 'Boolean literal true'),
            this.createKeyword('false', 'Boolean literal false'),
            this.createKeyword('null', 'Null literal for nullable T? types')
        );

        // 2. Types
        items.push(...this.getTypeCompletions());

        // 3. Built-in Global Functions & Standard Library Modules
        items.push(
            this.createSnippet('println', 'Print value to stdout with newline', 'println(${1:"message"});', vscode.CompletionItemKind.Function),
            this.createSnippet('print', 'Print value to stdout without newline', 'print(${1:"message"});', vscode.CompletionItemKind.Function),
            this.createSnippet('readln', 'Read a line from stdin', 'readln()', vscode.CompletionItemKind.Function),
            this.createSnippet('abs', 'Absolute value of a number', 'abs(${1:x})', vscode.CompletionItemKind.Function),
            this.createModule('System', 'Operating system, I/O, process, and CLI argument interfaces'),
            this.createModule('Math', 'Mathematical operations, trigonometrics, and constants'),
            this.createModule('File', 'File system read, write, binary I/O, and metadata APIs'),
            this.createModule('Dir', 'Directory creation, listing, existence, and removal APIs'),
            this.createModule('Signal', 'Async-signal-safe SIGINT/SIGTERM graceful shutdown APIs'),
            this.createModule('Crypto', 'Constant-time native AEAD, Ed25519, HKDF, PBKDF2, SHA-256/512'),
            this.createModule('Mutex', 'GC-safe mutual exclusion lock primitive'),
            this.createModule('AtomicInt', 'Lock-free 64-bit atomic integer primitive'),
            this.createModule('Sqlite', 'Native parameterized SQLite3 database driver'),
            this.createModule('TcpListener', 'IPv4/IPv6 TCP and TLS server socket listener'),
            this.createModule('TcpStream', 'TCP, TLS, and RFC 6455 WebSocket stream'),
            this.createModule('IoPoller', 'Cross-platform OS event poller (kqueue / epoll / iocp)'),
            this.createModule('IoEvents', 'Readiness & interest flag constants (import "net")'),
            this.createModule('EventLoop', 'Non-blocking I/O event loop & min-heap timers (import "event_loop")'),
            this.createModule('AsyncWebSocket', 'Non-blocking event-loop WebSocket connection (import "web")'),
            this.createModule('WsCallbacks', 'Event-driven WebSocket callback builder (import "web")'),
            this.createModule('Json', 'RFC 8259 JSON serialization and parsing engine'),
            this.createModule('Task', 'Asynchronous concurrent execution task manager'),
            this.createModule('Channel', 'Bounded/unbounded FIFO concurrency channel primitive'),
            this.createModule('ThreadPool', 'Bounded thread pool concurrency executor'),
            this.createModule('CliArgs', 'Typed CLI flag & option parser (import cli;)'),
            this.createModule('DateTime', 'UTC calendar & ISO-8601 datetime library (import datetime;)'),
            this.createModule('Regex', 'Linear-time Thompson-NFA regular expression engine (import regex;)'),
            this.createModule('Crc32', 'IEEE 802.3 CRC-32 checksum calculator (import compress;)'),
            this.createModule('Adler32', 'RFC 1950 Adler-32 rolling checksum (import compress;)'),
            this.createModule('LzCodec', 'Bounded SLZ1 LZ77 stream codec with bomb protection (import "compress")'),
            this.createModule('App', 'HTTP web framework, Router, OpenAPI & Swagger (import "web")'),
            this.createModule('Context', 'HTTP request/response handler context (import "web")'),
            this.createModule('HttpClient', 'HTTP/HTTPS client (import "http")'),
            this.createModule('HttpServer', 'HTTP/HTTPS server (import "http")'),
            this.createModule('SqliteDb', 'Native SQLite3 database wrapper (import "sqlite")'),
            this.createModule('SqliteStmt', 'SQLite3 prepared statement (import "sqlite")'),
            this.createModule('SqliteParam', 'Typed SQLite3 bind parameter (import "sqlite")'),
            this.createModule('PgClient', 'PostgreSQL v3.0 client with TLS & SCRAM-SHA-256 (import "postgres")'),
            this.createModule('PgPool', 'PostgreSQL connection pool (import "postgres")'),
            this.createModule('Sha256', 'SHA-256 hashing utilities (import "crypto")'),
            this.createModule('HmacSha256', 'HMAC-SHA256 MAC utilities (import "crypto")'),
            this.createModule('Aes256Gcm', 'AES-256-GCM authenticated encryption (import "crypto")'),
            this.createModule('Ed25519', 'Ed25519 digital signatures (import "crypto")'),
            this.createModule('Hex', 'Hexadecimal encoder/decoder (import "crypto")'),
            this.createModule('Base64', 'Base64 encoder/decoder (import "crypto")'),
            this.createModule('EmailMessage', 'RFC 5322 email builder (import "email")'),
            this.createModule('StringBuilder', 'Mutable O(n) string builder (import "string_builder")'),
            this.createModule('Dependency', 'Package manifest dependency constructor module (Package.syn)')
        );

        return items;
    }

    private createMethod(label: string, returnType: string, doc: string, snippet: string): vscode.CompletionItem {
        const item = new vscode.CompletionItem(label, vscode.CompletionItemKind.Method);
        item.detail = `(method) ${label}: ${returnType}`;
        item.documentation = new vscode.MarkdownString(doc);
        item.insertText = new vscode.SnippetString(snippet);
        return item;
    }

    private createProperty(label: string, type: string, doc: string): vscode.CompletionItem {
        const item = new vscode.CompletionItem(label, vscode.CompletionItemKind.Property);
        item.detail = `(property) ${label}: ${type}`;
        item.documentation = new vscode.MarkdownString(doc);
        return item;
    }

    private createSnippet(label: string, detail: string, snippet: string, kind: vscode.CompletionItemKind): vscode.CompletionItem {
        const item = new vscode.CompletionItem(label, kind);
        item.detail = detail;
        item.insertText = new vscode.SnippetString(snippet);
        return item;
    }

    private createKeyword(label: string, detail: string): vscode.CompletionItem {
        const item = new vscode.CompletionItem(label, vscode.CompletionItemKind.Keyword);
        item.detail = detail;
        return item;
    }

    private createModule(label: string, detail: string): vscode.CompletionItem {
        const item = new vscode.CompletionItem(label, vscode.CompletionItemKind.Module);
        item.detail = `module ${label}`;
        item.documentation = new vscode.MarkdownString(detail);
        return item;
    }
}

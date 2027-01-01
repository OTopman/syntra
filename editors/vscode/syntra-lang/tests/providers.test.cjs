const assert = require('node:assert/strict');
const Module = require('node:module');
const fs = require('node:fs');
const path = require('node:path');

class Range {
    constructor(startLine, startCharacter, endLine, endCharacter) {
        this.start = { line: startLine, character: startCharacter };
        this.end = { line: endLine, character: endCharacter };
    }
}

class Position {
    constructor(line, character) {
        this.line = line;
        this.character = character;
    }
}

class Location {
    constructor(uri, rangeOrPos) {
        this.uri = uri;
        this.range = rangeOrPos;
    }
}

class DocumentSymbol {
    constructor(name, detail, kind, range, selectionRange) {
        this.name = name;
        this.detail = detail;
        this.kind = kind;
        this.range = range;
        this.selectionRange = selectionRange;
        this.children = [];
    }
}

class MarkdownString {
    constructor(value) {
        this.value = value;
    }
}

class Hover {
    constructor(contents) {
        this.contents = contents;
    }
}

class SignatureInformation {
    constructor(label, documentation) {
        this.label = label;
        this.documentation = documentation;
        this.parameters = [];
    }
}

class ParameterInformation {
    constructor(label, documentation) {
        this.label = label;
        this.documentation = documentation;
    }
}

class InlayHint {
    constructor(position, label, kind) {
        this.position = position;
        this.label = label;
        this.kind = kind;
    }
}

class CodeLens {
    constructor(range, command) {
        this.range = range;
        this.command = command;
    }
}

class SelectionRange {
    constructor(range, parent) {
        this.range = range;
        this.parent = parent;
    }
}

class SemanticTokensLegend {
    constructor(tokenTypes, tokenModifiers) {
        this.tokenTypes = tokenTypes;
        this.tokenModifiers = tokenModifiers;
    }
}

class CallHierarchyItem {
    constructor(kind, name, detail, uri, range, selectionRange) {
        this.kind = kind;
        this.name = name;
        this.detail = detail;
        this.uri = uri;
        this.range = range;
        this.selectionRange = selectionRange;
    }
}

class CallHierarchyIncomingCall {
    constructor(from, fromRanges) {
        this.from = from;
        this.fromRanges = fromRanges;
    }
}

class CallHierarchyOutgoingCall {
    constructor(to, fromRanges) {
        this.to = to;
        this.fromRanges = fromRanges;
    }
}

class TypeHierarchyItem {
    constructor(kind, name, detail, uri, range, selectionRange) {
        this.kind = kind;
        this.name = name;
        this.detail = detail;
        this.uri = uri;
        this.range = range;
        this.selectionRange = selectionRange;
    }
}

const vscodeStub = {
    Range,
    Position,
    Location,
    DocumentSymbol,
    MarkdownString,
    Hover,
    SignatureInformation,
    ParameterInformation,
    InlayHint,
    InlayHintKind: { Type: 1, Parameter: 2 },
    CodeLens,
    SelectionRange,
    SemanticTokensLegend,
    CallHierarchyItem,
    CallHierarchyIncomingCall,
    CallHierarchyOutgoingCall,
    TypeHierarchyItem,
    CodeActionKind: { QuickFix: 'quickfix', SourceOrganizeImports: 'source.organizeImports' },
    workspace: {
        getConfiguration: () => ({ get: (_k, def) => def }),
    },
    Uri: { parse: (s) => ({ toString: () => s, fsPath: s.replace(/^file:\/\//, '') }) },
    SymbolKind: {
        Namespace: 3,
        Class: 5,
        Method: 6,
        Field: 7,
        Constructor: 9,
        Interface: 11,
        Function: 12,
    },
};

const originalLoad = Module._load;
Module._load = function (request, parent, isMain) {
    if (request === 'vscode') return vscodeStub;
    if (request === './client') return {};
    if (request === './manifest') {
        return {
            isManifestDocument: () => false,
            getManifestSymbols: () => [],
            getManifestHoverInfo: () => null,
            getManifestSignatureInfo: () => null,
        };
    }
    return originalLoad.call(this, request, parent, isMain);
};

let extractQualifiedSymbolAt;
let parseActiveCall;
let discoverTestFunctions;
let SyntraDocumentSymbolProvider;
let SyntraDefinitionProvider;
let SyntraTypeDefinitionProvider;
let SyntraImplementationProvider;
let SyntraInlayHintsProvider;
let SyntraCodeLensProvider;
let SyntraSelectionRangeProvider;
let SyntraCallHierarchyProvider;
let SyntraTypeHierarchyProvider;
let SYNTRA_SEMANTIC_TOKENS_LEGEND;
let resolveExecutableCandidate;
try {
    ({ resolveExecutableCandidate } = require('../out/client.js'));
    ({ extractQualifiedSymbolAt } = require('../out/hover.js'));
    ({ parseActiveCall } = require('../out/signatureHelp.js'));
    ({ discoverTestFunctions } = require('../out/testRunner.js'));
    ({ SyntraDocumentSymbolProvider } = require('../out/symbols.js'));
    ({ SyntraDefinitionProvider } = require('../out/definition.js'));
    ({
        SyntraTypeDefinitionProvider,
        SyntraImplementationProvider,
        SyntraInlayHintsProvider,
        SyntraCodeLensProvider,
        SyntraSelectionRangeProvider,
        SyntraCallHierarchyProvider,
        SyntraTypeHierarchyProvider,
        SYNTRA_SEMANTIC_TOKENS_LEGEND,
    } = require('../out/lspProviders.js'));
} finally {
    Module._load = originalLoad;
}

async function main() {
    // 1. Hover qualified symbol extraction (camelCase, UPPERCASE, and cursor-column sensitivity)
    const line = 'string txt = File.readText(path) + Math.PI;';
    assert.equal(extractQualifiedSymbolAt(line, line.indexOf('readText') + 2), 'File.readText');
    assert.equal(extractQualifiedSymbolAt(line, line.indexOf('PI') + 1), 'Math.PI');
    assert.equal(extractQualifiedSymbolAt(line, line.indexOf('txt') + 1), null);

    // 2. SignatureHelp balanced call & string-comma parser
    const nested = parseActiveCall('Math.pow(Math.sqrt(x), 2');
    assert.deepEqual(nested, { callee: 'Math.pow', activeParameter: 1 });

    const withStringComma = parseActiveCall('File.writeText("a,b,c", content');
    assert.deepEqual(withStringComma, { callee: 'File.writeText', activeParameter: 1 });

    // 3. Test Explorer test_* function discovery
    const testSrc = [
        'func helper(): int { return 1; }',
        'func test_addition(): int { return 0; }',
        'async func test_async_flow(): int { return 0; }',
    ].join('\n');
    assert.deepEqual(discoverTestFunctions(testSrc), [
        { name: 'test_addition', line: 1 },
        { name: 'test_async_flow', line: 2 },
    ]);

    // 4. DocumentSymbolProvider: block comments, fn/async, and recursive LSP children
    const symProviderOffline = new SyntraDocumentSymbolProvider({ isRunning: () => false });
    const blockCommentSrc = [
        'class Box {',
        '  /* } closing brace inside block comment must not close Box */',
        '  public async func load(): int { return 1; }',
        '  public fn quick(): int { return 2; }',
        '}',
    ].join('\n');
    const offlineSyms = await symProviderOffline.provideDocumentSymbols(
        { languageId: 'syntra', uri: { toString: () => 'file:///box.syn' }, getText: () => blockCommentSrc },
        {}
    );
    assert.equal(offlineSyms.length, 1);
    assert.deepEqual(offlineSyms[0].children.map((c) => c.name), ['load', 'quick']);

    const symProviderLsp = new SyntraDocumentSymbolProvider({
        isRunning: () => true,
        sendRequest: async () => [
            {
                name: 'Widget',
                kind: 5,
                range: { start: { line: 0, character: 0 }, end: { line: 4, character: 1 } },
                selectionRange: { start: { line: 0, character: 6 }, end: { line: 0, character: 12 } },
                children: [
                    {
                        name: 'render',
                        kind: 6,
                        range: { start: { line: 1, character: 2 }, end: { line: 3, character: 3 } },
                        selectionRange: { start: { line: 1, character: 7 }, end: { line: 1, character: 13 } },
                    },
                ],
            },
        ],
    });
    const lspSyms = await symProviderLsp.provideDocumentSymbols(
        { languageId: 'syntra', uri: { toString: () => 'file:///widget.syn' }, getText: () => '' },
        {}
    );
    assert.equal(lspSyms[0].name, 'Widget');
    assert.equal(lspSyms[0].children.length, 1);
    assert.equal(lspSyms[0].children[0].name, 'render');

    // 5. DefinitionProvider preserves LocationLink[] (with targetRange for implementation previews) and Location[]
    const defProviderLinks = new SyntraDefinitionProvider({
        isRunning: () => true,
        sendRequest: async () => [
            {
                originSelectionRange: { start: { line: 0, character: 4 }, end: { line: 0, character: 10 } },
                targetUri: 'file:///lib.syn',
                targetRange: { start: { line: 2, character: 0 }, end: { line: 8, character: 1 } },
                targetSelectionRange: { start: { line: 2, character: 5 }, end: { line: 2, character: 10 } },
            },
        ],
    });
    const linkDefs = await defProviderLinks.provideDefinition(
        { uri: { toString: () => 'file:///app.syn' } },
        new Position(0, 5),
        {}
    );
    assert.ok(Array.isArray(linkDefs) && linkDefs.length === 1);
    assert.equal(linkDefs[0].targetUri.toString(), 'file:///lib.syn');
    assert.equal(linkDefs[0].targetRange.start.line, 2);
    assert.equal(linkDefs[0].targetRange.end.line, 8);
    assert.equal(linkDefs[0].targetSelectionRange.start.character, 5);
    assert.equal(linkDefs[0].originSelectionRange.start.character, 4);

    const defProviderLocs = new SyntraDefinitionProvider({
        isRunning: () => true,
        sendRequest: async () => ({
            uri: 'file:///legacy.syn',
            range: { start: { line: 4, character: 0 }, end: { line: 4, character: 9 } },
        }),
    });
    const locDef = await defProviderLocs.provideDefinition(
        { uri: { toString: () => 'file:///app.syn' } },
        new Position(0, 0),
        {}
    );
    assert.equal(locDef.uri.toString(), 'file:///legacy.syn');
    assert.equal(locDef.range.start.line, 4);

    // 6. Grammar check: #functions appears before #keywords, interpolated strings & Phase 3 built-ins present
    const grammar = JSON.parse(
        fs.readFileSync(path.join(__dirname, '..', 'syntaxes', 'syntra.tmLanguage.json'), 'utf8')
    );
    const includes = grammar.patterns.map((p) => p.include);
    assert.ok(includes.indexOf('#functions') < includes.indexOf('#keywords'), '#functions must precede #keywords');
    assert.ok(
        grammar.repository.strings.patterns.some((p) => p.name === 'string.interpolated.double.syntra'),
        'TextMate grammar must highlight $"..." interpolated strings'
    );
    assert.ok(
        grammar.repository.types.patterns.some((p) => p.match && p.match.includes('Mutex') && p.match.includes('Crypto') && p.match.includes('AtomicInt')),
        'TextMate grammar must include Phase 3 built-in types'
    );

    // 7. Workspace trust, task allowlist, and test runner security checks (Remediation Phase 1)
    const pkg = JSON.parse(
        fs.readFileSync(path.join(__dirname, '..', 'package.json'), 'utf8')
    );
    assert.equal(pkg.capabilities?.untrustedWorkspaces?.supported, 'limited');
    assert.ok(
        Array.isArray(pkg.capabilities?.untrustedWorkspaces?.restrictedConfigurations) &&
            pkg.capabilities.untrustedWorkspaces.restrictedConfigurations.includes('syntra.lsp.path'),
        'package.json must restrict syntra.lsp.path in untrusted workspaces'
    );
    assert.equal(
        pkg.contributes?.configuration?.properties?.['syntra.lsp.path']?.scope,
        'application',
        'syntra.lsp.path must be application-scoped'
    );

    const clientSrc = fs.readFileSync(path.join(__dirname, '..', 'src', 'client.ts'), 'utf8');
    assert.ok(
        clientSrc.includes('vscode.workspace.isTrusted') && clientSrc.includes('globalValue'),
        'client.ts must gate LSP startup and inspect globalValue in untrusted workspaces'
    );
    const debuggerSrc = fs.readFileSync(path.join(__dirname, '..', 'src', 'debugger.ts'), 'utf8');
    assert.ok(
        debuggerSrc.includes('vscode.workspace.isTrusted'),
        'debugger.ts must block DAP launch in untrusted workspaces'
    );
    const tasksSrc = fs.readFileSync(path.join(__dirname, '..', 'src', 'tasks.ts'), 'utf8');
    assert.ok(
        tasksSrc.includes('AllowedCommands') && tasksSrc.includes('--allow-ffi'),
        'tasks.ts must allowlist subcommands and block --allow-ffi from task definitions'
    );
    const testRunnerSrc = fs.readFileSync(path.join(__dirname, '..', 'src', 'testRunner.ts'), 'utf8');
    assert.ok(
        testRunnerSrc.includes('**/.syntra/**') && testRunnerSrc.includes('vscode.workspace.isTrusted'),
        'testRunner.ts must exclude .syntra and block test runs in untrusted workspaces'
    );

    // 8. Override method recognized in offline DocumentSymbolProvider
    const overrideSrc = 'class Child extends Base {\n  public override func speak(): void {}\n}\n';
    const overrideSyms = await symProviderOffline.provideDocumentSymbols(
        { languageId: 'syntra', uri: { toString: () => 'file:///child.syn' }, getText: () => overrideSrc },
        {}
    );
    assert.equal(overrideSyms.length, 1);
    assert.deepEqual(overrideSyms[0].children.map((c) => c.name), ['speak']);

    // 9. Hover qualified symbol extraction handles non-null `!.' and safe `?.`
    const nnLine = 'string s = File!.readText(p) + File?.exists(p);';
    assert.equal(extractQualifiedSymbolAt(nnLine, nnLine.indexOf('readText') + 2), 'File.readText');
    assert.equal(extractQualifiedSymbolAt(nnLine, nnLine.indexOf('exists') + 2), 'File.exists');

    // 10. Tier-1 providers: TypeDefinition, Implementation, InlayHints, CodeLens, SelectionRange, Hierarchies & Legend
    assert.ok(
        SYNTRA_SEMANTIC_TOKENS_LEGEND.tokenTypes.includes('enum')
            && SYNTRA_SEMANTIC_TOKENS_LEGEND.tokenTypes.includes('enumMember')
            && SYNTRA_SEMANTIC_TOKENS_LEGEND.tokenModifiers.includes('readonly')
            && SYNTRA_SEMANTIC_TOKENS_LEGEND.tokenModifiers.includes('async'),
        'Semantic tokens legend must include enum, enumMember, readonly, and async'
    );

    const mockDoc = { uri: { toString: () => 'file:///app.syn' } };
    const typeDefProv = new SyntraTypeDefinitionProvider({
        isRunning: () => true,
        sendRequest: async () => [{
            targetUri: 'file:///models.syn',
            targetRange: { start: { line: 4, character: 0 }, end: { line: 10, character: 1 } },
            targetSelectionRange: { start: { line: 4, character: 13 }, end: { line: 4, character: 17 } },
        }],
    });
    const td = await typeDefProv.provideTypeDefinition(mockDoc, new Position(2, 4), {});
    assert.equal(td[0].targetUri.toString(), 'file:///models.syn');
    assert.equal(td[0].targetRange.end.line, 10);

    const implProv = new SyntraImplementationProvider({
        isRunning: () => true,
        sendRequest: async () => [
            { targetUri: 'file:///a.syn', targetRange: { start: { line: 1, character: 0 }, end: { line: 5, character: 1 } } },
            { targetUri: 'file:///b.syn', targetRange: { start: { line: 2, character: 0 }, end: { line: 6, character: 1 } } },
        ],
    });
    const impls = await implProv.provideImplementation(mockDoc, new Position(0, 10), {});
    assert.equal(impls.length, 2);

    const hintsProv = new SyntraInlayHintsProvider({
        isRunning: () => true,
        sendRequest: async () => [
            { position: { line: 3, character: 12 }, label: ': int', kind: 1, paddingRight: true },
            { position: { line: 4, character: 10 }, label: 'name:', kind: 2, paddingRight: true },
        ],
    });
    const hints = await hintsProv.provideInlayHints(mockDoc, new Range(0, 0, 10, 0), {});
    assert.equal(hints.length, 2);
    assert.equal(hints[0].label, ': int');
    assert.equal(hints[1].label, 'name:');

    const lensProv = new SyntraCodeLensProvider({
        isRunning: () => true,
        sendRequest: async () => [
            { range: { start: { line: 0, character: 0 }, end: { line: 0, character: 0 } }, command: { title: '$(play) Run', command: 'syntra.runFile' } },
        ],
    });
    const lenses = await lensProv.provideCodeLenses(mockDoc, {});
    assert.equal(lenses.length, 1);
    assert.equal(lenses[0].command.command, 'syntra.runFile');

    const selProv = new SyntraSelectionRangeProvider({
        isRunning: () => true,
        sendRequest: async () => [{
            range: { start: { line: 1, character: 4 }, end: { line: 1, character: 8 } },
            parent: { range: { start: { line: 0, character: 0 }, end: { line: 5, character: 1 } } },
        }],
    });
    const sels = await selProv.provideSelectionRanges(mockDoc, [new Position(1, 5)], {});
    assert.equal(sels.length, 1);
    assert.equal(sels[0].parent.range.end.line, 5);

    const chProv = new SyntraCallHierarchyProvider({
        isRunning: () => true,
        sendRequest: async (method) => {
            if (method === 'textDocument/prepareCallHierarchy') {
                return [{ name: 'run', kind: 12, uri: 'file:///app.syn', range: { start: { line: 0, character: 0 }, end: { line: 2, character: 1 } }, selectionRange: { start: { line: 0, character: 5 }, end: { line: 0, character: 8 } } }];
            }
            return [];
        },
    });
    const chItems = await chProv.prepareCallHierarchy(mockDoc, new Position(0, 5), {});
    assert.equal(chItems[0].name, 'run');

    const thProv = new SyntraTypeHierarchyProvider({
        isRunning: () => true,
        sendRequest: async () => [{ name: 'Dog', kind: 5, uri: 'file:///app.syn', range: { start: { line: 0, character: 0 }, end: { line: 2, character: 1 } }, selectionRange: { start: { line: 0, character: 6 }, end: { line: 0, character: 9 } } }],
    });
    const thItems = await thProv.prepareTypeHierarchy(mockDoc, new Position(0, 6), {});
    assert.equal(thItems[0].name, 'Dog');

    // 11. Language configuration onEnterRules, grammar keywords/types, and modern snippets check
    const langCfg = JSON.parse(fs.readFileSync(path.join(__dirname, '..', 'language-configuration.json'), 'utf8'));
    assert.ok(Array.isArray(langCfg.onEnterRules) && langCfg.onEnterRules.length >= 3, 'language-configuration.json must define onEnterRules for /// and /* */ comments');
    assert.ok(
        grammar.repository.types.patterns.some((p) => p.match && p.match.includes('any') && p.match.includes('auto')),
        'TextMate grammar must highlight any and auto primitive types'
    );
    assert.ok(
        grammar.repository.keywords.patterns.some((p) => p.match && p.match.includes('select') && p.match.includes('case')),
        'TextMate grammar must highlight select/case/default'
    );
    const kestrelGrammar = JSON.parse(fs.readFileSync(path.join(__dirname, '..', 'syntaxes', 'kestrel-schema.tmLanguage.json'), 'utf8'));
    assert.equal(kestrelGrammar.scopeName, 'source.kestrel');
    assert.ok(
        kestrelGrammar.repository.declarations.patterns.some((p) => p.match && p.match.includes('defineTable') && p.match.includes('source')),
        'Kestrel schema grammar must highlight source and defineTable'
    );
    assert.ok(
        kestrelGrammar.repository['types-and-modifiers'].patterns.some((p) => p.match && p.match.includes('varchar') && p.match.includes('uuid')),
        'Kestrel schema grammar must highlight column types'
    );
    const kestrelSnippets = JSON.parse(fs.readFileSync(path.join(__dirname, '..', 'snippets', 'kestrel-schema.json'), 'utf8'));
    assert.ok(kestrelSnippets['Define Table'] && kestrelSnippets['Kestrel Source'], 'Kestrel schema snippets must exist');

    // 12. resolveExecutableCandidate handles directory paths (e.g. ~/.syntra/bin), files, and non-executable files
    const os = require('node:os');
    const tmpBinDir = fs.mkdtempSync(path.join(os.tmpdir(), 'syntra_bin_resolve_'));
    try {
        const fakeExe = path.join(tmpBinDir, 'syn');
        fs.writeFileSync(fakeExe, '#!/bin/sh\necho ok\n', { mode: 0o755 });
        assert.equal(resolveExecutableCandidate(tmpBinDir, 'syn'), fakeExe, 'directory path must resolve to <dir>/syn');
        assert.equal(resolveExecutableCandidate(`"${tmpBinDir}"`, 'syn'), fakeExe, 'quoted directory path must resolve to <dir>/syn');
        assert.equal(resolveExecutableCandidate(fakeExe, 'syn'), fakeExe, 'direct executable path must resolve to itself');

        const nonExecFile = path.join(tmpBinDir, 'not_exec');
        fs.writeFileSync(nonExecFile, 'plain text', { mode: 0o644 });
        if (process.platform !== 'win32') {
            assert.equal(resolveExecutableCandidate(nonExecFile, 'syn'), null, 'non-executable file must return null instead of EACCES');
        }
        const emptyDir = path.join(tmpBinDir, 'empty');
        fs.mkdirSync(emptyDir);
        assert.equal(resolveExecutableCandidate(emptyDir, 'syn'), null, 'directory without syn must return null instead of spawning directory');
    } finally {
        fs.rmSync(tmpBinDir, { recursive: true, force: true });
    }

    process.stdout.write('All VS Code provider and grammar unit tests passed.\n');
}

main().catch((err) => {
    console.error(err);
    process.exitCode = 1;
});

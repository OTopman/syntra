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

const vscodeStub = {
    Range,
    Position,
    Location,
    DocumentSymbol,
    MarkdownString,
    Hover,
    SignatureInformation,
    ParameterInformation,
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
try {
    ({ extractQualifiedSymbolAt } = require('../out/hover.js'));
    ({ parseActiveCall } = require('../out/signatureHelp.js'));
    ({ discoverTestFunctions } = require('../out/testRunner.js'));
    ({ SyntraDocumentSymbolProvider } = require('../out/symbols.js'));
    ({ SyntraDefinitionProvider } = require('../out/definition.js'));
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

    // 5. DefinitionProvider handles Location[] and LocationLink[]
    const defProvider = new SyntraDefinitionProvider({
        isRunning: () => true,
        sendRequest: async () => [
            {
                targetUri: 'file:///lib.syn',
                targetSelectionRange: { start: { line: 2, character: 5 }, end: { line: 2, character: 10 } },
            },
        ],
    });
    const defs = await defProvider.provideDefinition(
        { uri: { toString: () => 'file:///app.syn' } },
        new Position(0, 0),
        {}
    );
    assert.ok(Array.isArray(defs) && defs.length === 1);
    assert.equal(defs[0].uri.toString(), 'file:///lib.syn');
    assert.equal(defs[0].range.start.line, 2);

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

    process.stdout.write('All VS Code provider and grammar unit tests passed.\n');
}

main().catch((err) => {
    console.error(err);
    process.exitCode = 1;
});

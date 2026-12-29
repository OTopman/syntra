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

const vscodeStub = {
    Range,
    DocumentSymbol,
    SymbolKind: {
        Namespace: 3,
        Class: 5,
        Method: 6,
        Constructor: 9,
        Enum: 9,
        Interface: 11,
        Function: 12,
    },
};

const originalLoad = Module._load;
Module._load = function (request, parent, isMain) {
    if (request === 'vscode') return vscodeStub;
    if (request === './client') return {};
    if (request === './manifest') {
        return { isManifestDocument: () => false, getManifestSymbols: () => [] };
    }
    return originalLoad.call(this, request, parent, isMain);
};

let SyntraDocumentSymbolProvider;
try {
    ({ SyntraDocumentSymbolProvider } = require('../out/symbols.js'));
} finally {
    Module._load = originalLoad;
}

async function main() {
    const snippetPath = path.join(__dirname, '..', 'snippets', 'syntra.json');
    const snippets = JSON.parse(fs.readFileSync(snippetPath, 'utf8'));
    assert.equal(
        snippets['Task Spawn'].body[0],
        'Task ${1:task} = Task.spawn(() => {'
    );

    const completionPath = path.join(__dirname, '..', 'src', 'completion.ts');
    const completion = fs.readFileSync(completionPath, 'utf8');
    assert.match(completion, /spawn\(\(\) => \{/);
    assert.doesNotMatch(completion, /spawn\(fn\(\)/);

    const provider = new SyntraDocumentSymbolProvider({ isRunning: () => false });
    const source = [
        'public class Sample {',
        '  public func first(): int {',
        '    if (true) {',
        '      string marker = "}"; // }',
        '    }',
        '  }',
        '  private func second(): int {',
        '    return 2;',
        '  }',
        '}',
        'public enum Role { ADMIN, USER }',
        'public func topLevel(): int {',
        '  return 0;',
        '}',
    ].join('\n');
    const document = {
        languageId: 'syntra',
        uri: { toString: () => 'file:///outline.syn' },
        getText: () => source,
    };

    const symbols = await provider.provideDocumentSymbols(document, {});
    assert.deepEqual(symbols.map((symbol) => symbol.name), ['Sample', 'Role', 'topLevel']);
    assert.deepEqual(symbols[0].children.map((symbol) => symbol.name), ['first', 'second']);
    assert.equal(symbols[0].range.end.line, 9);
    assert.equal(symbols[1].kind, vscodeStub.SymbolKind.Enum);
    assert.equal(symbols[2].kind, vscodeStub.SymbolKind.Function);
}

main().catch((error) => {
    console.error(error);
    process.exitCode = 1;
});

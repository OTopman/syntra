const assert = require('node:assert/strict');
const { spawn } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const repoRoot = path.resolve(__dirname, '..', '..', '..', '..');
const exeName = process.platform === 'win32' ? 'syn.exe' : 'syn';
const synBin = path.join(repoRoot, 'target', 'debug', exeName);

function createFrameClient(proc) {
    let buffer = Buffer.alloc(0);
    const messages = [];
    const waiters = [];

    proc.stdout.on('data', (chunk) => {
        buffer = Buffer.concat([buffer, chunk]);
        while (true) {
            const headerEnd = buffer.indexOf('\r\n\r\n');
            if (headerEnd === -1) break;
            const headerStr = buffer.subarray(0, headerEnd).toString('ascii');
            const m = headerStr.match(/Content-Length:\s*(\d+)/i);
            if (!m) break;
            const len = Number(m[1]);
            const bodyStart = headerEnd + 4;
            if (buffer.length < bodyStart + len) break;
            const body = buffer.subarray(bodyStart, bodyStart + len).toString('utf8');
            buffer = buffer.subarray(bodyStart + len);
            const parsed = JSON.parse(body);
            if (waiters.length > 0) {
                const w = waiters.shift();
                w.resolve(parsed);
            } else {
                messages.push(parsed);
            }
        }
    });

    function send(obj) {
        const body = JSON.stringify(obj);
        const frame = `Content-Length: ${Buffer.byteLength(body, 'utf8')}\r\n\r\n${body}`;
        proc.stdin.write(frame);
    }

    function nextMessage(timeoutMs = 5000) {
        if (messages.length > 0) {
            return Promise.resolve(messages.shift());
        }
        return new Promise((resolve, reject) => {
            const timer = setTimeout(() => {
                const idx = waiters.findIndex((w) => w.resolve === wrappedResolve);
                if (idx >= 0) waiters.splice(idx, 1);
                reject(new Error(`Timed out waiting for message after ${timeoutMs}ms`));
            }, timeoutMs);
            const wrappedResolve = (msg) => {
                clearTimeout(timer);
                resolve(msg);
            };
            waiters.push({ resolve: wrappedResolve });
        });
    }

    async function waitFor(predicate, timeoutMs = 5000) {
        const deadline = Date.now() + timeoutMs;
        while (Date.now() < deadline) {
            const msg = await nextMessage(Math.max(100, deadline - Date.now()));
            if (predicate(msg)) return msg;
        }
        throw new Error('Timed out waiting for matching message');
    }

    return { send, nextMessage, waitFor };
}

async function testLiveLsp() {
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'syntra_vscode_lsp_'));
    const filePath = path.join(tmpDir, 'sample with space.syn');
    const source = [
        'import cli;',
        '',
        'class Greeter {',
        '    public string prefix;',
        '    private int secret;',
        '    public func greet(string name): string {',
        '        return this.prefix + name;',
        '    }',
        '}',
        '',
        'func main(): int {',
        '    const int LIMIT = 10;',
        '    Greeter g = new Greeter();',
        '    println(g.greet("world"));',
        '    return LIMIT;',
        '}',
    ].join('\n');
    fs.writeFileSync(filePath, source, 'utf8');
    const fileUri = `file://${filePath.replace(/\\/g, '/').replace(/ /g, '%20')}`;

    const proc = spawn(synBin, ['lsp'], { cwd: repoRoot, stdio: ['pipe', 'pipe', 'pipe'] });
    const stderrChunks = [];
    proc.stderr.on('data', (c) => stderrChunks.push(c));
    const rpc = createFrameClient(proc);

    try {
        // 1. initialize
        rpc.send({ jsonrpc: '2.0', id: 1, method: 'initialize', params: { processId: process.pid, rootUri: null, capabilities: {} } });
        const initResp = await rpc.waitFor((m) => m.id === 1);
        const caps = initResp.result.capabilities;
        assert.equal(caps.textDocumentSync.change, 2);
        assert.equal(caps.hoverProvider, true);
        assert.equal(caps.definitionProvider, true);
        assert.equal(caps.typeDefinitionProvider, true);
        assert.equal(caps.implementationProvider, true);
        assert.equal(caps.referencesProvider, true);
        assert.equal(caps.documentFormattingProvider, true);
        assert.equal(caps.documentRangeFormattingProvider, true);
        assert.equal(caps.selectionRangeProvider, true);
        assert.equal(caps.inlayHintProvider, true);
        assert.equal(caps.callHierarchyProvider, true);
        assert.equal(caps.typeHierarchyProvider, true);
        assert.ok(caps.codeLensProvider);
        assert.equal(caps.signatureHelpProvider.triggerCharacters[0], '(');
        assert.equal(caps.foldingRangeProvider, true);
        assert.equal(caps.codeActionProvider, true);
        assert.ok(caps.semanticTokensProvider.full === true);

        rpc.send({ jsonrpc: '2.0', method: 'initialized', params: {} });

        // 2. didOpen with `import cli;` -> 0 diagnostics
        rpc.send({
            jsonrpc: '2.0',
            method: 'textDocument/didOpen',
            params: { textDocument: { uri: fileUri, languageId: 'syntra', version: 1, text: source } },
        });
        const diagNotif = await rpc.waitFor((m) => m.method === 'textDocument/publishDiagnostics');
        assert.deepEqual(diagNotif.params.diagnostics, [], 'valid file importing cli should produce zero diagnostics');

        // 3. Hover on method `greet` and instance access `g.greet` includes method name
        rpc.send({
            jsonrpc: '2.0',
            id: 2,
            method: 'textDocument/hover',
            params: { textDocument: { uri: fileUri }, position: { line: 5, character: 18 } },
        });
        const hoverResp = await rpc.waitFor((m) => m.id === 2);
        assert.match(hoverResp.result.contents.value, /Greeter\.greet\(/);

        // 3b. Object member completion on `g.` and local/const/builtin completion in main()
        rpc.send({
            jsonrpc: '2.0',
            id: 20,
            method: 'textDocument/completion',
            params: { textDocument: { uri: fileUri }, position: { line: 13, character: 15 } },
        });
        const memberCompResp = await rpc.waitFor((m) => m.id === 20);
        const memberLabels = memberCompResp.result.items.map((i) => i.label);
        assert.ok(memberLabels.includes('greet') && memberLabels.includes('prefix'), 'g. should suggest Greeter public members');
        assert.ok(!memberLabels.includes('secret'), 'g. must not expose private field secret');

        rpc.send({
            jsonrpc: '2.0',
            id: 21,
            method: 'textDocument/completion',
            params: { textDocument: { uri: fileUri }, position: { line: 13, character: 4 } },
        });
        const localCompResp = await rpc.waitFor((m) => m.id === 21);
        const localLabels = localCompResp.result.items.map((i) => i.label);
        assert.ok(localLabels.includes('LIMIT') && localLabels.includes('g') && localLabels.includes('println'), 'main() scope completion must include const LIMIT, local g, and println');

        rpc.send({
            jsonrpc: '2.0',
            id: 22,
            method: 'textDocument/definition',
            params: { textDocument: { uri: fileUri }, position: { line: 13, character: 15 } },
        });
        const memberDefResp = await rpc.waitFor((m) => m.id === 22);
        assert.equal(memberDefResp.result.range.start.line, 5, 'g.greet go-to-definition must jump to line 5');

        rpc.send({
            jsonrpc: '2.0',
            id: 23,
            method: 'textDocument/signatureHelp',
            params: { textDocument: { uri: fileUri }, position: { line: 13, character: 21 } },
        });
        const sigResp = await rpc.waitFor((m) => m.id === 23);
        assert.match(sigResp.result.signatures[0].label, /Greeter\.greet\(string name\): string/);

        // 4. DocumentSymbol includes nested children
        rpc.send({
            jsonrpc: '2.0',
            id: 3,
            method: 'textDocument/documentSymbol',
            params: { textDocument: { uri: fileUri } },
        });
        const symResp = await rpc.waitFor((m) => m.id === 3);
        const greeterSym = symResp.result.find((s) => s.name === 'Greeter');
        assert.ok(greeterSym && Array.isArray(greeterSym.children));
        assert.ok(greeterSym.children.some((c) => c.name === 'greet'));

        // 5. References & Rename
        rpc.send({
            jsonrpc: '2.0',
            id: 4,
            method: 'textDocument/references',
            params: { textDocument: { uri: fileUri }, position: { line: 2, character: 8 } },
        });
        const refsResp = await rpc.waitFor((m) => m.id === 4);
        assert.ok(Array.isArray(refsResp.result) && refsResp.result.length >= 1);

        rpc.send({
            jsonrpc: '2.0',
            id: 5,
            method: 'textDocument/rename',
            params: { textDocument: { uri: fileUri }, position: { line: 2, character: 8 }, newName: 'Welcomer' },
        });
        const renameResp = await rpc.waitFor((m) => m.id === 5);
        assert.ok(renameResp.result.changes[fileUri].length >= 1);

        // 6. Semantic tokens, Folding ranges, CodeLens, InlayHints, TypeDefinition, SelectionRange
        rpc.send({
            jsonrpc: '2.0',
            id: 6,
            method: 'textDocument/semanticTokens/full',
            params: { textDocument: { uri: fileUri } },
        });
        const semResp = await rpc.waitFor((m) => m.id === 6);
        assert.ok(Array.isArray(semResp.result.data) && semResp.result.data.length >= 25);

        rpc.send({
            jsonrpc: '2.0',
            id: 60,
            method: 'textDocument/codeLens',
            params: { textDocument: { uri: fileUri } },
        });
        const lensResp = await rpc.waitFor((m) => m.id === 60);
        assert.ok(Array.isArray(lensResp.result) && lensResp.result.some((l) => l.command?.command === 'syntra.runFile'));

        rpc.send({
            jsonrpc: '2.0',
            id: 61,
            method: 'textDocument/typeDefinition',
            params: { textDocument: { uri: fileUri }, position: { line: 13, character: 12 } },
        });
        const tdefResp = await rpc.waitFor((m) => m.id === 61);
        assert.equal(tdefResp.result.range.start.line, 2, 'typeDefinition on g must jump to class Greeter on line 2');

        rpc.send({
            jsonrpc: '2.0',
            id: 62,
            method: 'textDocument/inlayHint',
            params: { textDocument: { uri: fileUri }, range: { start: { line: 0, character: 0 }, end: { line: 20, character: 0 } } },
        });
        const hintResp = await rpc.waitFor((m) => m.id === 62);
        assert.ok(Array.isArray(hintResp.result) && hintResp.result.some((h) => h.label === 'name:'));

        rpc.send({
            jsonrpc: '2.0',
            id: 63,
            method: 'textDocument/selectionRange',
            params: { textDocument: { uri: fileUri }, positions: [{ line: 13, character: 15 }] },
        });
        const selResp = await rpc.waitFor((m) => m.id === 63);
        assert.ok(Array.isArray(selResp.result) && selResp.result[0].parent);

        rpc.send({
            jsonrpc: '2.0',
            id: 7,
            method: 'textDocument/foldingRange',
            params: { textDocument: { uri: fileUri } },
        });
        const foldResp = await rpc.waitFor((m) => m.id === 7);
        assert.ok(Array.isArray(foldResp.result) && foldResp.result.length >= 2);

        // 7. Unknown method returns JSON-RPC -32601 (never hangs)
        rpc.send({ jsonrpc: '2.0', id: 8, method: 'syntra/nonexistent', params: {} });
        const errResp = await rpc.waitFor((m) => m.id === 8);
        assert.equal(errResp.error.code, -32601);

        // 8. Graceful shutdown + exit
        rpc.send({ jsonrpc: '2.0', id: 9, method: 'shutdown', params: null });
        await rpc.waitFor((m) => m.id === 9);
        rpc.send({ jsonrpc: '2.0', method: 'exit', params: null });

        const exitCode = await new Promise((resolve) => proc.on('exit', resolve));
        assert.equal(exitCode, 0, `syn lsp exited with ${exitCode}; stderr=${Buffer.concat(stderrChunks).toString('utf8')}`);
    } finally {
        try { proc.kill(); } catch (_) {}
        fs.rmSync(tmpDir, { recursive: true, force: true });
    }
}

async function testLiveLspLocationLinks() {
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'syntra_vscode_lsp_links_'));
    const filePath = path.join(tmpDir, 'links.syn');
    const source = [
        'class Widget {',
        '    public func render(int width): string {',
        '        return "ok";',
        '    }',
        '}',
        'func main(): void {',
        '    Widget w = new Widget();',
        '    w.render(42);',
        '}',
    ].join('\n');
    fs.writeFileSync(filePath, source, 'utf8');
    const fileUri = `file://${filePath.replace(/\\/g, '/')}`;

    const proc = spawn(synBin, ['lsp'], { cwd: repoRoot, stdio: ['pipe', 'pipe', 'pipe'] });
    const rpc = createFrameClient(proc);
    try {
        rpc.send({
            jsonrpc: '2.0',
            id: 1,
            method: 'initialize',
            params: {
                processId: process.pid,
                rootUri: null,
                capabilities: { textDocument: { definition: { linkSupport: true } } },
            },
        });
        await rpc.waitFor((m) => m.id === 1);
        rpc.send({ jsonrpc: '2.0', method: 'initialized', params: {} });
        rpc.send({
            jsonrpc: '2.0',
            method: 'textDocument/didOpen',
            params: { textDocument: { uri: fileUri, languageId: 'syntra', version: 1, text: source } },
        });
        await rpc.waitFor((m) => m.method === 'textDocument/publishDiagnostics');

        rpc.send({
            jsonrpc: '2.0',
            id: 2,
            method: 'textDocument/definition',
            params: { textDocument: { uri: fileUri }, position: { line: 7, character: 8 } },
        });
        const defResp = await rpc.waitFor((m) => m.id === 2);
        assert.ok(Array.isArray(defResp.result) && defResp.result.length === 1, 'expected LocationLink[]');
        const link = defResp.result[0];
        assert.equal(link.targetUri, fileUri);
        assert.equal(link.targetRange.start.line, 1);
        assert.equal(link.targetRange.end.line, 3, 'targetRange must span full method implementation');
        assert.equal(link.targetSelectionRange.start.line, 1);
        assert.equal(link.originSelectionRange.start.line, 7);

        rpc.send({ jsonrpc: '2.0', id: 3, method: 'shutdown', params: null });
        await rpc.waitFor((m) => m.id === 3);
        rpc.send({ jsonrpc: '2.0', method: 'exit', params: null });
        await new Promise((resolve) => proc.on('exit', resolve));
    } finally {
        try { proc.kill(); } catch (_) {}
        fs.rmSync(tmpDir, { recursive: true, force: true });
    }
}

async function testLiveDapWithStdoutAndStopOnEntry() {
    const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'syntra_vscode_dap_'));
    const filePath = path.join(tmpDir, 'print_debug.syn');
    fs.writeFileSync(
        filePath,
        [
            'func main(): int {',
            '    int x = 42;',
            '    println("hello-dap-" + x);',
            '    return 0;',
            '}',
        ].join('\n'),
        'utf8'
    );

    const proc = spawn(synBin, ['debug', '--dap'], { cwd: repoRoot, stdio: ['pipe', 'pipe', 'pipe'] });
    const dap = createFrameClient(proc);

    try {
        dap.send({ seq: 1, type: 'request', command: 'initialize', arguments: { adapterID: 'syntra' } });
        const initResp = await dap.waitFor((m) => m.type === 'response' && m.command === 'initialize');
        assert.equal(initResp.success, true);
        await dap.waitFor((m) => m.type === 'event' && m.event === 'initialized');

        // Launch with stopOnEntry: true
        dap.send({
            seq: 2,
            type: 'request',
            command: 'launch',
            arguments: { program: filePath, stopOnEntry: true },
        });
        const launchResp = await dap.waitFor((m) => m.type === 'response' && m.command === 'launch');
        assert.equal(launchResp.success, true);
        const entryStop = await dap.waitFor((m) => m.type === 'event' && m.event === 'stopped');
        assert.equal(entryStop.body.reason, 'entry');

        // configurationDone must NOT resume past stopOnEntry: true
        dap.send({ seq: 3, type: 'request', command: 'configurationDone' });
        const cfgResp = await dap.waitFor((m) => m.type === 'response' && m.command === 'configurationDone');
        assert.equal(cfgResp.success, true);

        // Continue -> program prints via DAP output event (no stdout deadlock!) then terminates
        dap.send({ seq: 4, type: 'request', command: 'continue', arguments: { threadId: 1 } });
        const contResp = await dap.waitFor((m) => m.type === 'response' && m.command === 'continue');
        assert.equal(contResp.success, true);

        const outEv = await dap.waitFor((m) => m.type === 'event' && m.event === 'output');
        assert.equal(outEv.body.category, 'stdout');
        assert.equal(outEv.body.output, 'hello-dap-42\n');

        const termEv = await dap.waitFor((m) => m.type === 'event' && m.event === 'terminated');
        assert.equal(termEv.event, 'terminated');

        dap.send({ seq: 5, type: 'request', command: 'disconnect' });
        const discResp = await dap.waitFor((m) => m.type === 'response' && m.command === 'disconnect');
        assert.equal(discResp.success, true);
    } finally {
        try { proc.kill(); } catch (_) {}
        fs.rmSync(tmpDir, { recursive: true, force: true });
    }
}

async function main() {
    if (!fs.existsSync(synBin)) {
        if (process.env.SYNTRA_REQUIRE_LIVE_BIN === '1') {
            throw new Error(`Expected built syn binary at ${synBin}`);
        }
        process.stdout.write(`Skipping live LSP/DAP integration tests (${synBin} not built).\n`);
        return;
    }

    await testLiveLsp();
    await testLiveLspLocationLinks();
    await testLiveDapWithStdoutAndStopOnEntry();
    process.stdout.write('Live syn lsp and syn debug --dap integration tests passed.\n');
}

main().catch((err) => {
    console.error(err);
    process.exitCode = 1;
});

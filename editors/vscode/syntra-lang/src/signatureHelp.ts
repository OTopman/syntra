/**
 * @fileoverview Syntra Signature Help Provider.
 *
 * Queries the LSP server first for user/imported function signatures and falls back
 * to a balanced-paren, string-aware stdlib signature lookup when offline.
 */

import * as vscode from 'vscode';
import { SyntraLspClient } from './client';
import { getManifestSignatureInfo } from './manifest';

/**
 * Finds the innermost unclosed function call before `text` end, ignoring commas
 * inside string literals and nested parentheses.
 */
export function parseActiveCall(beforeCursor: string): { callee: string; activeParameter: number } | null {
    const stack: Array<{ callee: string; commas: number }> = [];
    let inString = false;
    let escaped = false;

    for (let i = 0; i < beforeCursor.length; i++) {
        const ch = beforeCursor[i];
        if (inString) {
            if (escaped) {
                escaped = false;
            } else if (ch === '\\') {
                escaped = true;
            } else if (ch === '"') {
                inString = false;
            }
            continue;
        }

        if (ch === '"') {
            inString = true;
        } else if (ch === '(') {
            const prefix = beforeCursor.slice(0, i).trimEnd();
            const m = prefix.match(/([A-Za-z_][A-Za-z0-9_.]*)$/);
            stack.push({ callee: m ? m[1] : '', commas: 0 });
        } else if (ch === ')') {
            stack.pop();
        } else if (ch === ',' && stack.length > 0) {
            stack[stack.length - 1].commas++;
        }
    }

    for (let i = stack.length - 1; i >= 0; i--) {
        if (stack[i].callee) {
            return { callee: stack[i].callee, activeParameter: stack[i].commas };
        }
    }
    return null;
}

export class SyntraSignatureHelpProvider implements vscode.SignatureHelpProvider {
    constructor(private readonly client?: SyntraLspClient) {}

    public async provideSignatureHelp(
        document: vscode.TextDocument,
        position: vscode.Position,
        token: vscode.CancellationToken,
        _context: vscode.SignatureHelpContext
    ): Promise<vscode.SignatureHelp | null> {
        // 1. Try LSP server first
        const ready = this.client
            ? (this.client.isRunning()
                || (typeof this.client.waitUntilReady === 'function' && (await this.client.waitUntilReady(1000))))
            : false;
        if (ready && this.client) {
            try {
                if (typeof this.client.ensureDocumentSynced === 'function') {
                    this.client.ensureDocumentSynced(document);
                }
                const res = await this.client.sendRequest(
                    'textDocument/signatureHelp',
                    {
                        textDocument: { uri: document.uri.toString() },
                        position: { line: position.line, character: position.character },
                    },
                    token
                );
                if (res && Array.isArray(res.signatures) && res.signatures.length > 0) {
                    const help = new vscode.SignatureHelp();
                    help.signatures = res.signatures.map((s: any) => {
                        const sig = new vscode.SignatureInformation(
                            String(s.label || ''),
                            s.documentation ? new vscode.MarkdownString(String(s.documentation.value || s.documentation)) : undefined
                        );
                        if (Array.isArray(s.parameters)) {
                            sig.parameters = s.parameters.map(
                                (p: any) => new vscode.ParameterInformation(String(p.label || ''))
                            );
                        }
                        return sig;
                    });
                    help.activeSignature = Number(res.activeSignature) || 0;
                    help.activeParameter = Math.max(0, Number(res.activeParameter) || 0);
                    return help;
                }
            } catch (_) {}
        }

        // 2. Offline balanced-paren fallback
        const lineText = document.lineAt(position.line).text.substring(0, position.character);
        const call = parseActiveCall(lineText);
        if (!call) return null;

        let sigInfo: vscode.SignatureInformation | null = SIGNATURE_REGISTRY[call.callee] || null;
        if (!sigInfo && call.callee.startsWith('Dependency.')) {
            sigInfo = getManifestSignatureInfo(call.callee);
        }
        if (!sigInfo) return null;

        const help = new vscode.SignatureHelp();
        help.signatures = [sigInfo];
        help.activeSignature = 0;
        help.activeParameter = sigInfo.parameters.length > 0
            ? Math.min(call.activeParameter, sigInfo.parameters.length - 1)
            : 0;

        return help;
    }
}

function createSig(
    label: string,
    doc: string,
    params: Array<{ label: string; doc: string }>
): vscode.SignatureInformation {
    const sig = new vscode.SignatureInformation(label, new vscode.MarkdownString(doc));
    sig.parameters = params.map((p) => new vscode.ParameterInformation(p.label, new vscode.MarkdownString(p.doc)));
    return sig;
}

const SIGNATURE_REGISTRY: Record<string, vscode.SignatureInformation> = {
    'println': createSig('println(value: any): void', 'Prints value to stdout followed by a newline', [
        { label: 'value: any', doc: 'Value or string to print' },
    ]),
    'print': createSig('print(value: any): void', 'Prints value to stdout without a trailing newline', [
        { label: 'value: any', doc: 'Value or string to print' },
    ]),
    'readln': createSig('readln(): string', 'Reads a line from standard input', []),
    'abs': createSig('abs(x: int | float): int | float', 'Returns absolute value of x', [
        { label: 'x: int | float', doc: 'Numeric value' },
    ]),
    'System.println': createSig('System.println(msg: string): void', 'Prints string to stdout with newline', [
        { label: 'msg: string', doc: 'The string message to display' },
    ]),
    'System.print': createSig('System.print(msg: string): void', 'Prints string to stdout without newline', [
        { label: 'msg: string', doc: 'The string message to display' },
    ]),
    'System.exit': createSig('System.exit(code: int): void', 'Terminates process with return code', [
        { label: 'code: int', doc: 'Exit code (0 for success)' },
    ]),
    'System.getEnv': createSig('System.getEnv(key: string): string', 'Reads environment variable value', [
        { label: 'key: string', doc: 'Case-sensitive environment variable name' },
    ]),
    'Math.sqrt': createSig('Math.sqrt(x: float): float', 'Computes the square root of x', [
        { label: 'x: float', doc: 'Non-negative floating-point number' },
    ]),
    'Math.pow': createSig('Math.pow(base: float, exp: float): float', 'Computes base raised to exponent exp', [
        { label: 'base: float', doc: 'Base number' },
        { label: 'exp: float', doc: 'Exponent' },
    ]),
    'Math.min': createSig('Math.min(a: number, b: number): number', 'Returns smaller of two numbers', [
        { label: 'a: number', doc: 'First number' },
        { label: 'b: number', doc: 'Second number' },
    ]),
    'Math.max': createSig('Math.max(a: number, b: number): number', 'Returns greater of two numbers', [
        { label: 'a: number', doc: 'First number' },
        { label: 'b: number', doc: 'Second number' },
    ]),
    'File.readText': createSig('File.readText(path: string): string', 'Reads entire file into a UTF-8 string', [
        { label: 'path: string', doc: 'Path to the target file' },
    ]),
    'File.writeText': createSig('File.writeText(path: string, content: string): bool', 'Overwrites file with string content', [
        { label: 'path: string', doc: 'Path to destination file' },
        { label: 'content: string', doc: 'Text content to write' },
    ]),
    'File.exists': createSig('File.exists(path: string): bool', 'Checks whether a file exists', [
        { label: 'path: string', doc: 'Path to check' },
    ]),
    'Json.parse': createSig('Json.parse(jsonStr: string): any', 'Parses a JSON string into an object or array', [
        { label: 'jsonStr: string', doc: 'Valid JSON string' },
    ]),
    'Json.stringify': createSig('Json.stringify(value: any): string', 'Serializes a value to formatted JSON', [
        { label: 'value: any', doc: 'Value to serialize' },
    ]),
    'CliArgs.parse': createSig('CliArgs.parse(argv: string[]): CliArgs', 'Parses CLI flags, options, and positionals', [
        { label: 'argv: string[]', doc: 'Command-line argument vector (e.g. System.args())' },
    ]),
    'DateTime.fromEpochMs': createSig('DateTime.fromEpochMs(ms: int): DateTime', 'Creates a UTC DateTime from epoch milliseconds', [
        { label: 'ms: int', doc: 'Milliseconds since 1970-01-01T00:00:00Z' },
    ]),
    'DateTime.parseIso': createSig('DateTime.parseIso(iso: string): DateTime', 'Parses an ISO-8601 UTC timestamp', [
        { label: 'iso: string', doc: 'ISO-8601 string (YYYY-MM-DDTHH:MM:SSZ)' },
    ]),
    'Regex.compile': createSig('Regex.compile(pattern: string): Regex', 'Compiles a linear-time Thompson-NFA regular expression', [
        { label: 'pattern: string', doc: 'Regular expression pattern' },
    ]),
    'Crc32.computeString': createSig('Crc32.computeString(text: string): int', 'Computes IEEE 802.3 CRC-32 checksum over UTF-8 bytes', [
        { label: 'text: string', doc: 'Input UTF-8 text' },
    ]),
    'Adler32.computeString': createSig('Adler32.computeString(text: string): int', 'Computes RFC 1950 Adler-32 checksum over UTF-8 bytes', [
        { label: 'text: string', doc: 'Input UTF-8 text' },
    ]),
    'LzCodec.compressString': createSig('LzCodec.compressString(text: string): int[]', 'Compresses UTF-8 text into an SLZ1 frame', [
        { label: 'text: string', doc: 'Input UTF-8 text' },
    ]),
    'LzCodec.decompressString': createSig('LzCodec.decompressString(compressed: int[], maxOutputBytes: int): string', 'Decompresses an SLZ1 frame with bomb cap and CRC-32 verification', [
        { label: 'compressed: int[]', doc: 'SLZ1 compressed byte array' },
        { label: 'maxOutputBytes: int', doc: 'Maximum permitted decompressed byte count' },
    ]),
    'Sha256.hash': createSig('Sha256.hash(input: string): string', 'Computes 64-character lowercase SHA-256 digest', [
        { label: 'input: string', doc: 'Input payload string' },
    ]),
    'HmacSha256.compute': createSig('HmacSha256.compute(key: string, message: string): string', 'Computes HMAC-SHA256 signature', [
        { label: 'key: string', doc: 'Secret cryptographic key' },
        { label: 'message: string', doc: 'Data to authenticate' },
    ]),
    'File.readBytes': createSig('File.readBytes(path: string): int[]', 'Reads raw binary file bytes (64 MiB cap)', [
        { label: 'path: string', doc: 'Target file path' },
    ]),
    'File.writeBytes': createSig('File.writeBytes(path: string, data: int[]): bool', 'Writes binary byte array to disk', [
        { label: 'path: string', doc: 'Destination file path' },
        { label: 'data: int[]', doc: 'Byte array (0..255)' },
    ]),
    'Dir.create': createSig('Dir.create(path: string): bool', 'Creates directory recursively (mkdir -p)', [
        { label: 'path: string', doc: 'Directory path' },
    ]),
    'Dir.list': createSig('Dir.list(path: string): string[]', 'Lists sorted directory entries', [
        { label: 'path: string', doc: 'Directory path' },
    ]),
    'Channel.select': createSig('Channel.select(channels: Channel[]): int', 'Multiplexes over channels and returns ready index or -1', [
        { label: 'channels: Channel[]', doc: 'Array of channels to poll' },
    ]),
    'Crypto.aeadEncrypt': createSig('Crypto.aeadEncrypt(key: int[], nonce: int[], plaintext: int[], aad: int[]): int[]', 'Encrypts using RFC 8439 ChaCha20-Poly1305 AEAD', [
        { label: 'key: int[]', doc: '32-byte encryption key' },
        { label: 'nonce: int[]', doc: '12-byte unique nonce' },
        { label: 'plaintext: int[]', doc: 'Plaintext byte array' },
        { label: 'aad: int[]', doc: 'Additional authenticated data bytes' },
    ]),
    'Crypto.aesGcmEncrypt': createSig('Crypto.aesGcmEncrypt(key: int[], nonce: int[], plaintext: int[], aad: int[]): int[]', 'Encrypts using constant-time AES-256-GCM AEAD', [
        { label: 'key: int[]', doc: '32-byte AES-256 key' },
        { label: 'nonce: int[]', doc: '12-byte unique IV/nonce' },
        { label: 'plaintext: int[]', doc: 'Plaintext byte array' },
        { label: 'aad: int[]', doc: 'Additional authenticated data bytes' },
    ]),
    'Crypto.pbkdf2Sha256': createSig('Crypto.pbkdf2Sha256(password: int[], salt: int[], iterations: int, dkLen: int): int[]', 'Derives key material via PBKDF2-HMAC-SHA256', [
        { label: 'password: int[]', doc: 'Password bytes' },
        { label: 'salt: int[]', doc: 'Salt bytes' },
        { label: 'iterations: int', doc: 'Iteration count (>= 1)' },
        { label: 'dkLen: int', doc: 'Desired derived key length in bytes' },
    ]),
    'Crypto.hkdfSha256': createSig('Crypto.hkdfSha256(ikm: int[], salt: int[], info: int[], outLen: int): int[]', 'Derives key material via RFC 5869 HKDF-SHA256', [
        { label: 'ikm: int[]', doc: 'Input keying material' },
        { label: 'salt: int[]', doc: 'Optional salt bytes' },
        { label: 'info: int[]', doc: 'Context/application-specific info bytes' },
        { label: 'outLen: int', doc: 'Output key length in bytes' },
    ]),
    'Crypto.ed25519Sign': createSig('Crypto.ed25519Sign(seed: int[], msg: int[]): int[]', 'Signs bytes using RFC 8032 Ed25519', [
        { label: 'seed: int[]', doc: '32-byte Ed25519 secret seed' },
        { label: 'msg: int[]', doc: 'Message bytes to sign' },
    ]),
    'Crypto.ed25519Verify': createSig('Crypto.ed25519Verify(pubKey: int[], msg: int[], sig: int[]): bool', 'Verifies an RFC 8032 Ed25519 signature', [
        { label: 'pubKey: int[]', doc: '32-byte Ed25519 public key' },
        { label: 'msg: int[]', doc: 'Original message bytes' },
        { label: 'sig: int[]', doc: '64-byte Ed25519 signature' },
    ]),
    'TcpListener.bind': createSig('TcpListener.bind(host: string, port: int): TcpListener', 'Binds IPv4/IPv6 TCP listener socket', [
        { label: 'host: string', doc: 'Bind address (e.g. "127.0.0.1", "0.0.0.0", "::1")' },
        { label: 'port: int', doc: 'TCP port (0 for ephemeral)' },
    ]),
    'TcpListener.bindTls': createSig('TcpListener.bindTls(host: string, port: int, certPem: string, keyPem: string): TcpListener', 'Binds IPv4/IPv6 TLS listener socket', [
        { label: 'host: string', doc: 'Bind address' },
        { label: 'port: int', doc: 'TCP port' },
        { label: 'certPem: string', doc: 'PEM certificate file path' },
        { label: 'keyPem: string', doc: 'PEM private key file path' },
    ]),
    'Sqlite.bindBlob': createSig('Sqlite.bindBlob(stmt: int, idx: int, bytes: int[]): bool', 'Binds binary BLOB parameter to SQLite prepared statement', [
        { label: 'stmt: int', doc: 'Prepared statement handle' },
        { label: 'idx: int', doc: '1-based parameter index' },
        { label: 'bytes: int[]', doc: 'Binary BLOB byte array' },
    ]),
};

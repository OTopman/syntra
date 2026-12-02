const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const extensionRoot = path.resolve(__dirname, '..');
const manifest = JSON.parse(fs.readFileSync(path.join(extensionRoot, 'package.json'), 'utf8'));
const syntraLanguage = manifest.contributes.languages.find((language) => language.id === 'syntra');

assert.ok(syntraLanguage, 'Syntra language contribution must exist');
assert.ok(syntraLanguage.filenames.includes('syntra.toml'), 'syntra.toml must receive the Syntra language ID');
assert.ok(manifest.activationEvents.includes('onLanguage:syntra'), 'opening a Syntra-language document must activate the extension');

const entryPoint = fs.readFileSync(path.join(extensionRoot, 'src', 'extension.ts'), 'utf8');
assert.match(entryPoint, /registerCompletionItemProvider\(\s*'syntra'/, 'manifest completions must be registered for the Syntra language');
assert.match(entryPoint, /registerDocumentSymbolProvider\(\s*'syntra'/, 'manifest symbols must be registered for the Syntra language');

const manifestProvider = fs.readFileSync(path.join(extensionRoot, 'src', 'manifest.ts'), 'utf8');
assert.match(manifestProvider, /endsWith\('syntra\.toml'\)/, 'the manifest provider must recognize syntra.toml');
assert.match(manifestProvider, /['"]memory_domains['"]/, 'strict memory_domains configuration must be suggested and documented by IntelliSense');

const snippets = JSON.parse(fs.readFileSync(path.join(extensionRoot, 'snippets', 'syntra.json'), 'utf8'));
const snippetText = Object.values(snippets).flatMap((snippet) => snippet.body).join('\n');
assert.doesNotMatch(snippetText, /memory_domains/, 'package snippets must not add an unenforced memory-domain setting');

const packageExample = fs.readFileSync(path.join(extensionRoot, '..', '..', '..', 'Package.syn'), 'utf8');
assert.doesNotMatch(packageExample, /memory_domains/, 'the checked-in package example must not select an unsupported mode');

process.stdout.write('Syntra TOML language activation and manifest providers are registered.\n');

const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const extensionRoot = path.resolve(__dirname, '..');
const manifest = JSON.parse(fs.readFileSync(path.join(extensionRoot, 'package.json'), 'utf8'));
const syntraLanguage = manifest.contributes.languages.find((language) => language.id === 'syntra');
const syntraTomlLanguage = manifest.contributes.languages.find((language) => language.id === 'syntra-toml');
const kestrelSchemaLanguage = manifest.contributes.languages.find((language) => language.id === 'kestrel-schema');

assert.ok(syntraLanguage, 'Syntra language contribution must exist');
assert.ok(syntraTomlLanguage, 'Dedicated syntra-toml language contribution must exist');
assert.ok(kestrelSchemaLanguage, 'Dedicated kestrel-schema language contribution must exist');
assert.ok(kestrelSchemaLanguage.extensions.includes('.kestrel') && kestrelSchemaLanguage.filenames.includes('schema.kestrel'), 'kestrel-schema must own .kestrel and schema.kestrel');
assert.ok(syntraTomlLanguage.filenames.includes('syntra.toml'), 'syntra.toml must be owned by syntra-toml');
assert.ok(!syntraLanguage.filenames.includes('syntra.toml'), 'syntra.toml must not collide with .syn language ID');
assert.ok(manifest.activationEvents.includes('onLanguage:syntra'), 'opening a Syntra-language document must activate the extension');
assert.ok(manifest.activationEvents.includes('onLanguage:syntra-toml'), 'opening syntra.toml must activate the extension');
assert.ok(manifest.activationEvents.includes('onLanguage:kestrel-schema'), 'opening schema.kestrel must activate the extension');
assert.ok(!manifest.activationEvents.includes('onStartupFinished'), 'extension must not activate in non-Syntra workspaces via onStartupFinished');

assert.ok(Array.isArray(manifest.contributes.debuggers) && manifest.contributes.debuggers.some((d) => d.type === 'syntra'), 'Syntra debugger must be contributed');
assert.ok(Array.isArray(manifest.contributes.breakpoints) && manifest.contributes.breakpoints.some((b) => b.language === 'syntra'), 'Syntra breakpoints must be contributed');
assert.ok(Array.isArray(manifest.contributes.taskDefinitions) && manifest.contributes.taskDefinitions.some((t) => t.type === 'syntra'), 'Syntra taskDefinitions must be contributed');
assert.ok(Array.isArray(manifest.contributes.problemMatchers) && manifest.contributes.problemMatchers.some((p) => p.name === 'syntra'), '$syntra problemMatcher must be contributed');

const entryPoint = fs.readFileSync(path.join(extensionRoot, 'src', 'extension.ts'), 'utf8');
assert.match(entryPoint, /registerCompletionItemProvider\(\s*'syntra'/, 'manifest completions must be registered for the Syntra language');
assert.match(entryPoint, /registerDocumentSymbolProvider\(\s*'syntra'/, 'manifest symbols must be registered for the Syntra language');
assert.equal((entryPoint.match(/registerCompletionItemProvider/g) || []).length, 1, 'CompletionItemProvider must be registered exactly once');

const manifestProvider = fs.readFileSync(path.join(extensionRoot, 'src', 'manifest.ts'), 'utf8');
assert.match(manifestProvider, /endsWith\('syntra\.toml'\)/, 'the manifest provider must recognize syntra.toml');
assert.match(manifestProvider, /['"]memory_domains['"]/, 'strict memory_domains configuration must be suggested and documented by IntelliSense');

const snippets = JSON.parse(fs.readFileSync(path.join(extensionRoot, 'snippets', 'syntra.json'), 'utf8'));
const snippetText = Object.values(snippets).flatMap((snippet) => snippet.body).join('\n');
assert.doesNotMatch(snippetText, /memory_domains/, 'package snippets must not add an unenforced memory-domain setting');
assert.doesNotMatch(snippetText, /\$\{7\|/, 'package snippet must not skip tabstop $6');

const packageExample = fs.readFileSync(path.join(extensionRoot, '..', '..', '..', 'Package.syn'), 'utf8');
assert.doesNotMatch(packageExample, /memory_domains/, 'the checked-in package example must not select an unsupported mode');

const commandsSrc = fs.readFileSync(path.join(extensionRoot, 'src', 'commands.ts'), 'utf8');
const contributedCommands = new Set((manifest.contributes.commands || []).map((c) => c.command));
for (const cmd of ['syntra.runFile', 'syntra.runFast', 'syntra.buildNative', 'syntra.buildRelease']) {
  assert.ok(contributedCommands.has(cmd), `package.json must contribute command ${cmd}`);
  assert.ok(commandsSrc.includes(`'${cmd}'`), `commands.ts must register command ${cmd}`);
}
assert.ok(commandsSrc.includes('vscode.workspace.isTrusted'), 'commands.ts must enforce workspace trust before running syn tasks');

assert.ok(fs.existsSync(path.join(extensionRoot, '.vscodeignore')), '.vscodeignore must exist for clean VSIX packaging');

process.stdout.write('Syntra manifest, activation, debugger, tasks, and packaging checks passed.\n');

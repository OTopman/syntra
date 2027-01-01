const assert = require('node:assert/strict');
const fs = require('node:fs');
const Module = require('node:module');
const path = require('node:path');

class Position {
    constructor(line, character) {
        this.line = line;
        this.character = character;
    }
}
class Range {
    constructor(startLine, startChar, endLine, endChar) {
        this.start = typeof startLine === 'number' ? new Position(startLine, startChar) : startLine;
        this.end = typeof endLine === 'number' ? new Position(endLine, endChar) : startChar;
    }
}
class Location {
    constructor(uri, range) {
        this.uri = uri;
        this.range = range;
    }
}
class MarkdownString {
    constructor(value = '') {
        this.value = value;
    }
}
class SnippetString {
    constructor(value = '') {
        this.value = value;
    }
}
class CompletionItem {
    constructor(label, kind) {
        this.label = label;
        this.kind = kind;
    }
}
class Hover {
    constructor(contents) {
        this.contents = contents;
    }
}
class ParameterInformation {
    constructor(label, documentation) {
        this.label = label;
        this.documentation = documentation;
    }
}
class SignatureInformation {
    constructor(label, documentation) {
        this.label = label;
        this.documentation = documentation;
        this.parameters = [];
    }
}
class SignatureHelp {
    constructor() {
        this.signatures = [];
        this.activeSignature = 0;
        this.activeParameter = 0;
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
class CodeAction {
    constructor(title, kind) {
        this.title = title;
        this.kind = kind;
    }
}
class CodeLens {
    constructor(range, command) {
        this.range = range;
        this.command = command;
    }
}
class WorkspaceEdit {
    constructor() {
        this.edits = [];
    }
    replace(uri, range, newText) {
        this.edits.push({ op: 'replace', uri, range, newText });
    }
    insert(uri, pos, newText) {
        this.edits.push({ op: 'insert', uri, pos, newText });
    }
}

const vscodeStub = {
    Position,
    Range,
    Location,
    MarkdownString,
    SnippetString,
    CompletionItem,
    Hover,
    ParameterInformation,
    SignatureInformation,
    SignatureHelp,
    DocumentSymbol,
    CodeAction,
    CodeLens,
    WorkspaceEdit,
    CodeActionKind: { QuickFix: 'quickfix' },
    CompletionItemKind: {
        Method: 1,
        Function: 2,
        Field: 4,
        Variable: 5,
        Class: 6,
        Module: 8,
        Property: 9,
        Snippet: 14,
        Reference: 17,
        EnumMember: 19,
        Constant: 20,
    },
    SymbolKind: {
        Class: 4,
        Property: 6,
        Field: 7,
        Boolean: 16,
        Key: 19,
        Event: 23,
    },
    DiagnosticSeverity: { Error: 0, Warning: 1 },
    Uri: { parse: (s) => ({ toString: () => s }) },
};

const origLoad = Module._load;
Module._load = function (req, parent, isMain) {
    if (req === 'vscode') return vscodeStub;
    return origLoad.call(this, req, parent, isMain);
};

let ks;
try {
    ks = require('../out/kestrelSchema.js');
} finally {
    Module._load = origLoad;
}

const repoRoot = path.resolve(__dirname, '..', '..', '..', '..');
const requiredSchemaPaths = [
    path.join(repoRoot, 'examples/syntraride_realtime/db/schema.kestrel'),
    path.join(repoRoot, 'examples/weelbaro_v2/db/schema.kestrel'),
];
const optionalSchemaPaths = [
    path.join(repoRoot, 'packages/kestrel/tests/e2e_ride_hailing/db/schema.kestrel'),
    path.join(repoRoot, 'packages/kestrel/tests/e2e_blog/db/schema.kestrel'),
].filter((p) => fs.existsSync(p));
const realSchemaPaths = [...requiredSchemaPaths, ...optionalSchemaPaths];

// 1. All tracked (and any locally checked-out package) Kestrel schema files parse with ZERO diagnostics!
for (const p of realSchemaPaths) {
    const src = fs.readFileSync(p, 'utf8');
    const parsed = ks.parseKestrelDocument(src);
    assert.deepEqual(parsed.diagnostics, [], `Expected 0 diagnostics on ${path.basename(path.dirname(path.dirname(p)))}/db/schema.kestrel, got: ${JSON.stringify(parsed.diagnostics)}`);
    assert.ok(parsed.tables.length >= 4, `Expected >= 4 tables in ${p}`);
}

const rideSchema = fs.readFileSync(requiredSchemaPaths[0], 'utf8');
const labels = (items) => items.map((i) => i.label);

// 2. Top-level completion suggests source & defineTable
const topItems = ks.computeKestrelCompletions('\ndef', 1, 3);
assert.ok(labels(topItems).includes('defineTable') && labels(topItems).includes('source'));

// 3. Dialect completion inside source('...')
const dialectItems = ks.computeKestrelCompletions("source('", 0, 8);
assert.deepEqual(labels(dialectItems), ['sqlite', 'postgres', 'mysql']);

// 4. Inside defineTable body after `field:` -> suggests `col` and `rel`
const bodyProbe = "source('sqlite');\ndefineTable('users', {\n    id: col.uuid().primaryKey().defaultRandom(),\n    email: \n});\n";
const valItems = ks.computeKestrelCompletions(bodyProbe, 3, 11);
assert.deepEqual(labels(valItems), ['col', 'rel']);

// 5. After `col.` -> suggests all 11 column types
const colDotProbe = "source('sqlite');\ndefineTable('users', {\n    email: col.\n});\n";
const colTypes = labels(ks.computeKestrelCompletions(colDotProbe, 2, 15));
for (const t of ['uuid', 'varchar', 'text', 'int', 'bigint', 'float', 'boolean', 'timestamp', 'json', 'bytes', 'enum']) {
    assert.ok(colTypes.includes(t), `col. must suggest ${t}`);
}

// 6. Type-safe chained modifiers (uuid vs int vs timestamp + no duplicates!)
const uuidChain = "defineTable('u', {\n    id: col.uuid().primaryKey().\n});\n";
const uuidMods = labels(ks.computeKestrelCompletions(uuidChain, 1, 32));
assert.ok(uuidMods.includes('defaultRandom') && uuidMods.includes('notNull') && uuidMods.includes('references'));
assert.ok(!uuidMods.includes('primaryKey'), 'already-used primaryKey must not be suggested again');
assert.ok(!uuidMods.includes('autoIncrement'), 'autoIncrement must not be suggested on uuid');
assert.ok(!uuidMods.includes('defaultNow'), 'defaultNow must not be suggested on uuid');

const intChain = "defineTable('u', {\n    id: col.int().\n});\n";
const intMods = labels(ks.computeKestrelCompletions(intChain, 1, 18));
assert.ok(intMods.includes('autoIncrement') && !intMods.includes('defaultRandom') && !intMods.includes('softDelete'));

const tsChain = "defineTable('u', {\n    createdAt: col.timestamp().\n});\n";
const tsMods = labels(ks.computeKestrelCompletions(tsChain, 1, 31));
assert.ok(tsMods.includes('defaultNow') && tsMods.includes('onUpdateNow') && tsMods.includes('softDelete'));
assert.ok(!tsMods.includes('autoIncrement'));

// 7. Enum .default('...') suggests exact enum member values!
const enumDefaultProbe = "defineTable('u', {\n    role: col.enum(['rider', 'driver', 'admin']).notNull().default('\n});\n";
const enumDefaults = labels(ks.computeKestrelCompletions(enumDefaultProbe, 1, 68));
assert.deepEqual(enumDefaults, ['rider', 'driver', 'admin']);

// 8. After `rel.` -> suggests all 4 relation builders
const relDotProbe = "defineTable('u', {\n    posts: rel.\n});\n";
assert.deepEqual(labels(ks.computeKestrelCompletions(relDotProbe, 1, 15)), ['hasOne', 'hasMany', 'belongsTo', 'manyToMany']);

// 9. Table & column completions inside `() => ` and `() => table.`
const arrowTblProbe = rideSchema + "\ndefineTable('payouts', {\n    id: col.uuid().primaryKey().defaultRandom(),\n    userId: col.uuid().references(() => \n});\n";
const arrowLine = arrowTblProbe.split('\n').length - 3;
const tblSuggestions = labels(ks.computeKestrelCompletions(arrowTblProbe, arrowLine, 40));
assert.ok(tblSuggestions.includes('users') && tblSuggestions.includes('rides') && tblSuggestions.includes('driver_profiles'));

const arrowColProbe = rideSchema + "\ndefineTable('payouts', {\n    id: col.uuid().primaryKey().defaultRandom(),\n    userId: col.uuid().references(() => users.\n});\n";
const colSuggestions = labels(ks.computeKestrelCompletions(arrowColProbe, arrowLine, 46));
assert.ok(colSuggestions.includes('id') && colSuggestions.includes('email') && colSuggestions.includes('walletCents'));

// 10. FK option keys & referential action values + belongsTo foreignKey column completion
const fkActionProbe = "defineTable('p', {\n    uid: col.uuid().references(() => users.id, { onDelete: '\n});\n";
assert.deepEqual(labels(ks.computeKestrelCompletions(fkActionProbe, 1, 60)), ['cascade', 'restrict', 'set null', 'no action']);

const belongsToFkProbe = rideSchema.replace(
    "rider:       rel.belongsTo(() => users, { foreignKey: 'riderId' }),",
    "rider:       rel.belongsTo(() => users, { foreignKey: '' }),"
);
const btLine = belongsToFkProbe.split('\n').findIndex((l) => l.includes("foreignKey: ''"));
const btCol = belongsToFkProbe.split('\n')[btLine].indexOf("''") + 1;
const fkCols = labels(ks.computeKestrelCompletions(belongsToFkProbe, btLine, btCol));
assert.ok(fkCols.includes('riderId') && fkCols.includes('driverId'));
assert.ok(fkCols.indexOf('riderId') < fkCols.indexOf('pickup'), 'FK columns targeting users must rank ahead of non-FK columns');

// 11. Table rules `(t) => [ ... ]`: `t.`, `t.index().`, `t.index().on(t.createdAt.desc(), t.`, `t.createdAt.`, `t.trigger().`
const rulesBase = [
    "source('sqlite');",
    "defineTable('rides', {",
    "    id: col.uuid().primaryKey(),",
    "    status: col.varchar(32).notNull(),",
    "    createdAt: col.timestamp().notNull(),",
    "}, (t) => [",
    "    t.",
    "]);",
].join('\n');
const tDotItems = labels(ks.computeKestrelCompletions(rulesBase, 6, 6));
for (const r of ['index', 'unique', 'primaryKey', 'check', 'trigger']) {
    assert.ok(tDotItems.includes(r), `t. must suggest table rule ${r}`);
}

const idxOnDot = rulesBase.replace('    t.', "    t.index('idx_s').");
assert.deepEqual(labels(ks.computeKestrelCompletions(idxOnDot, 6, 21)), ['on']);

const onColDot = rulesBase.replace('    t.', "    t.index('idx_s').on(t.createdAt.desc(), t.");
const onCols = labels(ks.computeKestrelCompletions(onColDot, 6, 46));
assert.ok(onCols.includes('id') && onCols.includes('status') && onCols.includes('createdAt'), `Expected table columns after t.createdAt.desc(), t., got ${onCols}`);

const dirDot = rulesBase.replace('    t.', "    t.index('idx_s').on(t.createdAt.");
assert.deepEqual(labels(ks.computeKestrelCompletions(dirDot, 6, 36)), ['asc', 'desc']);

const trgDot = rulesBase.replace('    t.', "    t.trigger('trg_a').");
assert.deepEqual(
    labels(ks.computeKestrelCompletions(trgDot, 6, 23)),
    ['afterInsert', 'beforeInsert', 'afterUpdate', 'beforeUpdate', 'afterDelete', 'beforeDelete']
);

// 12. Hover, Go-to-Definition, and Signature Help on real schema.kestrel
const rideLines = rideSchema.split('\n');
const fkLineIdx = rideLines.findIndex((l) => l.includes('references(() => users.id'));
const usersColPos = rideLines[fkLineIdx].indexOf('users.id');
const hoverUsers = ks.computeKestrelHover(rideSchema, fkLineIdx, usersColPos + 2);
assert.ok(hoverUsers && hoverUsers.contents.value.includes('Table `users`'));
const hoverId = ks.computeKestrelHover(rideSchema, fkLineIdx, usersColPos + 7);
assert.ok(hoverId && hoverId.contents.value.includes('users.id'));

const mockUri = vscodeStub.Uri.parse('file:///db/schema.kestrel');
const usersDefLine = rideLines.findIndex((l) => l.startsWith("defineTable('users'"));
const usersIdLine = rideLines.findIndex((l, idx) => idx > usersDefLine && l.trimStart().startsWith('id:'));
const defUsers = ks.computeKestrelDefinition(rideSchema, mockUri, fkLineIdx, usersColPos + 2);
assert.equal(defUsers.range.start.line, usersDefLine, "Cmd+Click on users must jump to defineTable('users', ...)");
const defId = ks.computeKestrelDefinition(rideSchema, mockUri, fkLineIdx, usersColPos + 7);
assert.equal(defId.range.start.line, usersIdLine, 'Cmd+Click on users.id must jump to users.id column');

const sigProbeLine = '    userId: col.uuid().references(() => users.id, ';
const sigHelp = ks.computeKestrelSignatureHelp(`defineTable('users', {\n${sigProbeLine}`, 1, sigProbeLine.length);
assert.ok(sigHelp && sigHelp.signatures[0].label.includes('references(') && sigHelp.activeParameter === 1);

// 13. Real-time type-safe semantic diagnostics catch every real schema error!
const badSchema = [
    "source('oracle');",
    "defineTable('users', {",
    "    id: col.uuid().primaryKey().autoIncrement(),",
    "    name: col.str().required(),",
    "    role: col.enum(['a', 'b']).default('z'),",
    "});",
    "defineTable('rides', {",
    "    id: col.int().primaryKey(),",
    "    aId: col.int().references(() => users.id),",
    "    bId: col.uuid().references(() => ghost.id),",
    "    cId: col.uuid().references(() => users.nope),",
    "    u1: col.uuid().references(() => users.id),",
    "    u2: col.uuid().references(() => users.id),",
    "    owner: rel.belongsTo(() => users),",
    "}, (t) => [",
    "    t.index('idx_bad').on(t.missingCol),",
    "]);",
].join('\n');
const badDiags = ks.parseKestrelDocument(badSchema).diagnostics.map((d) => d.message);
for (const expectedSubstr of [
    "Unsupported source dialect 'oracle'",
    ".autoIncrement() is only valid on col.int() or col.bigint()",
    "Did you mean 'col.varchar()'",
    "Did you mean '.notNull()'",
    "not a member of enum",
    "Foreign key type mismatch",
    "references unknown table 'ghost'",
    "unknown column 'users.nope'",
    "Ambiguous belongsTo",
    "references unknown column 'missingCol'",
]) {
    assert.ok(
        badDiags.some((m) => m.includes(expectedSubstr)),
        `Expected diagnostic containing "${expectedSubstr}", got:\n${badDiags.join('\n')}`
    );
}

// 14. Multi-line chains, immediate `references(` / `rel.belongsTo(` completions, FK type compatibility ranking
const multiLineCol = [
    "source('SQLite');",
    "defineTable('users', {",
    "    id: col.uuid()",
    "        .primaryKey()",
    "        .",
    "});",
].join('\n');
const mlMods = labels(ks.computeKestrelCompletions(multiLineCol, 4, 9));
assert.ok(mlMods.includes('defaultRandom') && mlMods.includes('notNull') && !mlMods.includes('primaryKey') && !mlMods.includes('autoIncrement'), `Multi-line col chain failed: ${mlMods}`);

const multiLineTrg = [
    "source('sqlite');",
    "defineTable('t1', {",
    "    id: col.int().primaryKey(),",
    "}, (t) => [",
    "    t.trigger('trg_ml')",
    "        .",
    "]);",
].join('\n');
const mlTrgEvs = labels(ks.computeKestrelCompletions(multiLineTrg, 5, 9));
assert.ok(mlTrgEvs.includes('afterInsert') && mlTrgEvs.includes('beforeDelete'));

const immRefProbe = rideSchema + "\ndefineTable('x', {\n    id: col.uuid().primaryKey(),\n    uid: col.uuid().references(\n});\n";
const immRefLine = immRefProbe.split('\n').length - 3;
const immRefItems = labels(ks.computeKestrelCompletions(immRefProbe, immRefLine, 31));
assert.ok(immRefItems.includes('() => users.id') && immRefItems.includes('() => rides.id'), `Immediate references( should suggest () => table.pk, got: ${immRefItems}`);

const fkCompatProbe = rideSchema + "\ndefineTable('x', {\n    id: col.int().primaryKey(),\n    uid: col.int().references(() => users.\n});\n";
const fkCompatItems = ks.computeKestrelCompletions(fkCompatProbe, immRefLine, 42);
const idItem = fkCompatItems.find((i) => i.label === 'id');
const walletItem = fkCompatItems.find((i) => i.label === 'walletCents');
assert.ok(idItem.detail.includes('incompatible with col.int()'), `Expected uuid id to be flagged incompatible with col.int(): ${idItem.detail}`);
assert.ok(walletItem.sortText < idItem.sortText, 'Compatible int column walletCents must sort before incompatible uuid id');

// 15. Strict parser/validator parity checks (missing (), missing varchar len, duplicate source, duplicate enum, empty table, defaultNow on varchar, etc.)
const strictBad = [
    "source('sqlite');",
    "source('postgres');",
    "defineTable('empty_tbl', {});",
    "defineTable('strict_tbl', {",
    "    id: col.uuid.primaryKey,",
    "    a: col.varchar(),",
    "    b: col.int(42),",
    "    c: col.varchar(20).defaultNow().references(() => strict_tbl),",
    "    e: col.enum(['foo-bar', 'foo_bar', 'foo-bar']),",
    "    m: rel.manyToMany(() => empty_tbl, { through: 'bad join!' }),",
    "}, (t) => [",
    "    t.index('idx_empty').on(),",
    "    t.check('chk_empty', ''),",
    "    t.trigger('trg_empty').afterInsert(''),",
    "]).bogus();",
].join('\n');
const strictDiags = ks.parseKestrelDocument(strictBad).diagnostics.map((d) => d.message);
for (const expectedSubstr of [
    'Duplicate source(...) declaration',
    "Table 'empty_tbl' must define at least one column",
    "Missing '()' after 'col.uuid'",
    "Missing '()' after '.primaryKey'",
    'col.varchar() requires a positive integer length',
    'col.int() takes no arguments',
    '.defaultNow() is only valid on col.timestamp()',
    'must specify a target column',
    "collides with generated constant 'FOO_BAR'",
    "Duplicate enum value 'foo-bar'",
    "Invalid through join table identifier 'bad join!'",
    "Index 'idx_empty' must reference at least one column",
    "Check constraint 'chk_empty' cannot have an empty SQL expression",
    "Trigger 'trg_empty' cannot have an empty SQL body",
    "Unknown table modifier '.bogus()'",
]) {
    assert.ok(
        strictDiags.some((m) => m.includes(expectedSubstr)),
        `Expected strict diagnostic "${expectedSubstr}", got:\n${strictDiags.join('\n')}`
    );
}

// Case-insensitive source('SQLite') is valid per parser.syn
const ciDiags = ks.parseKestrelDocument("source('SQLite');\ndefineTable('ok', {\n    id: col.int().primaryKey(),\n});\n").diagnostics;
assert.deepEqual(ciDiags, [], `Case-insensitive SQLite dialect must be valid: ${JSON.stringify(ciDiags)}`);

// 16. Quick-Fix Code Actions on typos & missing source(...)
const typoDoc = { uri: mockUri };
const actions = ks.computeKestrelCodeActions(typoDoc, [
    { source: 'kestrel', message: "Unknown column modifier '.required()'. Did you mean '.notNull()'?", range: new Range(1, 20, 1, 28) },
    { source: 'kestrel', message: "Missing source(...) directive. Add source('sqlite'), source('postgres'), or source('mysql') at the top.", range: new Range(0, 0, 0, 1) },
]);
assert.ok(actions.some((a) => a.title === "Replace with 'notNull'"), 'Expected quick-fix for .required() -> .notNull()');
assert.ok(actions.some((a) => a.title === "Add source('sqlite');"), 'Expected quick-fix for missing source(...)');

// 17. CodeLens actions on schema.kestrel (Generate Client, Generate Migration, Run Migrations, Validate Schema)
const lenses = ks.computeKestrelCodeLenses(rideSchema, mockUri);
assert.equal(lenses.length, 4, 'Expected 4 CodeLens actions on schema.kestrel');
assert.deepEqual(
    lenses.map((l) => l.command.command),
    ['syntra.kestrelClient', 'syntra.kestrelGenerate', 'syntra.kestrelMigrate', 'syntra.kestrelValidate']
);

process.stdout.write('All Kestrel Schema type-safe IntelliSense & semantic diagnostics tests passed.\n');

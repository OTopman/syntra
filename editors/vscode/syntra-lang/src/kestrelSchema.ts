/**
 * @fileoverview Full Type-Safe IntelliSense & Real-Time Semantic Validator for Kestrel Schema (`*.kestrel`).
 *
 * Mirrors `packages/kestrel/src/schema/parser.syn` and `validator.syn` directly in the editor so
 * `schema.kestrel` files get instant (<1ms), type-safe:
 *   - Context-aware autocomplete (`source`, `defineTable`, `col.<type>`, type-filtered `col.<type>().<modifier>`,
 *     `rel.<kind>`, `() => <table>.<column>`, `t.<rule>`, `t.<ownColumn>`, `t.<col>.asc()/desc()`,
 *     `t.trigger().<event>`, option keys & values `{ onDelete, onUpdate, foreignKey, through }`, enum defaults)
 *   - Real-time Pass 1 & Pass 2 diagnostics (unknown types/modifiers/tables/columns, FK type parity,
 *     invalid enum defaults, ambiguous `belongsTo`, invalid trigger/index rules, missing PK)
 *   - Hover docs, Go-to-Definition (`Cmd+Click`), Signature Help, Document Outline, References & Rename
 */

import * as vscode from 'vscode';

// ── Static Kestrel DSL Catalog (1:1 with packages/kestrel/src/schema/parser.syn) ──

interface DslMethodSpec {
    name: string;
    signature: string;
    snippet: string;
    detail: string;
    doc: string;
    /** Optional list of column kinds this modifier applies to (empty = all kinds). */
    allowedKinds?: string[];
}

export const KESTREL_DIALECTS: Array<{ name: string; detail: string; doc: string }> = [
    { name: 'sqlite', detail: 'SQLite (WAL + Foreign Keys)', doc: 'Local embedded SQLite database with WAL mode and strict foreign keys.' },
    { name: 'postgres', detail: 'PostgreSQL', doc: 'PostgreSQL wire-protocol database with TLS and connection pooling.' },
    { name: 'mysql', detail: 'MySQL / MariaDB', doc: 'MySQL / MariaDB wire-protocol database with TLS and connection pooling.' },
];

export const KESTREL_COLUMN_TYPES: DslMethodSpec[] = [
    { name: 'uuid', signature: 'col.uuid()', snippet: 'uuid()', detail: 'UUID string column', doc: 'Universally unique identifier (UUID v4) column. Commonly paired with `.primaryKey().defaultRandom()`.' },
    { name: 'varchar', signature: 'col.varchar(length: int)', snippet: 'varchar(${1:255})', detail: 'VARCHAR(n) string column', doc: 'Variable-length character string with maximum length constraint (e.g. `col.varchar(255)`).' },
    { name: 'text', signature: 'col.text()', snippet: 'text()', detail: 'TEXT string column', doc: 'Unbounded text column for long strings, hashes, or descriptions.' },
    { name: 'int', signature: 'col.int()', snippet: 'int()', detail: 'INTEGER column', doc: 'Signed integer column. Supports `.autoIncrement()` when used as a primary key.' },
    { name: 'bigint', signature: 'col.bigint()', snippet: 'bigint()', detail: 'BIGINT column', doc: '64-bit signed integer column. Supports `.autoIncrement()`.' },
    { name: 'float', signature: 'col.float()', snippet: 'float()', detail: 'DOUBLE / REAL float column', doc: 'Double-precision floating-point number column.' },
    { name: 'boolean', signature: 'col.boolean()', snippet: 'boolean()', detail: 'BOOLEAN column', doc: 'Boolean (`true` / `false`) column.' },
    { name: 'timestamp', signature: 'col.timestamp()', snippet: 'timestamp()', detail: 'TIMESTAMP column', doc: 'Timestamp column. Supports `.defaultNow()`, `.onUpdateNow()`, and `.softDelete()`.' },
    { name: 'json', signature: 'col.json()', snippet: 'json()', detail: 'JSON / JSONB column', doc: 'Structured JSON document column.' },
    { name: 'bytes', signature: 'col.bytes()', snippet: 'bytes()', detail: 'BLOB / BYTEA binary column', doc: 'Raw binary byte-array column.' },
    { name: 'enum', signature: 'col.enum(values: string[])', snippet: "enum(['${1:value1}', '${2:value2}'])", detail: 'Typed string enum column', doc: 'Generates a strongly-typed Syntra enum class (e.g. `UserRole`) and SQL CHECK/ENUM constraint.' },
];

export const KESTREL_COLUMN_MODIFIERS: DslMethodSpec[] = [
    { name: 'primaryKey', signature: '.primaryKey()', snippet: 'primaryKey()', detail: 'Primary Key constraint', doc: 'Marks this column as the table primary key (implicitly `NOT NULL`).' },
    { name: 'autoIncrement', signature: '.autoIncrement()', snippet: 'autoIncrement()', detail: 'Auto-incrementing integer PK', doc: 'Enables database auto-increment (`AUTOINCREMENT` / `SERIAL` / `AUTO_INCREMENT`). Valid only on `col.int()` or `col.bigint()`.', allowedKinds: ['int', 'bigint'] },
    { name: 'defaultRandom', signature: '.defaultRandom()', snippet: 'defaultRandom()', detail: 'Generate random UUID v4 default', doc: 'Automatically generates a cryptographically random UUID v4 on insert. Valid only on `col.uuid()`.', allowedKinds: ['uuid'] },
    { name: 'notNull', signature: '.notNull()', snippet: 'notNull()', detail: 'NOT NULL constraint', doc: 'Requires a non-null value in SQL and generates a non-nullable Syntra field.' },
    { name: 'unique', signature: '.unique()', snippet: 'unique()', detail: 'UNIQUE constraint', doc: 'Enforces uniqueness across all rows in this table.' },
    { name: 'hidden', signature: '.hidden()', snippet: 'hidden()', detail: 'Exclude from default SELECT & JSON', doc: 'Hides sensitive fields (like `passwordHash`) from default queries and serialization unless explicitly selected.' },
    { name: 'softDelete', signature: '.softDelete()', snippet: 'softDelete()', detail: 'Soft-delete timestamp column', doc: 'Marks this nullable timestamp column for automatic soft-deletes (`deleted_at IS NULL` filtering).', allowedKinds: ['timestamp'] },
    { name: 'defaultNow', signature: '.defaultNow()', snippet: 'defaultNow()', detail: 'Default to CURRENT_TIMESTAMP', doc: 'Populates this timestamp column with the current timestamp on insert.', allowedKinds: ['timestamp'] },
    { name: 'onUpdateNow', signature: '.onUpdateNow()', snippet: 'onUpdateNow()', detail: 'Auto-update timestamp trigger', doc: 'Automatically updates this timestamp column on every `UPDATE` (generates DB trigger where needed).', allowedKinds: ['timestamp'] },
    { name: 'column', signature: ".column(sqlName: string)", snippet: "column('${1:sql_column_name}')", detail: 'Custom physical SQL column name', doc: 'Maps this Syntra field name to a different physical SQL column name (e.g. `.column(\'full_name\')`).' },
    { name: 'default', signature: '.default(value: string | number | boolean)', snippet: 'default(${1})', detail: 'Default column value', doc: 'Sets a SQL `DEFAULT` literal matching the column type.' },
    { name: 'references', signature: '.references(() => table.column, options?)', snippet: "references(() => ${1:table}.${2:id}, { onDelete: '${3|cascade,restrict,set null,no action|}' })", detail: 'Foreign key reference', doc: 'Declares a type-checked foreign key referencing another table column. Optional `{ onDelete, onUpdate }`.' },
];

export const KESTREL_RELATION_METHODS: DslMethodSpec[] = [
    { name: 'hasOne', signature: 'rel.hasOne(() => targetTable.fkField)', snippet: 'hasOne(() => ${1:table}.${2:fkField})', detail: '1:1 relation', doc: 'Defines a one-to-one relation where the target table holds the foreign key.' },
    { name: 'hasMany', signature: 'rel.hasMany(() => targetTable.fkField)', snippet: 'hasMany(() => ${1:table}.${2:fkField})', detail: '1:N relation', doc: 'Defines a one-to-many relation where the target table holds the foreign key.' },
    { name: 'belongsTo', signature: 'rel.belongsTo(() => targetTable, options?)', snippet: 'belongsTo(() => ${1:table})', detail: 'N:1 relation', doc: 'Defines a belongs-to relation via a `.references()` foreign key on this table. Pass `{ foreignKey: \'field\' }` if multiple FKs target the same table.' },
    { name: 'manyToMany', signature: "rel.manyToMany(() => targetTable, { through: 'join_table' })", snippet: "manyToMany(() => ${1:table}, { through: '${2:join_table}' })", detail: 'M:N relation', doc: 'Defines a many-to-many relation through an explicit or auto-synthesized join table.' },
];

export const KESTREL_TABLE_RULES: DslMethodSpec[] = [
    { name: 'index', signature: "t.index(name: string).on(...columns)", snippet: "index('${1:idx_name}').on(${2})", detail: 'Create non-unique index', doc: 'Creates a SQL index on one or more columns of this table (supports `.asc()` / `.desc()`).' },
    { name: 'unique', signature: "t.unique(name: string).on(...columns)", snippet: "unique('${1:uq_name}').on(${2})", detail: 'Create composite unique index', doc: 'Creates a SQL `UNIQUE` index across one or more columns of this table.' },
    { name: 'primaryKey', signature: 't.primaryKey(...columns)', snippet: 'primaryKey(${1})', detail: 'Composite primary key', doc: 'Defines a composite primary key spanning multiple columns of this table.' },
    { name: 'check', signature: "t.check(name: string, sqlExpr: string)", snippet: "check('${1:chk_name}', '${2:expr}')", detail: 'SQL CHECK constraint', doc: 'Adds a named SQL `CHECK (...)` constraint to the table.' },
    { name: 'trigger', signature: "t.trigger(name: string).afterInsert(sql)", snippet: "trigger('${1:trg_name}').${2|afterInsert,beforeInsert,afterUpdate,beforeUpdate,afterDelete,beforeDelete|}(\"${3:SQL}\")", detail: 'Database trigger', doc: 'Adds a named SQL trigger (`afterInsert`, `beforeInsert`, `afterUpdate`, `beforeUpdate`, `afterDelete`, `beforeDelete`).' },
];

export const KESTREL_TRIGGER_EVENTS: DslMethodSpec[] = [
    { name: 'afterInsert', signature: '.afterInsert(sqlBody: string)', snippet: 'afterInsert("${1:SQL}")', detail: 'AFTER INSERT trigger', doc: 'Executes SQL body after each row is inserted.' },
    { name: 'beforeInsert', signature: '.beforeInsert(sqlBody: string)', snippet: 'beforeInsert("${1:SQL}")', detail: 'BEFORE INSERT trigger', doc: 'Executes SQL body before each row is inserted.' },
    { name: 'afterUpdate', signature: '.afterUpdate(sqlBody: string)', snippet: 'afterUpdate("${1:SQL}")', detail: 'AFTER UPDATE trigger', doc: 'Executes SQL body after each row is updated.' },
    { name: 'beforeUpdate', signature: '.beforeUpdate(sqlBody: string)', snippet: 'beforeUpdate("${1:SQL}")', detail: 'BEFORE UPDATE trigger', doc: 'Executes SQL body before each row is updated.' },
    { name: 'afterDelete', signature: '.afterDelete(sqlBody: string)', snippet: 'afterDelete("${1:SQL}")', detail: 'AFTER DELETE trigger', doc: 'Executes SQL body after each row is deleted.' },
    { name: 'beforeDelete', signature: '.beforeDelete(sqlBody: string)', snippet: 'beforeDelete("${1:SQL}")', detail: 'BEFORE DELETE trigger', doc: 'Executes SQL body before each row is deleted.' },
];

export const KESTREL_FK_ACTIONS = [
    { name: 'cascade', detail: 'CASCADE', doc: 'Propagate parent delete/update to referencing child rows.' },
    { name: 'restrict', detail: 'RESTRICT', doc: 'Reject parent delete/update while child rows reference it.' },
    { name: 'set null', detail: 'SET NULL', doc: 'Set foreign key column to NULL on parent delete/update.' },
    { name: 'no action', detail: 'NO ACTION', doc: 'Defer referential integrity check without automatic action.' },
];

const RESERVED_SYNTRA_KEYWORDS = new Set([
    'class', 'enum', 'custom', 'struct', 'interface', 'func', 'fn', 'async', 'await',
    'return', 'if', 'else', 'while', 'for', 'in', 'match', 'try', 'catch', 'finally',
    'throw', 'new', 'public', 'private', 'protected', 'static', 'const', 'import', 'as',
    'from', 'extends', 'implements', 'this', 'super', 'true', 'false', 'null', 'void',
    'int', 'float', 'bool', 'string', 'any', 'auto', 'namespace', 'extern', 'select', 'case', 'default',
]);

const RESERVED_KESTREL_MEMBERS = new Set([
    'transaction', 'raw', 'exec', 'query', 'close', 'ping', 'dialect', 'migrate', 'onQuery',
    'open', 'connect', 'memory', 'sqlite', 'postgres', 'mysql',
]);

const VALID_COL_TYPE_SET = new Set(KESTREL_COLUMN_TYPES.map((m) => m.name));
const VALID_MODIFIER_SET = new Set(KESTREL_COLUMN_MODIFIERS.map((m) => m.name));
const VALID_REL_SET = new Set(KESTREL_RELATION_METHODS.map((m) => m.name));
const VALID_RULE_SET = new Set(KESTREL_TABLE_RULES.map((m) => m.name));
const VALID_TRIGGER_SET = new Set(KESTREL_TRIGGER_EVENTS.map((m) => m.name));
const VALID_FK_ACTIONS = new Set(['CASCADE', 'SET NULL', 'SET_NULL', 'SETNULL', 'RESTRICT', 'NO ACTION', 'NO_ACTION', 'NOACTION']);

const MODIFIER_TYPO_HINTS: Record<string, string> = {
    required: 'notNull',
    nonNull: 'notNull',
    pk: 'primaryKey',
    primary: 'primaryKey',
    autoincrement: 'autoIncrement',
    autoInc: 'autoIncrement',
    secret: 'hidden',
    omit: 'hidden',
    name: 'column',
    map: 'column',
    fk: 'references',
    ref: 'references',
};

const COL_TYPE_TYPO_HINTS: Record<string, string> = {
    str: 'varchar',
    string: 'varchar',
    bool: 'boolean',
    integer: 'int',
    number: 'int',
    double: 'float',
    datetime: 'timestamp',
    date: 'timestamp',
    blob: 'bytes',
    binary: 'bytes',
};

// ── Fault-Tolerant Token & AST Representation ──

export interface TextSpan {
    start: number;
    end: number;
    startLine: number;
    startCol: number;
    endLine: number;
    endCol: number;
}

type TokenKind =
    | 'IDENT'
    | 'STRING'
    | 'INT'
    | 'FLOAT'
    | 'ARROW'
    | 'LPAREN'
    | 'RPAREN'
    | 'LBRACE'
    | 'RBRACE'
    | 'LBRACKET'
    | 'RBRACKET'
    | 'DOT'
    | 'COMMA'
    | 'COLON'
    | 'SEMI'
    | 'EQUALS'
    | 'EOF';

interface KToken {
    kind: TokenKind;
    text: string;
    raw: string;
    span: TextSpan;
}

export interface KestrelDiag {
    span: TextSpan;
    message: string;
    severity: 'error' | 'warning';
}

export interface ParsedFk {
    targetTable: string;
    targetTableSpan: TextSpan;
    targetField: string;
    targetFieldSpan?: TextSpan;
    onDelete?: string;
    onDeleteSpan?: TextSpan;
    onUpdate?: string;
    onUpdateSpan?: TextSpan;
}

export interface ParsedColumn {
    fieldName: string;
    fieldSpan: TextSpan;
    fullSpan: TextSpan;
    kind: string;
    kindSpan: TextSpan;
    length?: number;
    enumValues: string[];
    modifiers: Array<{ name: string; span: TextSpan }>;
    isPrimaryKey: boolean;
    isAutoIncrement: boolean;
    isDefaultRandom: boolean;
    isNotNull: boolean;
    isUnique: boolean;
    isHidden: boolean;
    isSoftDelete: boolean;
    isDefaultNow: boolean;
    isOnUpdateNow: boolean;
    columnName: string;
    defaultInfo?: { kind: 'string' | 'int' | 'float' | 'bool'; value: string; span: TextSpan };
    fk?: ParsedFk;
}

export interface ParsedRelation {
    fieldName: string;
    fieldSpan: TextSpan;
    fullSpan: TextSpan;
    kind: string;
    kindSpan: TextSpan;
    targetTable: string;
    targetTableSpan: TextSpan;
    targetField?: string;
    targetFieldSpan?: TextSpan;
    foreignKey?: string;
    foreignKeySpan?: TextSpan;
    through?: string;
    throughSpan?: TextSpan;
}

export interface ParsedIndex {
    name: string;
    isUnique: boolean;
    span: TextSpan;
    columns: Array<{ field: string; span: TextSpan; dir?: string; dirSpan?: TextSpan }>;
}

export interface ParsedCheck {
    name: string;
    sql: string;
    span: TextSpan;
}

export interface ParsedTrigger {
    name: string;
    timing: string;
    timingSpan: TextSpan;
    sql: string;
    span: TextSpan;
}

export interface ParsedTable {
    name: string;
    nameSpan: TextSpan;
    dbName: string;
    fullSpan: TextSpan;
    bodyStart: number;
    bodyEnd: number;
    rulesParamName?: string;
    rulesStart?: number;
    rulesEnd?: number;
    columns: ParsedColumn[];
    relations: ParsedRelation[];
    indexes: ParsedIndex[];
    compositePkFields: Array<{ field: string; span: TextSpan }>;
    checks: ParsedCheck[];
    triggers: ParsedTrigger[];
}

export interface ParsedKestrelSchema {
    sourceDialect?: string;
    sourceSpan?: TextSpan;
    tables: ParsedTable[];
    diagnostics: KestrelDiag[];
}

// ── Line/Offset Helper & Lexer ──

function computeLineStarts(text: string): number[] {
    const starts = [0];
    for (let i = 0; i < text.length; i++) {
        if (text.charCodeAt(i) === 10) {
            starts.push(i + 1);
        }
    }
    return starts;
}

function offsetToLineCol(lineStarts: number[], offset: number): { line: number; col: number } {
    let lo = 0;
    let hi = lineStarts.length - 1;
    while (lo < hi) {
        const mid = (lo + hi + 1) >> 1;
        if (lineStarts[mid] <= offset) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    return { line: lo, col: Math.max(0, offset - lineStarts[lo]) };
}

function makeSpan(lineStarts: number[], start: number, end: number): TextSpan {
    const s = offsetToLineCol(lineStarts, start);
    const e = offsetToLineCol(lineStarts, Math.max(start, end));
    return { start, end: Math.max(start, end), startLine: s.line, startCol: s.col, endLine: e.line, endCol: e.col };
}

function spanToRange(span: TextSpan): vscode.Range {
    return new vscode.Range(span.startLine, span.startCol, span.endLine, span.endCol);
}

function toSnakeCase(input: string): string {
    return input
        .replace(/([a-z0-9])([A-Z])/g, '$1_$2')
        .replace(/[-\s]+/g, '_')
        .toLowerCase();
}

function toCamelCase(input: string): string {
    return input.replace(/_([a-zA-Z0-9])/g, (_, ch: string) => ch.toUpperCase());
}

function isValidIdent(s: string): boolean {
    return /^[A-Za-z_][A-Za-z0-9_]*$/.test(s);
}

function tokenizeKestrel(text: string, lineStarts: number[], diags: KestrelDiag[]): KToken[] {
    const tokens: KToken[] = [];
    const n = text.length;
    let i = 0;

    while (i < n) {
        const ch = text[i];
        if (ch === ' ' || ch === '\t' || ch === '\r' || ch === '\n') {
            i++;
            continue;
        }
        // Line comment
        if (ch === '/' && i + 1 < n && text[i + 1] === '/') {
            i += 2;
            while (i < n && text[i] !== '\n') i++;
            continue;
        }
        // Block comment
        if (ch === '/' && i + 1 < n && text[i + 1] === '*') {
            const start = i;
            i += 2;
            let closed = false;
            while (i + 1 < n) {
                if (text[i] === '*' && text[i + 1] === '/') {
                    i += 2;
                    closed = true;
                    break;
                }
                i++;
            }
            if (!closed) {
                diags.push({ span: makeSpan(lineStarts, start, n), message: 'Unterminated block comment', severity: 'error' });
                break;
            }
            continue;
        }
        // Strings
        if (ch === "'" || ch === '"') {
            const quote = ch;
            const start = i;
            i++;
            let val = '';
            let closed = false;
            while (i < n) {
                const c = text[i];
                if (c === '\\' && i + 1 < n) {
                    const nxt = text[i + 1];
                    if (nxt === 'n') val += '\n';
                    else if (nxt === 'r') val += '\r';
                    else if (nxt === 't') val += '\t';
                    else val += nxt;
                    i += 2;
                    continue;
                }
                if (c === quote) {
                    i++;
                    closed = true;
                    break;
                }
                if (c === '\n') break;
                val += c;
                i++;
            }
            if (!closed) {
                diags.push({ span: makeSpan(lineStarts, start, i), message: 'Unterminated string literal', severity: 'error' });
            }
            tokens.push({ kind: 'STRING', text: val, raw: text.slice(start, i), span: makeSpan(lineStarts, start, i) });
            continue;
        }
        // Numbers (including negative numbers)
        if ((ch >= '0' && ch <= '9') || (ch === '-' && i + 1 < n && text[i + 1] >= '0' && text[i + 1] <= '9')) {
            const start = i;
            if (ch === '-') i++;
            while (i < n && text[i] >= '0' && text[i] <= '9') i++;
            let isFloat = false;
            if (i < n && text[i] === '.' && i + 1 < n && text[i + 1] >= '0' && text[i + 1] <= '9') {
                isFloat = true;
                i++;
                while (i < n && text[i] >= '0' && text[i] <= '9') i++;
            }
            const raw = text.slice(start, i);
            tokens.push({ kind: isFloat ? 'FLOAT' : 'INT', text: raw, raw, span: makeSpan(lineStarts, start, i) });
            continue;
        }
        // Identifiers
        if ((ch >= 'a' && ch <= 'z') || (ch >= 'A' && ch <= 'Z') || ch === '_') {
            const start = i;
            i++;
            while (i < n && /[A-Za-z0-9_]/.test(text[i])) i++;
            const raw = text.slice(start, i);
            tokens.push({ kind: 'IDENT', text: raw, raw, span: makeSpan(lineStarts, start, i) });
            continue;
        }
        // Arrow `=>`
        if (ch === '=' && i + 1 < n && text[i + 1] === '>') {
            tokens.push({ kind: 'ARROW', text: '=>', raw: '=>', span: makeSpan(lineStarts, i, i + 2) });
            i += 2;
            continue;
        }
        const singleMap: Record<string, TokenKind> = {
            '(': 'LPAREN',
            ')': 'RPAREN',
            '{': 'LBRACE',
            '}': 'RBRACE',
            '[': 'LBRACKET',
            ']': 'RBRACKET',
            '.': 'DOT',
            ',': 'COMMA',
            ':': 'COLON',
            ';': 'SEMI',
            '=': 'EQUALS',
        };
        const sk = singleMap[ch];
        if (sk) {
            tokens.push({ kind: sk, text: ch, raw: ch, span: makeSpan(lineStarts, i, i + 1) });
            i++;
            continue;
        }
        i++;
    }

    tokens.push({ kind: 'EOF', text: '', raw: '', span: makeSpan(lineStarts, n, n) });
    return tokens;
}

// ── Fault-Tolerant Parser + Two-Pass Semantic Validator ──

export function parseKestrelDocument(text: string): ParsedKestrelSchema {
    const lineStarts = computeLineStarts(text);
    const diagnostics: KestrelDiag[] = [];
    const tokens = tokenizeKestrel(text, lineStarts, diagnostics);
    let pos = 0;

    const cur = (): KToken => tokens[Math.min(pos, tokens.length - 1)];
    const peek = (offset = 1): KToken => tokens[Math.min(pos + offset, tokens.length - 1)];
    const adv = (): KToken => {
        const t = cur();
        if (pos < tokens.length - 1) pos++;
        return t;
    };
    const matchKind = (k: TokenKind): boolean => {
        if (cur().kind === k) {
            adv();
            return true;
        }
        return false;
    };

    const schema: ParsedKestrelSchema = { tables: [], diagnostics };

    const skipToTopLevelBoundary = () => {
        let depth = 0;
        while (cur().kind !== 'EOF') {
            const k = cur().kind;
            if (k === 'LPAREN' || k === 'LBRACE' || k === 'LBRACKET') depth++;
            else if (k === 'RPAREN' || k === 'RBRACE' || k === 'RBRACKET') {
                if (depth > 0) depth--;
                else {
                    adv();
                    break;
                }
            } else if (depth === 0 && (k === 'SEMI' || (k === 'IDENT' && (cur().text === 'defineTable' || cur().text === 'source' || cur().text === 'datasource')))) {
                if (k === 'SEMI') adv();
                break;
            }
            adv();
        }
    };

    const skipBalanced = (open: TokenKind, close: TokenKind) => {
        if (cur().kind !== open) return;
        let depth = 0;
        while (cur().kind !== 'EOF') {
            if (cur().kind === open) depth++;
            else if (cur().kind === close) {
                depth--;
                adv();
                if (depth <= 0) return;
                continue;
            }
            adv();
        }
    };

    const parseTableRule = (tbl: ParsedTable, paramName: string) => {
        const pTok = cur();
        if (pTok.kind !== 'IDENT') {
            diagnostics.push({ span: pTok.span, message: `Expected '${paramName}.<rule>'`, severity: 'error' });
            adv();
            return;
        }
        if (pTok.text !== paramName) {
            diagnostics.push({ span: pTok.span, message: `Expected callback parameter '${paramName}', found '${pTok.text}'`, severity: 'error' });
        }
        adv();
        if (!matchKind('DOT')) return;
        const ruleTok = cur();
        if (ruleTok.kind !== 'IDENT') return;
        adv();

        const ruleName = ruleTok.text;
        if (!VALID_RULE_SET.has(ruleName)) {
            diagnostics.push({
                span: ruleTok.span,
                message: `Unknown table rule '${paramName}.${ruleName}'. Expected index, unique, primaryKey, check, or trigger.`,
                severity: 'error',
            });
            if (cur().kind === 'LPAREN') skipBalanced('LPAREN', 'RPAREN');
            return;
        }

        if (ruleName === 'index' || ruleName === 'unique') {
            const isUnique = ruleName === 'unique';
            if (!matchKind('LPAREN')) return;
            const nameTok = cur();
            const idxName = nameTok.kind === 'STRING' ? adv().text : '';
            matchKind('RPAREN');
            const idx: ParsedIndex = {
                name: idxName,
                isUnique,
                span: makeSpan(lineStarts, pTok.span.start, cur().span.end),
                columns: [],
            };
            if (matchKind('DOT')) {
                const onTok = cur();
                if (onTok.kind === 'IDENT' && onTok.text === 'on') {
                    adv();
                    if (matchKind('LPAREN')) {
                        while (cur().kind !== 'RPAREN' && cur().kind !== 'EOF') {
                            let colTok: KToken | null = null;
                            if (cur().kind === 'STRING') {
                                colTok = adv();
                            } else if (cur().kind === 'IDENT') {
                                const refParam = adv();
                                if (refParam.text !== paramName) {
                                    diagnostics.push({
                                        span: refParam.span,
                                        message: `Expected '${paramName}.<column>', found '${refParam.text}'`,
                                        severity: 'error',
                                    });
                                }
                                if (matchKind('DOT') && cur().kind === 'IDENT') {
                                    colTok = adv();
                                }
                            }
                            let dir: string | undefined;
                            let dirSpan: TextSpan | undefined;
                            if (matchKind('DOT') && cur().kind === 'IDENT') {
                                const dTok = adv();
                                dir = dTok.text;
                                dirSpan = dTok.span;
                                if (matchKind('LPAREN')) matchKind('RPAREN');
                                if (dir !== 'asc' && dir !== 'desc') {
                                    diagnostics.push({
                                        span: dTok.span,
                                        message: `Expected '.asc()' or '.desc()', found '.${dir}()'`,
                                        severity: 'error',
                                    });
                                }
                            }
                            if (colTok) {
                                idx.columns.push({ field: colTok.text, span: colTok.span, dir, dirSpan });
                            }
                            if (!matchKind('COMMA')) break;
                        }
                        matchKind('RPAREN');
                    }
                } else if (onTok.kind === 'IDENT') {
                    diagnostics.push({ span: onTok.span, message: `Expected '.on(...)' after ${ruleName}(...)`, severity: 'error' });
                    adv();
                }
            }
            tbl.indexes.push(idx);
            return;
        }

        if (ruleName === 'primaryKey') {
            if (!matchKind('LPAREN')) return;
            while (cur().kind !== 'RPAREN' && cur().kind !== 'EOF') {
                if (cur().kind === 'STRING') {
                    const tok = adv();
                    tbl.compositePkFields.push({ field: tok.text, span: tok.span });
                } else if (cur().kind === 'IDENT') {
                    const refParam = adv();
                    if (refParam.text !== paramName) {
                        diagnostics.push({ span: refParam.span, message: `Expected '${paramName}.<column>'`, severity: 'error' });
                    }
                    if (matchKind('DOT') && cur().kind === 'IDENT') {
                        const fieldTok = adv();
                        tbl.compositePkFields.push({ field: fieldTok.text, span: fieldTok.span });
                    }
                } else {
                    break;
                }
                if (!matchKind('COMMA')) break;
            }
            matchKind('RPAREN');
            return;
        }

        if (ruleName === 'check') {
            if (!matchKind('LPAREN')) return;
            const nameTok = cur().kind === 'STRING' ? adv() : null;
            matchKind('COMMA');
            const sqlTok = cur().kind === 'STRING' ? adv() : null;
            const endTok = cur();
            matchKind('RPAREN');
            tbl.checks.push({
                name: nameTok?.text ?? '',
                sql: sqlTok?.text ?? '',
                span: makeSpan(lineStarts, pTok.span.start, endTok.span.end),
            });
            return;
        }

        if (ruleName === 'trigger') {
            if (!matchKind('LPAREN')) return;
            const nameTok = cur().kind === 'STRING' ? adv() : null;
            matchKind('RPAREN');
            if (!matchKind('DOT')) return;
            const evTok = cur();
            if (evTok.kind !== 'IDENT') return;
            adv();
            if (!VALID_TRIGGER_SET.has(evTok.text)) {
                diagnostics.push({
                    span: evTok.span,
                    message: `Unknown trigger timing '.${evTok.text}()'. Expected afterInsert, beforeInsert, afterUpdate, beforeUpdate, afterDelete, or beforeDelete.`,
                    severity: 'error',
                });
            }
            let sql = '';
            if (matchKind('LPAREN')) {
                if (cur().kind === 'STRING') sql = adv().text;
                matchKind('RPAREN');
            }
            tbl.triggers.push({
                name: nameTok?.text ?? '',
                timing: evTok.text,
                timingSpan: evTok.span,
                sql,
                span: makeSpan(lineStarts, pTok.span.start, cur().span.end),
            });
        }
    };

    const parseColumnChain = (fieldTok: KToken): ParsedColumn | null => {
        if (!matchKind('DOT')) return null;
        const kindTok = cur();
        if (kindTok.kind !== 'IDENT') return null;
        adv();

        const kind = kindTok.text;
        if (!VALID_COL_TYPE_SET.has(kind)) {
            const hint = COL_TYPE_TYPO_HINTS[kind];
            diagnostics.push({
                span: kindTok.span,
                message: hint
                    ? `Unknown column type 'col.${kind}()'. Did you mean 'col.${hint}()'?`
                    : `Unknown column type 'col.${kind}()'. Expected: uuid, varchar, text, int, bigint, float, boolean, timestamp, json, bytes, or enum.`,
                severity: 'error',
            });
        }

        const col: ParsedColumn = {
            fieldName: fieldTok.text,
            fieldSpan: fieldTok.span,
            fullSpan: fieldTok.span,
            kind,
            kindSpan: kindTok.span,
            enumValues: [],
            modifiers: [],
            isPrimaryKey: false,
            isAutoIncrement: false,
            isDefaultRandom: false,
            isNotNull: false,
            isUnique: false,
            isHidden: false,
            isSoftDelete: false,
            isDefaultNow: false,
            isOnUpdateNow: false,
            columnName: toSnakeCase(fieldTok.text),
        };

        // Parse type arguments: varchar(n), enum(['a', 'b']), etc.
        if (matchKind('LPAREN')) {
            if (kind === 'varchar') {
                if (cur().kind === 'INT') {
                    col.length = Number(adv().text);
                } else if (cur().kind === 'RPAREN') {
                    diagnostics.push({ span: kindTok.span, message: 'col.varchar() requires a positive integer length (e.g. col.varchar(255))', severity: 'error' });
                } else {
                    diagnostics.push({ span: cur().span, message: 'col.varchar() expects a positive integer length (e.g. col.varchar(255))', severity: 'error' });
                    adv();
                }
            } else if (kind === 'enum') {
                if (matchKind('LBRACKET')) {
                    while (cur().kind !== 'RBRACKET' && cur().kind !== 'EOF') {
                        if (cur().kind === 'STRING') {
                            col.enumValues.push(adv().text);
                        } else {
                            diagnostics.push({ span: cur().span, message: 'col.enum([...]) values must be string literals', severity: 'error' });
                            adv();
                        }
                        if (!matchKind('COMMA')) break;
                    }
                    matchKind('RBRACKET');
                } else {
                    diagnostics.push({ span: cur().span, message: "col.enum() expects a string array (e.g. col.enum(['a', 'b']))", severity: 'error' });
                }
            } else if (VALID_COL_TYPE_SET.has(kind)) {
                if (cur().kind !== 'RPAREN') {
                    diagnostics.push({ span: cur().span, message: `col.${kind}() takes no arguments`, severity: 'error' });
                    while (cur().kind !== 'RPAREN' && cur().kind !== 'EOF' && cur().kind !== 'COMMA' && cur().kind !== 'RBRACE') adv();
                }
            } else {
                while (cur().kind !== 'RPAREN' && cur().kind !== 'EOF') adv();
            }
            matchKind('RPAREN');
        } else if (VALID_COL_TYPE_SET.has(kind)) {
            diagnostics.push({ span: kindTok.span, message: `Missing '()' after 'col.${kind}'`, severity: 'error' });
        }

        // Parse chained modifiers: .notNull().unique().default(...).references(...)
        let lastEnd = kindTok.span.end;
        while (matchKind('DOT')) {
            const modTok = cur();
            if (modTok.kind !== 'IDENT') break;
            adv();
            lastEnd = modTok.span.end;
            const mod = modTok.text;
            col.modifiers.push({ name: mod, span: modTok.span });

            if (!VALID_MODIFIER_SET.has(mod)) {
                const hint = MODIFIER_TYPO_HINTS[mod];
                diagnostics.push({
                    span: modTok.span,
                    message: hint
                        ? `Unknown column modifier '.${mod}()'. Did you mean '.${hint}()'?`
                        : `Unknown column modifier '.${mod}()'.`,
                    severity: 'error',
                });
                if (cur().kind === 'LPAREN') skipBalanced('LPAREN', 'RPAREN');
                continue;
            }

            if (mod === 'primaryKey') col.isPrimaryKey = true;
            else if (mod === 'autoIncrement') col.isAutoIncrement = true;
            else if (mod === 'defaultRandom') col.isDefaultRandom = true;
            else if (mod === 'notNull') col.isNotNull = true;
            else if (mod === 'unique') col.isUnique = true;
            else if (mod === 'hidden') col.isHidden = true;
            else if (mod === 'softDelete') col.isSoftDelete = true;
            else if (mod === 'defaultNow') col.isDefaultNow = true;
            else if (mod === 'onUpdateNow') col.isOnUpdateNow = true;

            if (matchKind('LPAREN')) {
                if (mod === 'column') {
                    if (cur().kind === 'STRING') {
                        col.columnName = adv().text;
                    } else {
                        diagnostics.push({ span: cur().span, message: ".column() requires a SQL column name string (e.g. .column('full_name'))", severity: 'error' });
                    }
                } else if (mod === 'default') {
                    const vTok = cur();
                    if (vTok.kind === 'STRING') {
                        col.defaultInfo = { kind: 'string', value: adv().text, span: vTok.span };
                    } else if (vTok.kind === 'INT') {
                        col.defaultInfo = { kind: 'int', value: adv().text, span: vTok.span };
                    } else if (vTok.kind === 'FLOAT') {
                        col.defaultInfo = { kind: 'float', value: adv().text, span: vTok.span };
                    } else if (vTok.kind === 'IDENT' && (vTok.text === 'true' || vTok.text === 'false')) {
                        col.defaultInfo = { kind: 'bool', value: adv().text, span: vTok.span };
                    } else {
                        diagnostics.push({ span: vTok.span, message: '.default() expects a string, number, or boolean literal', severity: 'error' });
                        if (vTok.kind !== 'RPAREN') adv();
                    }
                } else if (mod === 'references') {
                    if (matchKind('LPAREN')) matchKind('RPAREN');
                    matchKind('ARROW');
                    if (cur().kind === 'IDENT') {
                        const targetTbl = adv();
                        let targetField = '';
                        let targetFieldSpan: TextSpan | undefined;
                        if (matchKind('DOT') && cur().kind === 'IDENT') {
                            const tf = adv();
                            targetField = tf.text;
                            targetFieldSpan = tf.span;
                        } else {
                            diagnostics.push({
                                span: targetTbl.span,
                                message: `.references(() => ${targetTbl.text}.<column>) must specify a target column (e.g. () => ${targetTbl.text}.id)`,
                                severity: 'error',
                            });
                        }
                        const fk: ParsedFk = {
                            targetTable: targetTbl.text,
                            targetTableSpan: targetTbl.span,
                            targetField,
                            targetFieldSpan,
                        };
                        if (matchKind('COMMA') && matchKind('LBRACE')) {
                            while (cur().kind !== 'RBRACE' && cur().kind !== 'EOF') {
                                if (cur().kind !== 'IDENT') {
                                    adv();
                                    continue;
                                }
                                const optKey = adv();
                                matchKind('COLON');
                                if (cur().kind === 'STRING') {
                                    const valTok = adv();
                                    if (optKey.text === 'onDelete') {
                                        fk.onDelete = valTok.text;
                                        fk.onDeleteSpan = valTok.span;
                                    } else if (optKey.text === 'onUpdate') {
                                        fk.onUpdate = valTok.text;
                                        fk.onUpdateSpan = valTok.span;
                                    } else {
                                        diagnostics.push({ span: optKey.span, message: `Unknown foreign key option '${optKey.text}'. Expected 'onDelete' or 'onUpdate'.`, severity: 'error' });
                                    }
                                    if ((optKey.text === 'onDelete' || optKey.text === 'onUpdate') && !VALID_FK_ACTIONS.has(valTok.text.trim().toUpperCase())) {
                                        diagnostics.push({
                                            span: valTok.span,
                                            message: `Unknown foreign key action '${valTok.text}'. Expected 'cascade', 'set null', 'restrict', or 'no action'.`,
                                            severity: 'error',
                                        });
                                    }
                                }
                                if (!matchKind('COMMA')) break;
                            }
                            matchKind('RBRACE');
                        }
                        col.fk = fk;
                    } else {
                        diagnostics.push({ span: cur().span, message: '.references() expects () => table.column', severity: 'error' });
                    }
                } else if (cur().kind !== 'RPAREN') {
                    diagnostics.push({ span: cur().span, message: `.${mod}() takes no arguments`, severity: 'error' });
                }
                while (cur().kind !== 'RPAREN' && cur().kind !== 'EOF' && cur().kind !== 'COMMA' && cur().kind !== 'RBRACE') {
                    adv();
                }
                if (cur().kind === 'RPAREN') {
                    lastEnd = cur().span.end;
                    adv();
                }
            } else {
                diagnostics.push({ span: modTok.span, message: `Missing '()' after '.${mod}'`, severity: 'error' });
            }
        }
        col.fullSpan = makeSpan(lineStarts, fieldTok.span.start, lastEnd);
        return col;
    };

    const parseRelationChain = (fieldTok: KToken): ParsedRelation | null => {
        if (!matchKind('DOT')) return null;
        const kindTok = cur();
        if (kindTok.kind !== 'IDENT') return null;
        adv();
        const kind = kindTok.text;
        if (!VALID_REL_SET.has(kind)) {
            diagnostics.push({
                span: kindTok.span,
                message: `Unknown relation kind 'rel.${kind}()'. Expected hasOne, hasMany, belongsTo, or manyToMany.`,
                severity: 'error',
            });
        }
        let targetTable = '';
        let targetTableSpan = kindTok.span;
        let targetField: string | undefined;
        let targetFieldSpan: TextSpan | undefined;
        let foreignKey: string | undefined;
        let foreignKeySpan: TextSpan | undefined;
        let through: string | undefined;
        let throughSpan: TextSpan | undefined;
        let lastEnd = kindTok.span.end;

        if (matchKind('LPAREN')) {
            if (matchKind('LPAREN')) matchKind('RPAREN');
            matchKind('ARROW');
            if (cur().kind === 'IDENT') {
                const tTok = adv();
                targetTable = tTok.text;
                targetTableSpan = tTok.span;
                lastEnd = tTok.span.end;
                if (matchKind('DOT') && cur().kind === 'IDENT') {
                    const tfTok = adv();
                    targetField = tfTok.text;
                    targetFieldSpan = tfTok.span;
                    lastEnd = tfTok.span.end;
                }
            }
            if (matchKind('COMMA') && matchKind('LBRACE')) {
                while (cur().kind !== 'RBRACE' && cur().kind !== 'EOF') {
                    if (cur().kind !== 'IDENT') {
                        adv();
                        continue;
                    }
                    const optKey = adv();
                    matchKind('COLON');
                    if (optKey.text === 'foreignKey') {
                        if (cur().kind === 'STRING') {
                            const fkTok = adv();
                            foreignKey = fkTok.text;
                            foreignKeySpan = fkTok.span;
                        } else if (cur().kind === 'IDENT') {
                            const id1 = adv();
                            if (matchKind('DOT') && cur().kind === 'IDENT') {
                                const id2 = adv();
                                foreignKey = id2.text;
                                foreignKeySpan = id2.span;
                            } else {
                                foreignKey = id1.text;
                                foreignKeySpan = id1.span;
                            }
                        }
                    } else if (optKey.text === 'through') {
                        if (cur().kind === 'STRING') {
                            const thrTok = adv();
                            through = thrTok.text;
                            throughSpan = thrTok.span;
                        }
                    } else {
                        diagnostics.push({
                            span: optKey.span,
                            message: `Unknown relation option '${optKey.text}'. Expected 'foreignKey' or 'through'.`,
                            severity: 'error',
                        });
                        if (cur().kind !== 'RBRACE' && cur().kind !== 'COMMA') adv();
                    }
                    if (!matchKind('COMMA')) break;
                }
                matchKind('RBRACE');
            }
            if (cur().kind === 'RPAREN') {
                lastEnd = cur().span.end;
                adv();
            }
        }

        return {
            fieldName: fieldTok.text,
            fieldSpan: fieldTok.span,
            fullSpan: makeSpan(lineStarts, fieldTok.span.start, lastEnd),
            kind,
            kindSpan: kindTok.span,
            targetTable,
            targetTableSpan,
            targetField,
            targetFieldSpan,
            foreignKey,
            foreignKeySpan,
            through,
            throughSpan,
        };
    };

    // Main top-level parse loop
    while (cur().kind !== 'EOF') {
        if (matchKind('SEMI')) continue;
        const tok = cur();

        if (tok.kind === 'IDENT' && (tok.text === 'source' || tok.text === 'datasource')) {
            const start = tok.span.start;
            if (schema.sourceDialect !== undefined) {
                diagnostics.push({ span: tok.span, message: 'Duplicate source(...) declaration', severity: 'error' });
            }
            adv();
            if (matchKind('LPAREN')) {
                if (cur().kind === 'STRING') {
                    const dTok = adv();
                    schema.sourceDialect = dTok.text;
                    schema.sourceSpan = dTok.span;
                } else {
                    diagnostics.push({ span: cur().span, message: "source() requires a dialect string ('sqlite', 'postgres', or 'mysql')", severity: 'error' });
                }
                matchKind('RPAREN');
            }
            matchKind('SEMI');
            if (!schema.sourceSpan) {
                schema.sourceSpan = makeSpan(lineStarts, start, cur().span.start);
            }
            continue;
        }

        // Optional `export const users = defineTable(...)`
        if (tok.kind === 'IDENT' && tok.text === 'export') adv();
        if (cur().kind === 'IDENT' && cur().text === 'const') {
            adv();
            if (cur().kind === 'IDENT') adv();
            matchKind('EQUALS');
        }

        if (cur().kind === 'IDENT' && cur().text === 'defineTable') {
            const defTok = adv();
            if (!matchKind('LPAREN')) continue;
            if (cur().kind !== 'STRING') {
                diagnostics.push({ span: cur().span, message: "defineTable() expects a table name string (e.g. defineTable('users', { ... }))", severity: 'error' });
                skipToTopLevelBoundary();
                continue;
            }
            const nameTok = adv();
            const tbl: ParsedTable = {
                name: nameTok.text,
                nameSpan: nameTok.span,
                dbName: nameTok.text,
                fullSpan: defTok.span,
                bodyStart: cur().span.start,
                bodyEnd: text.length,
                columns: [],
                relations: [],
                indexes: [],
                compositePkFields: [],
                checks: [],
                triggers: [],
            };
            matchKind('COMMA');

            if (cur().kind === 'LBRACE') {
                tbl.bodyStart = cur().span.start;
                adv();
                while (cur().kind !== 'RBRACE' && cur().kind !== 'EOF') {
                    if (cur().kind !== 'IDENT') {
                        adv();
                        continue;
                    }
                    const fieldTok = adv();
                    if (!matchKind('COLON')) {
                        // Incomplete line while typing — keep parsing remaining fields cleanly
                        if (cur().kind === 'COMMA') adv();
                        continue;
                    }
                    const rootTok = cur();
                    if (rootTok.kind === 'IDENT' && rootTok.text === 'col') {
                        adv();
                        const col = parseColumnChain(fieldTok);
                        if (col) tbl.columns.push(col);
                    } else if (rootTok.kind === 'IDENT' && rootTok.text === 'rel') {
                        adv();
                        const rel = parseRelationChain(fieldTok);
                        if (rel) tbl.relations.push(rel);
                    } else if (rootTok.kind === 'IDENT') {
                        // Only flag if followed by `.` or `(` (avoid noisy error while user is still typing `c` or `co`)
                        if (peek().kind === 'DOT' || peek().kind === 'LPAREN') {
                            diagnostics.push({
                                span: rootTok.span,
                                message: `Expected 'col.<type>()' or 'rel.<kind>()', found '${rootTok.text}'.`,
                                severity: 'error',
                            });
                        }
                        while (cur().kind !== 'COMMA' && cur().kind !== 'RBRACE' && cur().kind !== 'EOF') adv();
                    }
                    matchKind('COMMA');
                }
                if (cur().kind === 'RBRACE') {
                    tbl.bodyEnd = cur().span.end;
                    adv();
                }
            }

            // Optional table rules callback: `, (t) => [ ... ]` or `, (t) => ({ ... })`
            if (matchKind('COMMA') && cur().kind === 'LPAREN') {
                tbl.rulesStart = cur().span.start;
                adv();
                let paramName = 't';
                if (cur().kind === 'IDENT') {
                    paramName = adv().text;
                }
                tbl.rulesParamName = paramName;
                matchKind('RPAREN');
                matchKind('ARROW');
                const wrappedParen = matchKind('LPAREN');
                if (matchKind('LBRACKET')) {
                    while (cur().kind !== 'RBRACKET' && cur().kind !== 'EOF') {
                        parseTableRule(tbl, paramName);
                        if (!matchKind('COMMA')) break;
                    }
                    if (cur().kind === 'RBRACKET') {
                        tbl.rulesEnd = cur().span.end;
                        adv();
                    } else {
                        tbl.rulesEnd = text.length;
                    }
                } else if (matchKind('LBRACE')) {
                    while (cur().kind !== 'RBRACE' && cur().kind !== 'EOF') {
                        if (cur().kind === 'IDENT' && peek().kind === 'COLON') {
                            adv();
                            adv();
                        }
                        parseTableRule(tbl, paramName);
                        if (!matchKind('COMMA')) break;
                    }
                    if (cur().kind === 'RBRACE') {
                        tbl.rulesEnd = cur().span.end;
                        adv();
                    } else {
                        tbl.rulesEnd = text.length;
                    }
                }
                if (wrappedParen) matchKind('RPAREN');
            }

            let tblEnd = tbl.rulesEnd ?? tbl.bodyEnd;
            if (cur().kind === 'RPAREN') {
                tblEnd = cur().span.end;
                adv();
            }
            // Optional chained `.table('physical_name')`
            while (cur().kind === 'DOT') {
                adv();
                if (cur().kind !== 'IDENT') break;
                const mTok = adv();
                if (mTok.text === 'table') {
                    if (matchKind('LPAREN')) {
                        if (cur().kind === 'STRING') {
                            tbl.dbName = adv().text;
                        } else {
                            diagnostics.push({ span: cur().span, message: ".table() requires a physical SQL table name string", severity: 'error' });
                        }
                        if (cur().kind === 'RPAREN') {
                            tblEnd = cur().span.end;
                            adv();
                        }
                    }
                } else {
                    diagnostics.push({
                        span: mTok.span,
                        message: `Unknown table modifier '.${mTok.text}()' (supported: .table('sql_name'))`,
                        severity: 'error',
                    });
                    if (cur().kind === 'LPAREN') skipBalanced('LPAREN', 'RPAREN');
                }
            }
            matchKind('SEMI');
            tbl.fullSpan = makeSpan(lineStarts, defTok.span.start, tblEnd);
            schema.tables.push(tbl);
            continue;
        }

        // Unrecognized top-level token
        if (tok.kind === 'IDENT') {
            if (peek().kind === 'LPAREN' || peek().kind === 'DOT') {
                diagnostics.push({
                    span: tok.span,
                    message: `Unknown top-level directive '${tok.text}'. Expected 'source(...)' or 'defineTable(...)'.`,
                    severity: 'error',
                });
            }
        }
        skipToTopLevelBoundary();
    }

    runSemanticValidation(schema, lineStarts);
    return schema;
}

function fkTypesCompatible(a: string, b: string): boolean {
    if (a === b) return true;
    if ((a === 'int' || a === 'bigint') && (b === 'int' || b === 'bigint')) return true;
    if ((a === 'varchar' || a === 'text') && (b === 'varchar' || b === 'text')) return true;
    return false;
}

function enumConstKey(rawVal: string): string {
    let out = '';
    for (let i = 0; i < rawVal.length; i++) {
        const c = rawVal.charCodeAt(i);
        if ((c >= 65 && c <= 90) || (c >= 48 && c <= 57)) out += rawVal[i];
        else if (c >= 97 && c <= 122) out += String.fromCharCode(c - 32);
        else out += '_';
    }
    if (!out || (out.charCodeAt(0) >= 48 && out.charCodeAt(0) <= 57)) return `V_${out}`;
    return out;
}

function singularizePascal(name: string): string {
    const clean = name.endsWith('ies') && name.length > 3
        ? `${name.slice(0, -3)}y`
        : name.endsWith('s') && !name.endsWith('ss') && name.length > 1
            ? name.slice(0, -1)
            : name;
    return clean
        .split(/[_\-\s]+/)
        .filter(Boolean)
        .map((p) => p[0].toUpperCase() + p.slice(1))
        .join('');
}

function runSemanticValidation(schema: ParsedKestrelSchema, lineStarts: number[]): void {
    const diags = schema.diagnostics;

    if (!schema.sourceDialect) {
        if (schema.tables.length > 0) {
            diags.push({
                span: makeSpan(lineStarts, 0, Math.min(1, lineStarts[1] ?? 0)),
                message: "Missing source(...) directive. Add source('sqlite'), source('postgres'), or source('mysql') at the top.",
                severity: 'warning',
            });
        }
    } else if (!['sqlite', 'postgres', 'mysql'].includes(schema.sourceDialect.toLowerCase())) {
        diags.push({
            span: schema.sourceSpan ?? makeSpan(lineStarts, 0, 1),
            message: `Unsupported source dialect '${schema.sourceDialect}'. Expected 'sqlite', 'postgres', or 'mysql'.`,
            severity: 'error',
        });
    }

    const tableMap = new Map<string, ParsedTable>();
    const seenDbNames = new Set<string>();
    const seenModelNames = new Set<string>();

    // Pass 1: Local table, column, index, check, trigger checks (1:1 with validator.syn)
    for (const tbl of schema.tables) {
        if (!isValidIdent(tbl.name)) {
            diags.push({ span: tbl.nameSpan, message: `Invalid table identifier '${tbl.name}'`, severity: 'error' });
        }
        if (!isValidIdent(tbl.dbName)) {
            diags.push({ span: tbl.nameSpan, message: `Invalid physical SQL table name '${tbl.dbName}'`, severity: 'error' });
        }
        if (RESERVED_SYNTRA_KEYWORDS.has(tbl.name) || RESERVED_SYNTRA_KEYWORDS.has(toCamelCase(tbl.name))) {
            diags.push({ span: tbl.nameSpan, message: `Table name '${tbl.name}' is a reserved Syntra keyword`, severity: 'error' });
        }
        if (RESERVED_KESTREL_MEMBERS.has(toCamelCase(tbl.name))) {
            diags.push({ span: tbl.nameSpan, message: `Table name '${tbl.name}' collides with reserved Kestrel client method`, severity: 'error' });
        }
        if (tableMap.has(tbl.name)) {
            diags.push({ span: tbl.nameSpan, message: `Duplicate table definition '${tbl.name}'`, severity: 'error' });
        } else {
            tableMap.set(tbl.name, tbl);
        }
        if (seenDbNames.has(tbl.dbName)) {
            diags.push({ span: tbl.nameSpan, message: `Duplicate physical SQL table name '${tbl.dbName}'`, severity: 'error' });
        }
        seenDbNames.add(tbl.dbName);
        const modelName = singularizePascal(tbl.name);
        if (seenModelNames.has(modelName)) {
            diags.push({ span: tbl.nameSpan, message: `Table '${tbl.name}' produces duplicate generated model class name '${modelName}'`, severity: 'error' });
        }
        seenModelNames.add(modelName);

        if (tbl.columns.length === 0) {
            diags.push({ span: tbl.nameSpan, message: `Table '${tbl.name}' must define at least one column`, severity: 'error' });
        }

        const seenFields = new Set<string>();
        const seenSqlCols = new Set<string>();
        let pkCount = 0;
        let softDelCount = 0;

        for (const col of tbl.columns) {
            if (!isValidIdent(col.fieldName)) {
                diags.push({ span: col.fieldSpan, message: `Invalid field identifier '${col.fieldName}'`, severity: 'error' });
            }
            if (!isValidIdent(col.columnName)) {
                diags.push({ span: col.fieldSpan, message: `Invalid SQL column name '${col.columnName}'`, severity: 'error' });
            }
            if (RESERVED_SYNTRA_KEYWORDS.has(col.fieldName)) {
                diags.push({ span: col.fieldSpan, message: `Field name '${col.fieldName}' is a reserved Syntra keyword`, severity: 'error' });
            }
            if (seenFields.has(col.fieldName)) {
                diags.push({ span: col.fieldSpan, message: `Duplicate field '${col.fieldName}' in table '${tbl.name}'`, severity: 'error' });
            }
            if (seenSqlCols.has(col.columnName)) {
                diags.push({ span: col.fieldSpan, message: `Duplicate SQL column name '${col.columnName}' in table '${tbl.name}'`, severity: 'error' });
            }
            seenFields.add(col.fieldName);
            seenSqlCols.add(col.columnName);

            if (col.kind === 'varchar' && col.length !== undefined && col.length <= 0) {
                diags.push({ span: col.kindSpan, message: `varchar length must be > 0 on '${tbl.name}.${col.fieldName}'`, severity: 'error' });
            }
            if (col.kind === 'enum') {
                if (col.enumValues.length === 0) {
                    diags.push({ span: col.kindSpan, message: `enum column '${tbl.name}.${col.fieldName}' must declare at least one value`, severity: 'error' });
                } else {
                    const seenEv = new Set<string>();
                    const seenConsts = new Set<string>();
                    for (const ev of col.enumValues) {
                        if (ev === '') {
                            diags.push({ span: col.kindSpan, message: `enum value cannot be empty on '${tbl.name}.${col.fieldName}'`, severity: 'error' });
                        } else if (seenEv.has(ev)) {
                            diags.push({ span: col.kindSpan, message: `Duplicate enum value '${ev}' on '${tbl.name}.${col.fieldName}'`, severity: 'error' });
                        } else {
                            const ck = enumConstKey(ev);
                            if (seenConsts.has(ck)) {
                                diags.push({ span: col.kindSpan, message: `Enum value '${ev}' collides with generated constant '${ck}' on '${tbl.name}.${col.fieldName}'`, severity: 'error' });
                            }
                            seenEv.add(ev);
                            seenConsts.add(ck);
                        }
                    }
                }
            }
            if (col.isAutoIncrement && col.kind !== 'int' && col.kind !== 'bigint') {
                const modSpan = col.modifiers.find((m) => m.name === 'autoIncrement')?.span ?? col.kindSpan;
                diags.push({ span: modSpan, message: `.autoIncrement() is only valid on col.int() or col.bigint()`, severity: 'error' });
            }
            if (col.isDefaultRandom && col.kind !== 'uuid') {
                const modSpan = col.modifiers.find((m) => m.name === 'defaultRandom')?.span ?? col.kindSpan;
                diags.push({ span: modSpan, message: `.defaultRandom() is only valid on col.uuid()`, severity: 'error' });
            }
            if (col.isDefaultNow && col.kind !== 'timestamp') {
                const modSpan = col.modifiers.find((m) => m.name === 'defaultNow')?.span ?? col.kindSpan;
                diags.push({ span: modSpan, message: `.defaultNow() is only valid on col.timestamp()`, severity: 'error' });
            }
            if (col.isOnUpdateNow && col.kind !== 'timestamp') {
                const modSpan = col.modifiers.find((m) => m.name === 'onUpdateNow')?.span ?? col.kindSpan;
                diags.push({ span: modSpan, message: `.onUpdateNow() is only valid on col.timestamp()`, severity: 'error' });
            }
            if (col.isSoftDelete) {
                softDelCount++;
                const modSpan = col.modifiers.find((m) => m.name === 'softDelete')?.span ?? col.fieldSpan;
                if (col.kind !== 'timestamp') {
                    diags.push({ span: modSpan, message: `.softDelete() should be used on col.timestamp()`, severity: 'warning' });
                }
                if (col.isNotNull || col.isPrimaryKey) {
                    diags.push({ span: modSpan, message: `.softDelete() column '${tbl.name}.${col.fieldName}' must be nullable`, severity: 'error' });
                }
                if (softDelCount > 1) {
                    diags.push({ span: modSpan, message: `Table '${tbl.name}' cannot define more than one .softDelete() column`, severity: 'error' });
                }
            }
            if (col.isPrimaryKey) pkCount++;

            if (col.defaultInfo && VALID_COL_TYPE_SET.has(col.kind)) {
                const d = col.defaultInfo;
                if ((col.kind === 'int' || col.kind === 'bigint') && d.kind !== 'int') {
                    diags.push({ span: d.span, message: `Default value on '${col.kind}' column '${col.fieldName}' must be an integer`, severity: 'error' });
                } else if (col.kind === 'float' && d.kind !== 'float' && d.kind !== 'int') {
                    diags.push({ span: d.span, message: `Default value on 'float' column '${col.fieldName}' must be numeric`, severity: 'error' });
                } else if (col.kind === 'boolean' && d.kind !== 'bool') {
                    diags.push({ span: d.span, message: `Default value on 'boolean' column '${col.fieldName}' must be true or false`, severity: 'error' });
                } else if (col.kind === 'enum') {
                    if (d.kind !== 'string') {
                        diags.push({ span: d.span, message: `Default value on enum column '${col.fieldName}' must be a string`, severity: 'error' });
                    } else if (col.enumValues.length > 0 && !col.enumValues.includes(d.value)) {
                        diags.push({
                            span: d.span,
                            message: `Default value '${d.value}' is not a member of enum [${col.enumValues.map((v) => `'${v}'`).join(', ')}]`,
                            severity: 'error',
                        });
                    }
                } else if (['varchar', 'text', 'uuid', 'timestamp', 'json'].includes(col.kind) && d.kind !== 'string') {
                    diags.push({ span: d.span, message: `Default value on '${col.kind}' column '${col.fieldName}' must be a string`, severity: 'error' });
                }
            }
        }

        if (tbl.compositePkFields.length > 0) {
            if (pkCount > 0) {
                diags.push({ span: tbl.nameSpan, message: `Table '${tbl.name}' cannot mix column .primaryKey() and t.primaryKey(...)`, severity: 'error' });
            }
            for (const pkf of tbl.compositePkFields) {
                if (!tbl.columns.some((c) => c.fieldName === pkf.field || c.columnName === pkf.field)) {
                    diags.push({ span: pkf.span, message: `Composite primaryKey references unknown column '${pkf.field}' on table '${tbl.name}'`, severity: 'error' });
                }
            }
        } else if (tbl.columns.length > 0 && pkCount === 0) {
            diags.push({ span: tbl.nameSpan, message: `Table '${tbl.name}' must define a primary key via .primaryKey() or t.primaryKey(...)`, severity: 'error' });
        } else if (pkCount > 1) {
            diags.push({ span: tbl.nameSpan, message: `Table '${tbl.name}' has multiple .primaryKey() columns; use t.primaryKey(t.a, t.b) for a composite key`, severity: 'error' });
        }

        for (const rel of tbl.relations) {
            if (RESERVED_SYNTRA_KEYWORDS.has(rel.fieldName)) {
                diags.push({ span: rel.fieldSpan, message: `Relation name '${rel.fieldName}' is a reserved Syntra keyword`, severity: 'error' });
            }
            if (seenFields.has(rel.fieldName)) {
                diags.push({ span: rel.fieldSpan, message: `Relation '${rel.fieldName}' collides with an existing field in table '${tbl.name}'`, severity: 'error' });
            }
            seenFields.add(rel.fieldName);
        }

        for (const idx of tbl.indexes) {
            if (!isValidIdent(idx.name)) {
                diags.push({ span: idx.span, message: `Invalid index identifier '${idx.name}'`, severity: 'error' });
            }
            if (idx.columns.length === 0) {
                diags.push({ span: idx.span, message: `Index '${idx.name}' must reference at least one column via .on(...)`, severity: 'error' });
            }
            for (const ic of idx.columns) {
                if (!tbl.columns.some((c) => c.fieldName === ic.field || c.columnName === ic.field)) {
                    diags.push({ span: ic.span, message: `Index '${idx.name}' references unknown column '${ic.field}' on table '${tbl.name}'`, severity: 'error' });
                }
            }
        }

        for (const chk of tbl.checks) {
            if (!isValidIdent(chk.name)) {
                diags.push({ span: chk.span, message: `Invalid check constraint identifier '${chk.name}'`, severity: 'error' });
            }
            if (!chk.sql.trim()) {
                diags.push({ span: chk.span, message: `Check constraint '${chk.name}' cannot have an empty SQL expression`, severity: 'error' });
            }
        }

        for (const trg of tbl.triggers) {
            if (!isValidIdent(trg.name)) {
                diags.push({ span: trg.span, message: `Invalid trigger identifier '${trg.name}'`, severity: 'error' });
            }
            if (!trg.sql.trim()) {
                diags.push({ span: trg.span, message: `Trigger '${trg.name}' cannot have an empty SQL body`, severity: 'error' });
            }
        }
    }

    // Pass 2: Cross-table foreign keys & relations
    for (const tbl of schema.tables) {
        for (const col of tbl.columns) {
            if (!col.fk) continue;
            const targetTbl = tableMap.get(col.fk.targetTable);
            if (!targetTbl) {
                diags.push({
                    span: col.fk.targetTableSpan,
                    message: `Foreign key on '${tbl.name}.${col.fieldName}' references unknown table '${col.fk.targetTable}'`,
                    severity: 'error',
                });
                continue;
            }
            if (col.fk.targetField) {
                const targetCol = targetTbl.columns.find((c) => c.fieldName === col.fk!.targetField || c.columnName === col.fk!.targetField);
                if (!targetCol) {
                    diags.push({
                        span: col.fk.targetFieldSpan ?? col.fk.targetTableSpan,
                        message: `Foreign key references unknown column '${targetTbl.name}.${col.fk.targetField}'`,
                        severity: 'error',
                    });
                } else if (VALID_COL_TYPE_SET.has(col.kind) && VALID_COL_TYPE_SET.has(targetCol.kind) && !fkTypesCompatible(col.kind, targetCol.kind)) {
                    diags.push({
                        span: col.fk.targetFieldSpan ?? col.fk.targetTableSpan,
                        message: `Foreign key type mismatch: '${tbl.name}.${col.fieldName}' (${col.kind}) cannot reference '${targetTbl.name}.${targetCol.fieldName}' (${targetCol.kind})`,
                        severity: 'error',
                    });
                }
            }
        }

        for (const rel of tbl.relations) {
            if (!rel.targetTable) continue;
            const targetTbl = tableMap.get(rel.targetTable);
            if (!targetTbl) {
                diags.push({
                    span: rel.targetTableSpan,
                    message: `Relation '${tbl.name}.${rel.fieldName}' references unknown table '${rel.targetTable}'`,
                    severity: 'error',
                });
                continue;
            }

            if (rel.kind === 'belongsTo') {
                if (rel.foreignKey) {
                    const fkCol = tbl.columns.find((c) => c.fieldName === rel.foreignKey);
                    if (!fkCol) {
                        diags.push({
                            span: rel.foreignKeySpan ?? rel.fieldSpan,
                            message: `Relation '${tbl.name}.${rel.fieldName}' specifies unknown foreignKey '${rel.foreignKey}'`,
                            severity: 'error',
                        });
                    } else if (!fkCol.fk || fkCol.fk.targetTable !== targetTbl.name) {
                        diags.push({
                            span: rel.foreignKeySpan ?? rel.fieldSpan,
                            message: `Foreign key '${tbl.name}.${rel.foreignKey}' does not reference table '${targetTbl.name}'`,
                            severity: 'error',
                        });
                    }
                } else {
                    const matchingFks = tbl.columns.filter((c) => c.fk && c.fk.targetTable === targetTbl.name);
                    if (matchingFks.length === 0) {
                        diags.push({
                            span: rel.targetTableSpan,
                            message: `Relation '${tbl.name}.${rel.fieldName}' (belongsTo '${targetTbl.name}') found no matching .references(() => ${targetTbl.name}.id) column on '${tbl.name}'`,
                            severity: 'error',
                        });
                    } else if (matchingFks.length > 1) {
                        diags.push({
                            span: rel.targetTableSpan,
                            message: `Ambiguous belongsTo '${tbl.name}.${rel.fieldName}': multiple foreign keys reference '${targetTbl.name}' (${matchingFks.map((c) => c.fieldName).join(', ')}); pass { foreignKey: '<field>' }`,
                            severity: 'error',
                        });
                    }
                }
            } else if (rel.kind === 'hasOne' || rel.kind === 'hasMany') {
                let tf = rel.targetField || rel.foreignKey;
                if (!tf) {
                    const backFks = targetTbl.columns.filter((c) => c.fk && c.fk.targetTable === tbl.name);
                    if (backFks.length === 1) {
                        tf = backFks[0].fieldName;
                    } else {
                        diags.push({
                            span: rel.targetTableSpan,
                            message: `Relation '${tbl.name}.${rel.fieldName}' must specify target foreign key field (e.g. () => ${targetTbl.name}.<fkField>)`,
                            severity: 'error',
                        });
                        continue;
                    }
                }
                const targetFk = targetTbl.columns.find((c) => c.fieldName === tf);
                if (!targetFk) {
                    diags.push({
                        span: rel.targetFieldSpan ?? rel.targetTableSpan,
                        message: `Relation '${tbl.name}.${rel.fieldName}' references unknown field '${targetTbl.name}.${tf}'`,
                        severity: 'error',
                    });
                } else if (!targetFk.fk || targetFk.fk.targetTable !== tbl.name) {
                    diags.push({
                        span: rel.targetFieldSpan ?? rel.targetTableSpan,
                        message: `Field '${targetTbl.name}.${tf}' does not have .references(() => ${tbl.name}...)`,
                        severity: 'error',
                    });
                }
            } else if (rel.kind === 'manyToMany') {
                if (!rel.through) {
                    diags.push({
                        span: rel.kindSpan,
                        message: `manyToMany relation '${tbl.name}.${rel.fieldName}' requires { through: '<join_table>' }`,
                        severity: 'error',
                    });
                } else {
                    if (!isValidIdent(rel.through)) {
                        diags.push({ span: rel.throughSpan ?? rel.kindSpan, message: `Invalid through join table identifier '${rel.through}'`, severity: 'error' });
                    }
                    const selfPks = tbl.compositePkFields.length > 0 ? tbl.compositePkFields.length : tbl.columns.filter((c) => c.isPrimaryKey).length;
                    const targetPks = targetTbl.compositePkFields.length > 0 ? targetTbl.compositePkFields.length : targetTbl.columns.filter((c) => c.isPrimaryKey).length;
                    if (selfPks !== 1 || targetPks !== 1) {
                        diags.push({
                            span: rel.kindSpan,
                            message: `manyToMany requires single-column primary keys on both '${tbl.name}' and '${targetTbl.name}'`,
                            severity: 'error',
                        });
                    }
                }
            }
        }
    }
}

// ── Context Helpers for Completion, Hover, Definition, Signature Help ──

function findEnclosingTable(schema: ParsedKestrelSchema, offset: number): ParsedTable | undefined {
    return schema.tables.find((t) => offset >= t.fullSpan.start && offset <= t.fullSpan.end);
}

function makeMethodItem(spec: DslMethodSpec, kind: vscode.CompletionItemKind, sortPrefix = '0_'): vscode.CompletionItem {
    const item = new vscode.CompletionItem(spec.name, kind);
    item.detail = `${spec.signature} — ${spec.detail}`;
    item.documentation = new vscode.MarkdownString(`\`\`\`kestrel\n${spec.signature}\n\`\`\`\n\n${spec.doc}`);
    item.insertText = new vscode.SnippetString(spec.snippet);
    item.sortText = `${sortPrefix}${spec.name}`;
    return item;
}

function formatColumnSummary(tblName: string, col: ParsedColumn): string {
    const parts = [`col.${col.kind}(${col.kind === 'varchar' && col.length ? col.length : col.kind === 'enum' ? `[${col.enumValues.map((v) => `'${v}'`).join(', ')}]` : ''})`];
    for (const m of col.modifiers) {
        parts.push(`.${m.name}(...)`);
    }
    const flags: string[] = [];
    if (col.isPrimaryKey) flags.push('PK');
    if (col.isNotNull) flags.push('NOT NULL');
    if (col.isUnique) flags.push('UNIQUE');
    if (col.isHidden) flags.push('HIDDEN');
    if (col.fk) flags.push(`FK -> ${col.fk.targetTable}.${col.fk.targetField}`);
    return `**\`${tblName}.${col.fieldName}\`** (${col.kind}${flags.length ? ` · ${flags.join(', ')}` : ''})\n\nSQL column: \`${col.columnName}\`\n\n\`\`\`kestrel\n${col.fieldName}: ${parts.join('')}\n\`\`\``;
}

function formatTableSummary(tbl: ParsedTable): string {
    const colLines = tbl.columns.map((c) => `- \`${c.fieldName}\`: \`${c.kind}\`${c.isPrimaryKey ? ' (PK)' : ''}${c.isNotNull ? ' NOT NULL' : ''}${c.fk ? ` → \`${c.fk.targetTable}.${c.fk.targetField}\`` : ''}`);
    const relLines = tbl.relations.map((r) => `- \`${r.fieldName}\`: \`rel.${r.kind}(${r.targetTable}${r.targetField ? `.${r.targetField}` : ''})\``);
    return `**Table \`${tbl.name}\`** (SQL: \`${tbl.dbName}\`)\n\n${colLines.join('\n')}${relLines.length ? `\n\n**Relations**\n${relLines.join('\n')}` : ''}`;
}

/**
 * Extracts the current expression/property prefix up to `offset`, spanning across newlines
 * when a fluent chain (`col.uuid()\n  .notNull()\n  .`) or callback is formatted multi-line.
 */
function extractExprPrefix(text: string, offset: number): string {
    let paren = 0;
    let brace = 0;
    let bracket = 0;
    let inStr: string | null = null;
    let start = Math.max(0, offset - 1024);
    for (let i = offset - 1; i >= start; i--) {
        const ch = text[i];
        if (inStr) {
            if (ch === inStr && text[i - 1] !== '\\') inStr = null;
            continue;
        }
        if (ch === "'" || ch === '"') {
            inStr = ch;
            continue;
        }
        if (ch === ')') paren++;
        else if (ch === '}') brace++;
        else if (ch === ']') bracket++;
        else if (ch === '(') {
            if (paren > 0) paren--;
        } else if (ch === '{') {
            if (brace > 0) brace--;
            else {
                start = i + 1;
                break;
            }
        } else if (ch === '[') {
            if (bracket > 0) bracket--;
            else {
                start = i + 1;
                break;
            }
        } else if ((ch === ',' || ch === ';') && paren === 0 && brace === 0 && bracket === 0) {
            start = i + 1;
            break;
        }
    }
    return text.slice(start, offset).replace(/\s+/g, ' ');
}

/**
 * Pure completion computation so unit tests and VS Code both exercise the exact same logic.
 */
export function computeKestrelCompletions(text: string, line: number, character: number): vscode.CompletionItem[] {
    const schema = parseKestrelDocument(text);
    const lineStarts = computeLineStarts(text);
    const offset = (lineStarts[line] ?? text.length) + character;
    const lineStart = lineStarts[line] ?? 0;
    const linePrefix = text.slice(lineStart, offset);
    const exprPrefix = extractExprPrefix(text, offset);
    const enclosing = findEnclosingTable(schema, offset);

    // 1. Inside source('...') dialect string
    if (/\b(?:source|datasource)\s*\(\s*['"][^'"]*$/.test(exprPrefix)) {
        return KESTREL_DIALECTS.map((d) => {
            const item = new vscode.CompletionItem(d.name, vscode.CompletionItemKind.EnumMember);
            item.detail = d.detail;
            item.documentation = new vscode.MarkdownString(d.doc);
            return item;
        });
    }

    // 2. Inside { onDelete: '...' } or { onUpdate: '...' }
    if (/\b(?:onDelete|onUpdate)\s*:\s*['"][^'"]*$/.test(exprPrefix)) {
        return KESTREL_FK_ACTIONS.map((a) => {
            const item = new vscode.CompletionItem(a.name, vscode.CompletionItemKind.EnumMember);
            item.detail = a.detail;
            item.documentation = new vscode.MarkdownString(a.doc);
            return item;
        });
    }

    // 3. Inside { foreignKey: '...' } on a relation -> suggest FK columns of enclosing table
    if (/\bforeignKey\s*:\s*['"][^'"]*$/.test(exprPrefix) && enclosing) {
        const targetMatch = exprPrefix.match(/\(\s*\)\s*=>\s*([A-Za-z_][A-Za-z0-9_]*)/);
        const targetTblName = targetMatch?.[1];
        return enclosing.columns.map((c) => {
            const matchesTarget = Boolean(targetTblName && c.fk?.targetTable === targetTblName);
            const item = new vscode.CompletionItem(c.fieldName, vscode.CompletionItemKind.Field);
            item.detail = `${c.kind}${c.fk ? ` -> ${c.fk.targetTable}.${c.fk.targetField}` : ''}`;
            item.documentation = new vscode.MarkdownString(formatColumnSummary(enclosing.name, c));
            item.sortText = `${matchesTarget ? '0_' : c.fk ? '1_' : '2_'}${c.fieldName}`;
            return item;
        });
    }

    // 4. Inside col.enum([...]).default('...') -> suggest exact enum member values!
    const enumDefaultMatch = exprPrefix.match(/\bcol\.enum\(\s*\[([^\]]*)\]\s*\).*\.default\(\s*['"][^'"]*$/);
    if (enumDefaultMatch) {
        const vals: string[] = [];
        const re = /['"]([^'"]+)['"]/g;
        let m: RegExpExecArray | null;
        while ((m = re.exec(enumDefaultMatch[1])) !== null) vals.push(m[1]);
        return vals.map((v) => {
            const item = new vscode.CompletionItem(v, vscode.CompletionItemKind.EnumMember);
            item.detail = 'Enum member';
            return item;
        });
    }

    // 5. Inside col.boolean()...default( -> true / false
    if (/\bcol\.boolean\([^)]*\).*\.default\(\s*[A-Za-z_]*$/.test(exprPrefix)) {
        return ['true', 'false'].map((b) => new vscode.CompletionItem(b, vscode.CompletionItemKind.Constant));
    }

    // 6. Inside arrow target: `() => <tableName>.` -> suggest columns of `<tableName>` (type-aware for FK!)
    const arrowColMatch = exprPrefix.match(/\(\s*\)\s*=>\s*([A-Za-z_][A-Za-z0-9_]*)\.([A-Za-z0-9_]*)$/);
    if (arrowColMatch) {
        const targetTbl = schema.tables.find((t) => t.name === arrowColMatch[1]);
        if (targetTbl) {
            const isRel = /\brel\.(?:hasOne|hasMany)\s*\(/.test(exprPrefix);
            const curColKindMatch = exprPrefix.match(/\bcol\.([A-Za-z_][A-Za-z0-9_]*)\s*\(/);
            const curColKind = curColKindMatch?.[1];
            return targetTbl.columns.map((c) => {
                const fkCompat = !isRel && curColKind ? fkTypesCompatible(curColKind, c.kind) : true;
                const item = new vscode.CompletionItem(c.fieldName, vscode.CompletionItemKind.Field);
                item.detail = fkCompat
                    ? `${c.kind}${c.isPrimaryKey ? ' (PK)' : ''}${c.fk ? ` -> ${c.fk.targetTable}.${c.fk.targetField}` : ''}`
                    : `${c.kind} — incompatible with col.${curColKind}()`;
                item.documentation = new vscode.MarkdownString(formatColumnSummary(targetTbl.name, c));
                const priority = isRel
                    ? (enclosing && c.fk?.targetTable === enclosing.name ? '0_' : '1_')
                    : (!fkCompat ? '9_' : (c.isPrimaryKey || c.isUnique ? '0_' : '1_'));
                item.sortText = `${priority}${c.fieldName}`;
                return item;
            });
        }
    }

    // 7. Right after `() => ` -> suggest all tables defined in schema
    if (/\(\s*\)\s*=>\s*[A-Za-z0-9_]*$/.test(exprPrefix)) {
        return schema.tables.map((t) => {
            const item = new vscode.CompletionItem(t.name, vscode.CompletionItemKind.Class);
            item.detail = `Table '${t.name}' (${t.columns.length} columns)`;
            item.documentation = new vscode.MarkdownString(formatTableSummary(t));
            item.sortText = `${enclosing && t.name === enclosing.name ? '1_' : '0_'}${t.name}`;
            return item;
        });
    }

    // 7b. Right inside `references(` or `rel.<kind>(` before typing `() => ` -> offer ready-to-insert `() => table[.pk]`!
    const callStartMatch = exprPrefix.match(/\b(references|rel\.(?:hasOne|hasMany|belongsTo|manyToMany))\s*\(\s*$/);
    if (callStartMatch) {
        const callKind = callStartMatch[1];
        const curColKind = exprPrefix.match(/\bcol\.([A-Za-z_][A-Za-z0-9_]*)\s*\(/)?.[1];
        return schema.tables.map((t) => {
            const pk = t.columns.find((c) => c.isPrimaryKey) ?? t.columns[0];
            if (callKind === 'references') {
                const label = pk ? `() => ${t.name}.${pk.fieldName}` : `() => ${t.name}.id`;
                const compat = !curColKind || !pk || fkTypesCompatible(curColKind, pk.kind);
                const item = new vscode.CompletionItem(label, vscode.CompletionItemKind.Reference);
                item.detail = compat ? `FK to ${t.name} (${pk?.kind ?? 'id'})` : `FK to ${t.name} (${pk?.kind}) — incompatible with col.${curColKind}()`;
                item.documentation = new vscode.MarkdownString(formatTableSummary(t));
                item.sortText = `${compat ? '0_' : '9_'}${t.name}`;
                return item;
            }
            if (callKind === 'rel.hasOne' || callKind === 'rel.hasMany') {
                const backFk = enclosing ? t.columns.find((c) => c.fk?.targetTable === enclosing.name) : undefined;
                const label = backFk ? `() => ${t.name}.${backFk.fieldName}` : `() => ${t.name}`;
                const item = new vscode.CompletionItem(label, vscode.CompletionItemKind.Reference);
                item.detail = backFk ? `Matched FK ${t.name}.${backFk.fieldName}` : `Target table '${t.name}'`;
                item.documentation = new vscode.MarkdownString(formatTableSummary(t));
                item.sortText = `${backFk ? '0_' : '1_'}${t.name}`;
                return item;
            }
            const label = `() => ${t.name}`;
            const item = new vscode.CompletionItem(label, vscode.CompletionItemKind.Reference);
            item.detail = `Target table '${t.name}'`;
            item.documentation = new vscode.MarkdownString(formatTableSummary(t));
            item.sortText = `${enclosing && t.name === enclosing.name ? '1_' : '0_'}${t.name}`;
            return item;
        });
    }

    // 8. Inside options object `{ ... }` of `.references(...)` or `rel.*(...)`
    if (/\b(?:references|rel\.(?:belongsTo|manyToMany|hasOne|hasMany))\([^)]*,\s*\{[^}]*[A-Za-z0-9_]*$/.test(exprPrefix)) {
        if (/\breferences\s*\(/.test(exprPrefix)) {
            return [
                makeMethodItem(
                    { name: 'onDelete', signature: "onDelete: 'cascade' | 'restrict' | 'set null' | 'no action'", snippet: "onDelete: '${1|cascade,restrict,set null,no action|}'", detail: 'ON DELETE action', doc: 'Referential action when the referenced parent row is deleted.' },
                    vscode.CompletionItemKind.Property
                ),
                makeMethodItem(
                    { name: 'onUpdate', signature: "onUpdate: 'cascade' | 'restrict' | 'set null' | 'no action'", snippet: "onUpdate: '${1|cascade,restrict,set null,no action|}'", detail: 'ON UPDATE action', doc: 'Referential action when the referenced parent key is updated.' },
                    vscode.CompletionItemKind.Property
                ),
            ];
        }
        if (/\brel\.manyToMany\s*\(/.test(exprPrefix)) {
            return [
                makeMethodItem(
                    { name: 'through', signature: "through: 'join_table_name'", snippet: "through: '${1:join_table}'", detail: 'Join table name', doc: 'Name of the explicit or auto-synthesized join table.' },
                    vscode.CompletionItemKind.Property
                ),
            ];
        }
        return [
            makeMethodItem(
                { name: 'foreignKey', signature: "foreignKey: 'fieldName'", snippet: "foreignKey: '${1:fkField}'", detail: 'Disambiguate foreign key', doc: 'Specifies which foreign key column backs this relation.' },
                vscode.CompletionItemKind.Property
            ),
        ];
    }

    // 9. Table rules callback `(t) => [ ... ]`
    const inRules = Boolean(
        enclosing &&
        enclosing.rulesStart !== undefined &&
        enclosing.rulesEnd !== undefined &&
        offset >= enclosing.rulesStart &&
        offset <= enclosing.rulesEnd
    );
    const paramName = enclosing?.rulesParamName || 't';
    const enclosingCall = findEnclosingCall(text, offset);

    if (inRules && enclosing) {
        // 9a. After `t.trigger('...').` (single or multi-line) -> trigger timing methods
        if (new RegExp(`\\b${paramName}\\.trigger\\([^)]*\\)\\s*\\.[A-Za-z0-9_]*$`).test(exprPrefix)) {
            return KESTREL_TRIGGER_EVENTS.map((ev) => makeMethodItem(ev, vscode.CompletionItemKind.Method));
        }
        // 9b. After `t.index('...').` or `t.unique('...').` -> `.on(...)`
        if (new RegExp(`\\b${paramName}\\.(?:index|unique)\\([^)]*\\)\\s*\\.[A-Za-z0-9_]*$`).test(exprPrefix)) {
            return [
                makeMethodItem(
                    { name: 'on', signature: '.on(...columns)', snippet: `on(${paramName}.\${1})`, detail: 'Index columns', doc: 'Specifies the ordered list of columns for this index (supports `.asc()` / `.desc()`).' },
                    vscode.CompletionItemKind.Method
                ),
            ];
        }
        // 9c. After `t.<colField>.` inside `.on(...)` -> `.asc()` / `.desc()`
        if (new RegExp(`\\b${paramName}\\.[A-Za-z_][A-Za-z0-9_]*\\.[A-Za-z0-9_]*$`).test(linePrefix)) {
            return [
                makeMethodItem({ name: 'asc', signature: '.asc()', snippet: 'asc()', detail: 'Ascending order', doc: 'Index column in ascending (`ASC`) sort order.' }, vscode.CompletionItemKind.Method),
                makeMethodItem({ name: 'desc', signature: '.desc()', snippet: 'desc()', detail: 'Descending order', doc: 'Index column in descending (`DESC`) sort order.' }, vscode.CompletionItemKind.Method),
            ];
        }
        // 9d. Inside `.on(...)` or `primaryKey(...)` (balanced parens — handles `t.createdAt.desc(), t.`)
        if (enclosingCall && (enclosingCall.callee === 'on' || enclosingCall.callee === 'primaryKey')) {
            if (new RegExp(`\\b${paramName}\\.[A-Za-z0-9_]*$`).test(linePrefix)) {
                return enclosing.columns.map((c) => {
                    const item = new vscode.CompletionItem(c.fieldName, vscode.CompletionItemKind.Field);
                    item.detail = `${c.kind} (column: ${c.columnName})`;
                    item.documentation = new vscode.MarkdownString(formatColumnSummary(enclosing.name, c));
                    return item;
                });
            }
            return enclosing.columns.map((c) => {
                const item = new vscode.CompletionItem(`${paramName}.${c.fieldName}`, vscode.CompletionItemKind.Field);
                item.detail = `${c.kind} (column: ${c.columnName})`;
                item.documentation = new vscode.MarkdownString(formatColumnSummary(enclosing.name, c));
                return item;
            });
        }
        // 9e. After `t.` at rule position -> table rules (`index`, `unique`, `primaryKey`, `check`, `trigger`) + own columns
        if (new RegExp(`\\b${paramName}\\.[A-Za-z0-9_]*$`).test(linePrefix)) {
            const ruleItems = KESTREL_TABLE_RULES.map((r) => makeMethodItem(r, vscode.CompletionItemKind.Method, '0_'));
            const colItems = enclosing.columns.map((c) => {
                const item = new vscode.CompletionItem(c.fieldName, vscode.CompletionItemKind.Field);
                item.detail = `${c.kind} (column: ${c.columnName})`;
                item.documentation = new vscode.MarkdownString(formatColumnSummary(enclosing.name, c));
                item.sortText = `1_${c.fieldName}`;
                return item;
            });
            return [...ruleItems, ...colItems];
        }
        // 9f. Bare identifier inside rules array -> suggest `t`
        const tItem = new vscode.CompletionItem(paramName, vscode.CompletionItemKind.Variable);
        tItem.detail = `Table rules builder for '${enclosing.name}'`;
        tItem.documentation = new vscode.MarkdownString(`Use \`${paramName}.index(...)\`, \`${paramName}.unique(...)\`, \`${paramName}.primaryKey(...)\`, \`${paramName}.check(...)\`, or \`${paramName}.trigger(...)\`.`);
        return [tItem];
    }

    // 10. Chained column modifiers (single-line AND multi-line): `col.<type>(...)... .`
    const colChainMatch = exprPrefix.match(/\bcol\.([A-Za-z_][A-Za-z0-9_]*)\s*\([^;]*\)\s*(?:\.\s*[A-Za-z_][A-Za-z0-9_]*\([^;]*\))*\s*\.[A-Za-z0-9_]*$/);
    if (colChainMatch) {
        const colKind = colChainMatch[1];
        const usedMods = new Set<string>();
        const modRe = /\.([A-Za-z_][A-Za-z0-9_]*)\s*\(/g;
        let m: RegExpExecArray | null;
        while ((m = modRe.exec(colChainMatch[0])) !== null) {
            if (m[1] !== colKind) usedMods.add(m[1]);
        }
        return KESTREL_COLUMN_MODIFIERS
            .filter((mod) => !usedMods.has(mod.name) && (!mod.allowedKinds || mod.allowedKinds.includes(colKind)))
            .map((mod) => {
                if (mod.name === 'default' && colKind === 'enum') {
                    const enumM = colChainMatch[0].match(/\bcol\.enum\(\s*\[([^\]]*)\]/);
                    const vals: string[] = [];
                    if (enumM) {
                        const vr = /['"]([^'"]+)['"]/g;
                        let vm: RegExpExecArray | null;
                        while ((vm = vr.exec(enumM[1])) !== null) vals.push(vm[1]);
                    }
                    const snippet = vals.length > 0 ? `default('\${1|${vals.join(',')}|}')` : "default('${1}')";
                    return makeMethodItem({ ...mod, snippet }, vscode.CompletionItemKind.Method);
                }
                if (mod.name === 'default' && colKind === 'boolean') {
                    return makeMethodItem({ ...mod, snippet: 'default(${1|false,true|})' }, vscode.CompletionItemKind.Method);
                }
                if (mod.name === 'default' && (colKind === 'int' || colKind === 'bigint' || colKind === 'float')) {
                    return makeMethodItem({ ...mod, snippet: 'default(${1:0})' }, vscode.CompletionItemKind.Method);
                }
                if (mod.name === 'default') {
                    return makeMethodItem({ ...mod, snippet: "default('${1}')" }, vscode.CompletionItemKind.Method);
                }
                return makeMethodItem(mod, vscode.CompletionItemKind.Method);
            });
    }

    // 11. Right after `col.` -> all 11 column types
    if (/\bcol\.[A-Za-z0-9_]*$/.test(linePrefix)) {
        return KESTREL_COLUMN_TYPES.map((ct) => makeMethodItem(ct, vscode.CompletionItemKind.Method));
    }

    // 12. Right after `rel.` -> all 4 relation builders
    if (/\brel\.[A-Za-z0-9_]*$/.test(linePrefix)) {
        return KESTREL_RELATION_METHODS.map((rm) => makeMethodItem(rm, vscode.CompletionItemKind.Method));
    }

    // 13. Right after `defineTable(...).` -> `.table('physical_name')`
    if (/\)\s*\.[A-Za-z0-9_]*$/.test(linePrefix) && !inRules) {
        return [
            makeMethodItem(
                { name: 'table', signature: ".table(sqlTableName: string)", snippet: "table('${1:sql_table_name}')", detail: 'Custom physical SQL table name', doc: 'Overrides the physical SQL table name generated for this table.' },
                vscode.CompletionItemKind.Method
            ),
        ];
    }

    // 14. Inside a table body `{ ... }` after `fieldName:` -> `col` and `rel`
    const inTableBody = Boolean(enclosing && offset > enclosing.bodyStart && offset < enclosing.bodyEnd);
    if (inTableBody) {
        if (/:\s*[A-Za-z0-9_]*$/.test(linePrefix)) {
            const colItem = new vscode.CompletionItem('col', vscode.CompletionItemKind.Module);
            colItem.detail = 'Kestrel column builder';
            colItem.documentation = new vscode.MarkdownString('Start a typed column definition (`col.uuid()`, `col.varchar(255)`, `col.int()`, `col.enum([...])`, etc.).');
            colItem.sortText = '0_col';
            colItem.command = { command: 'editor.action.triggerSuggest', title: 'Trigger Column Types' };
            colItem.insertText = 'col.';

            const relItem = new vscode.CompletionItem('rel', vscode.CompletionItemKind.Module);
            relItem.detail = 'Kestrel relation builder';
            relItem.documentation = new vscode.MarkdownString('Start a table relation (`rel.hasOne`, `rel.hasMany`, `rel.belongsTo`, `rel.manyToMany`).');
            relItem.sortText = '1_rel';
            relItem.command = { command: 'editor.action.triggerSuggest', title: 'Trigger Relations' };
            relItem.insertText = 'rel.';

            return [colItem, relItem];
        }
        // At field-name start inside table body, suggest common field templates
        return [
            makeMethodItem({ name: 'id', signature: 'id: col.uuid().primaryKey().defaultRandom()', snippet: 'id: col.uuid().primaryKey().defaultRandom(),', detail: 'UUID primary key field', doc: 'Standard UUID v4 primary key column.' }, vscode.CompletionItemKind.Snippet, '0_'),
            makeMethodItem({ name: 'createdAt', signature: 'createdAt: col.timestamp().notNull().defaultNow()', snippet: 'createdAt: col.timestamp().notNull().defaultNow(),', detail: 'Creation timestamp', doc: 'Timestamp populated automatically on insert.' }, vscode.CompletionItemKind.Snippet, '1_'),
            makeMethodItem({ name: 'updatedAt', signature: 'updatedAt: col.timestamp().notNull().defaultNow().onUpdateNow()', snippet: 'updatedAt: col.timestamp().notNull().defaultNow().onUpdateNow(),', detail: 'Auto-updating timestamp', doc: 'Timestamp automatically refreshed on every UPDATE.' }, vscode.CompletionItemKind.Snippet, '2_'),
            makeMethodItem({ name: 'deletedAt', signature: 'deletedAt: col.timestamp().softDelete()', snippet: 'deletedAt: col.timestamp().softDelete(),', detail: 'Soft-delete timestamp', doc: 'Nullable timestamp enabling automatic Kestrel soft deletes.' }, vscode.CompletionItemKind.Snippet, '3_'),
        ];
    }

    // 15. Top-level directives (`source`, `defineTable`)
    return [
        makeMethodItem(
            {
                name: 'source',
                signature: "source('sqlite' | 'postgres' | 'mysql')",
                snippet: "source('${1|sqlite,postgres,mysql|}');",
                detail: 'Declare database dialect',
                doc: 'Sets the target SQL dialect for migrations, triggers, and generated Kestrel client.',
            },
            vscode.CompletionItemKind.Function,
            '0_'
        ),
        makeMethodItem(
            {
                name: 'defineTable',
                signature: "defineTable(name: string, columns: object, rules?: (t) => Rule[])",
                snippet: "defineTable('${1:table_name}', {\n    id: col.uuid().primaryKey().defaultRandom(),\n    ${2:name}: col.varchar(120).notNull(),\n    createdAt: col.timestamp().notNull().defaultNow(),\n    updatedAt: col.timestamp().notNull().defaultNow().onUpdateNow(),\n});",
                detail: 'Define a database table & model',
                doc: 'Declares a Kestrel table with typed columns, inline relations, indexes, check constraints, and triggers.',
            },
            vscode.CompletionItemKind.Function,
            '1_'
        ),
    ];
}

// ── Hover, Go-to-Definition, Signature Help, Symbols, References & Rename ──

function extractWordAt(text: string, offset: number): { word: string; start: number; end: number } | null {
    if (offset < 0 || offset > text.length) return null;
    let s = offset;
    let e = offset;
    while (s > 0 && /[A-Za-z0-9_]/.test(text[s - 1])) s--;
    while (e < text.length && /[A-Za-z0-9_]/.test(text[e])) e++;
    if (s === e) return null;
    return { word: text.slice(s, e), start: s, end: e };
}

export function computeKestrelHover(text: string, line: number, character: number): vscode.Hover | null {
    const schema = parseKestrelDocument(text);
    const lineStarts = computeLineStarts(text);
    const offset = (lineStarts[line] ?? text.length) + character;
    const hit = extractWordAt(text, offset);
    if (!hit) return null;

    const { word, start } = hit;
    const before = text.slice(Math.max(0, start - 64), start);
    const enclosing = findEnclosingTable(schema, offset);

    // 1. Table.column reference (e.g. `users.id` or `t.createdAt`)
    const dotOwnerMatch = before.match(/([A-Za-z_][A-Za-z0-9_]*)\.\s*$/);
    if (dotOwnerMatch) {
        const owner = dotOwnerMatch[1];
        if (owner === 'col') {
            const ct = KESTREL_COLUMN_TYPES.find((c) => c.name === word);
            if (ct) return new vscode.Hover(new vscode.MarkdownString(`\`\`\`kestrel\n${ct.signature}\n\`\`\`\n\n${ct.doc}`));
        }
        if (owner === 'rel') {
            const rm = KESTREL_RELATION_METHODS.find((r) => r.name === word);
            if (rm) return new vscode.Hover(new vscode.MarkdownString(`\`\`\`kestrel\n${rm.signature}\n\`\`\`\n\n${rm.doc}`));
        }
        if (enclosing && owner === (enclosing.rulesParamName || 't')) {
            const rule = KESTREL_TABLE_RULES.find((r) => r.name === word);
            if (rule) return new vscode.Hover(new vscode.MarkdownString(`\`\`\`kestrel\n${rule.signature}\n\`\`\`\n\n${rule.doc}`));
            const ownCol = enclosing.columns.find((c) => c.fieldName === word);
            if (ownCol) return new vscode.Hover(new vscode.MarkdownString(formatColumnSummary(enclosing.name, ownCol)));
        }
        const targetTbl = schema.tables.find((t) => t.name === owner);
        if (targetTbl) {
            const col = targetTbl.columns.find((c) => c.fieldName === word);
            if (col) return new vscode.Hover(new vscode.MarkdownString(formatColumnSummary(targetTbl.name, col)));
        }
        const mod = KESTREL_COLUMN_MODIFIERS.find((m) => m.name === word);
        if (mod) return new vscode.Hover(new vscode.MarkdownString(`\`\`\`kestrel\n${mod.signature}\n\`\`\`\n\n${mod.doc}`));
        const ev = KESTREL_TRIGGER_EVENTS.find((e) => e.name === word);
        if (ev) return new vscode.Hover(new vscode.MarkdownString(`\`\`\`kestrel\n${ev.signature}\n\`\`\`\n\n${ev.doc}`));
    }

    // 2. Top-level or namespace keywords
    if (word === 'source' || word === 'datasource') {
        return new vscode.Hover(new vscode.MarkdownString("```kestrel\nsource('sqlite' | 'postgres' | 'mysql')\n```\n\nDeclares the database dialect used by Kestrel migrations, triggers, and generated typed client."));
    }
    if (word === 'defineTable') {
        return new vscode.Hover(new vscode.MarkdownString("```kestrel\ndefineTable(name: string, columns: object, rules?: (t) => Rule[])\n```\n\nDeclares a database table, its typed columns, inline relations, indexes, check constraints, and triggers."));
    }
    if (word === 'col') {
        return new vscode.Hover(new vscode.MarkdownString('**`col`** — Kestrel column builder (`uuid`, `varchar`, `text`, `int`, `bigint`, `float`, `boolean`, `timestamp`, `json`, `bytes`, `enum`).'));
    }
    if (word === 'rel') {
        return new vscode.Hover(new vscode.MarkdownString('**`rel`** — Kestrel relation builder (`hasOne`, `hasMany`, `belongsTo`, `manyToMany`).'));
    }

    // 3. Table reference or declaration
    const tbl = schema.tables.find((t) => t.name === word);
    if (tbl) {
        return new vscode.Hover(new vscode.MarkdownString(formatTableSummary(tbl)));
    }

    // 4. Column declaration in enclosing table
    if (enclosing) {
        const ownCol = enclosing.columns.find((c) => c.fieldName === word);
        if (ownCol) {
            return new vscode.Hover(new vscode.MarkdownString(formatColumnSummary(enclosing.name, ownCol)));
        }
    }

    return null;
}

export function computeKestrelDefinition(text: string, uri: vscode.Uri, line: number, character: number): vscode.Location | null {
    const schema = parseKestrelDocument(text);
    const lineStarts = computeLineStarts(text);
    const offset = (lineStarts[line] ?? text.length) + character;
    const hit = extractWordAt(text, offset);
    if (!hit) return null;

    const { word, start } = hit;
    const before = text.slice(Math.max(0, start - 64), start);
    const enclosing = findEnclosingTable(schema, offset);

    // 1. `<tableName>.<colName>` or `t.<colName>`
    const dotMatch = before.match(/([A-Za-z_][A-Za-z0-9_]*)\.\s*$/);
    if (dotMatch) {
        const owner = dotMatch[1];
        if (enclosing && owner === (enclosing.rulesParamName || 't')) {
            const ownCol = enclosing.columns.find((c) => c.fieldName === word);
            if (ownCol) return new vscode.Location(uri, spanToRange(ownCol.fieldSpan));
        }
        const targetTbl = schema.tables.find((t) => t.name === owner);
        if (targetTbl) {
            const col = targetTbl.columns.find((c) => c.fieldName === word);
            if (col) return new vscode.Location(uri, spanToRange(col.fieldSpan));
        }
    }

    // 2. `{ foreignKey: 'riderId' }` -> jumps to `riderId` column in enclosing table
    if (/\bforeignKey\s*:\s*['"]$/.test(before) && enclosing) {
        const fkCol = enclosing.columns.find((c) => c.fieldName === word);
        if (fkCol) return new vscode.Location(uri, spanToRange(fkCol.fieldSpan));
    }

    // 3. Table name anywhere (`() => users`, `{ through: 'user_roles' }`, etc.)
    const tbl = schema.tables.find((t) => t.name === word);
    if (tbl) {
        return new vscode.Location(uri, spanToRange(tbl.nameSpan));
    }

    return null;
}

const KESTREL_SIGNATURES: Record<string, { label: string; doc: string; params: Array<{ label: string; doc: string }> }> = {
    source: { label: "source(dialect: 'sqlite' | 'postgres' | 'mysql')", doc: 'Select target SQL dialect.', params: [{ label: "dialect: 'sqlite' | 'postgres' | 'mysql'", doc: 'Target database dialect.' }] },
    defineTable: {
        label: 'defineTable(name: string, columns: Record<string, Column | Relation>, rules?: (t) => TableRule[])',
        doc: 'Declare a Kestrel database table and generated Syntra model.',
        params: [
            { label: 'name: string', doc: 'Logical table name (e.g. \'users\').' },
            { label: 'columns: Record<string, Column | Relation>', doc: 'Column and inline relation definitions.' },
            { label: 'rules?: (t) => TableRule[]', doc: 'Optional indexes, composite PK, checks, and triggers.' },
        ],
    },
    varchar: { label: 'col.varchar(length: int)', doc: 'Variable-length string column.', params: [{ label: 'length: int', doc: 'Maximum character length (e.g. 255).' }] },
    enum: { label: 'col.enum(values: string[])', doc: 'Typed string enum column.', params: [{ label: 'values: string[]', doc: 'Allowed string values (e.g. [\'rider\', \'driver\']).' }] },
    column: { label: 'column(sqlName: string)', doc: 'Override physical SQL column name.', params: [{ label: 'sqlName: string', doc: 'Physical SQL column name (e.g. \'full_name\').' }] },
    default: { label: 'default(value: string | number | boolean)', doc: 'Set SQL default value.', params: [{ label: 'value: string | number | boolean', doc: 'Default literal matching column type.' }] },
    references: {
        label: 'references(target: () => table.column, options?: { onDelete?: Action, onUpdate?: Action })',
        doc: 'Declare a foreign key constraint.',
        params: [
            { label: 'target: () => table.column', doc: 'Referenced table and column (e.g. () => users.id).' },
            { label: 'options?: { onDelete?: Action, onUpdate?: Action }', doc: 'Optional ON DELETE / ON UPDATE actions.' },
        ],
    },
    hasOne: { label: 'rel.hasOne(targetFk: () => targetTable.fkField)', doc: '1:1 relation.', params: [{ label: 'targetFk: () => targetTable.fkField', doc: 'Foreign key field on the target table.' }] },
    hasMany: { label: 'rel.hasMany(targetFk: () => targetTable.fkField)', doc: '1:N relation.', params: [{ label: 'targetFk: () => targetTable.fkField', doc: 'Foreign key field on the target table.' }] },
    belongsTo: {
        label: 'rel.belongsTo(target: () => targetTable, options?: { foreignKey?: string })',
        doc: 'N:1 belongsTo relation.',
        params: [
            { label: 'target: () => targetTable', doc: 'Target parent table.' },
            { label: 'options?: { foreignKey?: string }', doc: 'Required when multiple FKs reference the same table.' },
        ],
    },
    manyToMany: {
        label: 'rel.manyToMany(target: () => targetTable, options: { through: string })',
        doc: 'M:N relation via join table.',
        params: [
            { label: 'target: () => targetTable', doc: 'Target table.' },
            { label: 'options: { through: string }', doc: 'Join table name.' },
        ],
    },
    index: { label: 't.index(name: string)', doc: 'Define an index; chain with .on(...columns).', params: [{ label: 'name: string', doc: 'Index identifier.' }] },
    unique: { label: 't.unique(name: string)', doc: 'Define a unique index; chain with .on(...columns).', params: [{ label: 'name: string', doc: 'Unique index identifier.' }] },
    on: { label: '.on(...columns)', doc: 'Columns included in the index.', params: [{ label: '...columns', doc: 'Table columns (e.g. t.status, t.createdAt.desc()).' }] },
    primaryKey: { label: 't.primaryKey(...columns)', doc: 'Composite primary key.', params: [{ label: '...columns', doc: 'Two or more columns (e.g. t.userId, t.roleId).' }] },
    check: {
        label: 't.check(name: string, sqlExpr: string)',
        doc: 'Named SQL CHECK constraint.',
        params: [
            { label: 'name: string', doc: 'Constraint identifier.' },
            { label: 'sqlExpr: string', doc: 'Boolean SQL expression (e.g. \'fare_cents >= 0\').' },
        ],
    },
    trigger: { label: 't.trigger(name: string)', doc: 'Named SQL trigger; chain with .afterInsert(sql) etc.', params: [{ label: 'name: string', doc: 'Trigger identifier.' }] },
};

function findEnclosingCall(text: string, offset: number): { callee: string; commas: number } | null {
    let parenDepth = 0;
    let braceDepth = 0;
    let bracketDepth = 0;
    let commas = 0;
    let openIdx = -1;
    let inStr: string | null = null;
    for (let i = offset - 1; i >= 0 && offset - i < 2048; i--) {
        const ch = text[i];
        if (inStr) {
            if (ch === inStr && text[i - 1] !== '\\') inStr = null;
            continue;
        }
        if (ch === "'" || ch === '"') {
            inStr = ch;
            continue;
        }
        if (ch === ')') parenDepth++;
        else if (ch === '}') braceDepth++;
        else if (ch === ']') bracketDepth++;
        else if (ch === '{') braceDepth = Math.max(0, braceDepth - 1);
        else if (ch === '[') bracketDepth = Math.max(0, bracketDepth - 1);
        else if (ch === ',' && parenDepth === 0 && braceDepth === 0 && bracketDepth === 0) commas++;
        else if (ch === '(') {
            if (parenDepth === 0) {
                openIdx = i;
                break;
            }
            parenDepth--;
        }
    }
    if (openIdx < 0) return null;
    const beforeParen = text.slice(Math.max(0, openIdx - 64), openIdx).trimEnd();
    const fnMatch = beforeParen.match(/([A-Za-z_][A-Za-z0-9_]*)$/);
    if (!fnMatch) return null;
    return { callee: fnMatch[1], commas };
}

export function computeKestrelSignatureHelp(text: string, line: number, character: number): vscode.SignatureHelp | null {
    const lineStarts = computeLineStarts(text);
    const offset = (lineStarts[line] ?? text.length) + character;
    const call = findEnclosingCall(text, offset);
    if (!call) return null;
    const spec = KESTREL_SIGNATURES[call.callee];
    if (!spec) return null;

    const sig = new vscode.SignatureInformation(spec.label, new vscode.MarkdownString(spec.doc));
    sig.parameters = spec.params.map((p) => new vscode.ParameterInformation(p.label, p.doc));
    const help = new vscode.SignatureHelp();
    help.signatures = [sig];
    help.activeSignature = 0;
    help.activeParameter = Math.min(call.commas, Math.max(0, spec.params.length - 1));
    return help;
}

function computeKestrelDocumentSymbols(text: string): vscode.DocumentSymbol[] {
    const schema = parseKestrelDocument(text);
    return schema.tables.map((tbl) => {
        const tblSym = new vscode.DocumentSymbol(
            tbl.name,
            tbl.dbName !== tbl.name ? `table (${tbl.dbName})` : 'table',
            vscode.SymbolKind.Class,
            spanToRange(tbl.fullSpan),
            spanToRange(tbl.nameSpan)
        );
        for (const col of tbl.columns) {
            tblSym.children.push(
                new vscode.DocumentSymbol(
                    col.fieldName,
                    `${col.kind}${col.isPrimaryKey ? ' PK' : ''}${col.isNotNull ? ' NOT NULL' : ''}`,
                    vscode.SymbolKind.Field,
                    spanToRange(col.fullSpan),
                    spanToRange(col.fieldSpan)
                )
            );
        }
        for (const rel of tbl.relations) {
            tblSym.children.push(
                new vscode.DocumentSymbol(
                    rel.fieldName,
                    `${rel.kind} -> ${rel.targetTable}`,
                    vscode.SymbolKind.Property,
                    spanToRange(rel.fullSpan),
                    spanToRange(rel.fieldSpan)
                )
            );
        }
        for (const idx of tbl.indexes) {
            tblSym.children.push(
                new vscode.DocumentSymbol(
                    idx.name || 'index',
                    idx.isUnique ? 'unique index' : 'index',
                    vscode.SymbolKind.Key,
                    spanToRange(idx.span),
                    spanToRange(idx.span)
                )
            );
        }
        for (const trg of tbl.triggers) {
            tblSym.children.push(
                new vscode.DocumentSymbol(
                    trg.name || 'trigger',
                    trg.timing,
                    vscode.SymbolKind.Event,
                    spanToRange(trg.span),
                    spanToRange(trg.timingSpan)
                )
            );
        }
        return tblSym;
    });
}

function collectSymbolSpansInSchema(
    schema: ParsedKestrelSchema,
    text: string,
    offset: number
): { kind: 'table'; tableName: string; spans: TextSpan[] } | { kind: 'column'; tableName: string; fieldName: string; spans: TextSpan[] } | null {
    const hit = extractWordAt(text, offset);
    if (!hit) return null;
    const { word, start } = hit;
    const before = text.slice(Math.max(0, start - 64), start);
    const enclosing = findEnclosingTable(schema, offset);

    // Check if cursor is on a column (either declaration, `<table>.<col>`, `t.<col>`, or `foreignKey: '<col>'`)
    let targetColOwner: ParsedTable | undefined;
    let targetColName: string | undefined;

    const dotMatch = before.match(/([A-Za-z_][A-Za-z0-9_]*)\.\s*$/);
    if (dotMatch) {
        const owner = dotMatch[1];
        if (enclosing && owner === (enclosing.rulesParamName || 't') && enclosing.columns.some((c) => c.fieldName === word)) {
            targetColOwner = enclosing;
            targetColName = word;
        } else {
            const tbl = schema.tables.find((t) => t.name === owner);
            if (tbl && tbl.columns.some((c) => c.fieldName === word)) {
                targetColOwner = tbl;
                targetColName = word;
            }
        }
    } else if (/\bforeignKey\s*:\s*['"]$/.test(before) && enclosing && enclosing.columns.some((c) => c.fieldName === word)) {
        targetColOwner = enclosing;
        targetColName = word;
    } else if (enclosing && enclosing.columns.some((c) => c.fieldName === word && offset >= c.fieldSpan.start && offset <= c.fieldSpan.end)) {
        targetColOwner = enclosing;
        targetColName = word;
    }

    if (targetColOwner && targetColName) {
        const spans: TextSpan[] = [];
        const colDecl = targetColOwner.columns.find((c) => c.fieldName === targetColName);
        if (colDecl) spans.push(colDecl.fieldSpan);
        // References in same table's indexes, composite PK, and belongsTo foreignKey
        for (const idx of targetColOwner.indexes) {
            for (const ic of idx.columns) {
                if (ic.field === targetColName) spans.push(ic.span);
            }
        }
        for (const pk of targetColOwner.compositePkFields) {
            if (pk.field === targetColName) spans.push(pk.span);
        }
        for (const rel of targetColOwner.relations) {
            if (rel.foreignKey === targetColName && rel.foreignKeySpan) spans.push(rel.foreignKeySpan);
        }
        // References in all tables' FKs & relations targeting targetColOwner.targetColName
        for (const tbl of schema.tables) {
            for (const c of tbl.columns) {
                if (c.fk && c.fk.targetTable === targetColOwner.name && c.fk.targetField === targetColName && c.fk.targetFieldSpan) {
                    spans.push(c.fk.targetFieldSpan);
                }
            }
            for (const r of tbl.relations) {
                if (r.targetTable === targetColOwner.name && r.targetField === targetColName && r.targetFieldSpan) {
                    spans.push(r.targetFieldSpan);
                }
            }
        }
        return { kind: 'column', tableName: targetColOwner.name, fieldName: targetColName, spans };
    }

    // Check if cursor is on a table name
    const targetTbl = schema.tables.find((t) => t.name === word);
    if (targetTbl) {
        const spans: TextSpan[] = [targetTbl.nameSpan];
        for (const tbl of schema.tables) {
            for (const c of tbl.columns) {
                if (c.fk && c.fk.targetTable === targetTbl.name) spans.push(c.fk.targetTableSpan);
            }
            for (const r of tbl.relations) {
                if (r.targetTable === targetTbl.name) spans.push(r.targetTableSpan);
            }
        }
        return { kind: 'table', tableName: targetTbl.name, spans };
    }

    return null;
}

export function computeKestrelCodeActions(
    doc: vscode.TextDocument,
    diagnostics: readonly vscode.Diagnostic[]
): vscode.CodeAction[] {
    const actions: vscode.CodeAction[] = [];
    for (const d of diagnostics) {
        if (d.source !== 'kestrel') continue;
        // 1. Typo suggestion: "Did you mean 'col.<x>()'?" or "Did you mean '.<x>()'?"
        const didMean = d.message.match(/Did you mean '(?:col\.|\.)([A-Za-z_][A-Za-z0-9_]*)\(\)'\?/);
        if (didMean) {
            const replacement = didMean[1];
            const action = new vscode.CodeAction(`Replace with '${replacement}'`, vscode.CodeActionKind.QuickFix);
            action.diagnostics = [d];
            action.isPreferred = true;
            const edit = new vscode.WorkspaceEdit();
            edit.replace(doc.uri, d.range, replacement);
            action.edit = edit;
            actions.push(action);
        }
        // 2. Missing source(...) directive -> insert source('sqlite'); at top
        if (d.message.startsWith('Missing source(...)')) {
            for (const dialect of ['sqlite', 'postgres', 'mysql']) {
                const action = new vscode.CodeAction(`Add source('${dialect}');`, vscode.CodeActionKind.QuickFix);
                action.diagnostics = [d];
                action.isPreferred = dialect === 'sqlite';
                const edit = new vscode.WorkspaceEdit();
                edit.insert(doc.uri, new vscode.Position(0, 0), `source('${dialect}');\n\n`);
                action.edit = edit;
                actions.push(action);
            }
        }
    }
    return actions;
}

export function computeKestrelCodeLenses(text: string, uri: vscode.Uri): vscode.CodeLens[] {
    const schema = parseKestrelDocument(text);
    const anchorLine = schema.sourceSpan?.startLine ?? (schema.tables[0]?.fullSpan.startLine ?? 0);
    const range = new vscode.Range(anchorLine, 0, anchorLine, 0);
    const uriStr = uri.toString();

    return [
        new vscode.CodeLens(range, {
            title: '$(sparkle) Generate Client',
            tooltip: 'Regenerate typed Syntra Kestrel client (`syn kestrel client`)',
            command: 'syntra.kestrelClient',
            arguments: [uriStr],
        }),
        new vscode.CodeLens(range, {
            title: '$(database) Generate Migration',
            tooltip: 'Generate SQL migration + typed client (`syn kestrel generate`)',
            command: 'syntra.kestrelGenerate',
            arguments: [uriStr],
        }),
        new vscode.CodeLens(range, {
            title: '$(play) Run Migrations',
            tooltip: 'Apply pending Kestrel migrations (`syn kestrel migrate`)',
            command: 'syntra.kestrelMigrate',
            arguments: [uriStr],
        }),
        new vscode.CodeLens(range, {
            title: '$(check) Validate Schema',
            tooltip: 'Validate schema & SQL queries (`syn kestrel validate`)',
            command: 'syntra.kestrelValidate',
            arguments: [uriStr],
        }),
    ];
}

// ── Registration Entry Point ──

export function registerKestrelSchemaSupport(context: vscode.ExtensionContext): void {
    const selector: vscode.DocumentSelector = { language: 'kestrel-schema' };
    const kestrelDiagnostics = vscode.languages.createDiagnosticCollection('kestrel-schema');
    context.subscriptions.push(kestrelDiagnostics);

    const publishDiagnostics = (doc: vscode.TextDocument) => {
        if (doc.languageId !== 'kestrel-schema') return;
        const parsed = parseKestrelDocument(doc.getText());
        const vsDiags = parsed.diagnostics.map((d) => {
            const diag = new vscode.Diagnostic(
                spanToRange(d.span),
                d.message,
                d.severity === 'error' ? vscode.DiagnosticSeverity.Error : vscode.DiagnosticSeverity.Warning
            );
            diag.source = 'kestrel';
            return diag;
        });
        kestrelDiagnostics.set(doc.uri, vsDiags);
    };

    // Validate already-open `.kestrel` documents immediately on activation
    for (const doc of vscode.workspace.textDocuments) {
        if (doc.languageId === 'kestrel-schema') publishDiagnostics(doc);
    }

    context.subscriptions.push(
        vscode.workspace.onDidOpenTextDocument(publishDiagnostics),
        vscode.workspace.onDidChangeTextDocument((e) => publishDiagnostics(e.document)),
        vscode.workspace.onDidSaveTextDocument(publishDiagnostics),
        vscode.workspace.onDidCloseTextDocument((doc) => {
            if (doc.languageId === 'kestrel-schema') kestrelDiagnostics.delete(doc.uri);
        }),
        vscode.languages.registerCompletionItemProvider(
            selector,
            {
                provideCompletionItems(doc, pos) {
                    return computeKestrelCompletions(doc.getText(), pos.line, pos.character);
                },
            },
            '.',
            '(',
            ',',
            '{',
            "'",
            '"',
            ' '
        ),
        vscode.languages.registerHoverProvider(selector, {
            provideHover(doc, pos) {
                return computeKestrelHover(doc.getText(), pos.line, pos.character);
            },
        }),
        vscode.languages.registerDefinitionProvider(selector, {
            provideDefinition(doc, pos) {
                return computeKestrelDefinition(doc.getText(), doc.uri, pos.line, pos.character);
            },
        }),
        vscode.languages.registerSignatureHelpProvider(
            selector,
            {
                provideSignatureHelp(doc, pos) {
                    return computeKestrelSignatureHelp(doc.getText(), pos.line, pos.character);
                },
            },
            '(',
            ','
        ),
        vscode.languages.registerDocumentSymbolProvider(selector, {
            provideDocumentSymbols(doc) {
                return computeKestrelDocumentSymbols(doc.getText());
            },
        }),
        vscode.languages.registerReferenceProvider(selector, {
            provideReferences(doc, pos) {
                const text = doc.getText();
                const schema = parseKestrelDocument(text);
                const offset = doc.offsetAt(pos);
                const found = collectSymbolSpansInSchema(schema, text, offset);
                if (!found) return [];
                return found.spans.map((s) => new vscode.Location(doc.uri, spanToRange(s)));
            },
        }),
        vscode.languages.registerRenameProvider(selector, {
            provideRenameEdits(doc, pos, newName) {
                const text = doc.getText();
                const schema = parseKestrelDocument(text);
                const offset = doc.offsetAt(pos);
                const found = collectSymbolSpansInSchema(schema, text, offset);
                if (!found || !isValidIdent(newName)) return undefined;
                const edit = new vscode.WorkspaceEdit();
                for (const s of found.spans) {
                    // For quoted table name strings (`'users'`), keep the surrounding quotes intact!
                    const raw = text.slice(s.start, s.end);
                    if ((raw.startsWith("'") && raw.endsWith("'")) || (raw.startsWith('"') && raw.endsWith('"'))) {
                        edit.replace(doc.uri, new vscode.Range(s.startLine, s.startCol + 1, s.endLine, s.endCol - 1), newName);
                    } else {
                        edit.replace(doc.uri, spanToRange(s), newName);
                    }
                }
                return edit;
            },
        }),
        vscode.languages.registerCodeActionsProvider(
            selector,
            {
                provideCodeActions(doc, _range, ctx) {
                    return computeKestrelCodeActions(doc, ctx.diagnostics);
                },
            },
            { providedCodeActionKinds: [vscode.CodeActionKind.QuickFix] }
        ),
        vscode.languages.registerCodeLensProvider(selector, {
            provideCodeLenses(doc) {
                const enabled = vscode.workspace.getConfiguration('syntra').get<boolean>('codeLens.enabled', true);
                if (!enabled) return [];
                return computeKestrelCodeLenses(doc.getText(), doc.uri);
            },
        })
    );
}

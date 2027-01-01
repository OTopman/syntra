use logos::Logos;

fn lex_block_comment(lex: &mut logos::Lexer<Token>) -> Option<()> {
    let rem = lex.remainder();
    let bytes = rem.as_bytes();
    let mut i = 0usize;
    let mut depth = 1usize;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            depth += 1;
            i += 2;
        } else if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
            depth -= 1;
            i += 2;
            if depth == 0 {
                lex.bump(i);
                return Some(());
            }
        } else {
            i += 1;
        }
    }
    // Unterminated block comment: consume remainder and fail token lexing cleanly.
    lex.bump(bytes.len());
    None
}

fn parse_u64_int_lit(slice: &str, radix: u32) -> Option<u64> {
    let v = u64::from_str_radix(slice, radix).ok()?;
    // Allow up to 9223372036854775808 (i64::MIN magnitude); parser rejects unnegated 2^63.
    if v <= (i64::MAX as u64) + 1 {
        Some(v)
    } else {
        None
    }
}

pub(crate) fn unescape_string_body(inner: &str, allow_brace_escapes: bool) -> Option<String> {
    let mut unescaped = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => unescaped.push('\n'),
                Some('t') => unescaped.push('\t'),
                Some('r') => unescaped.push('\r'),
                Some('0') => unescaped.push('\0'),
                Some('\\') => unescaped.push('\\'),
                Some('"') => unescaped.push('"'),
                Some('{') if allow_brace_escapes => unescaped.push('{'),
                Some('}') if allow_brace_escapes => unescaped.push('}'),
                Some('x') => {
                    let h1 = chars.next()?;
                    let h2 = chars.next()?;
                    let hex = format!("{h1}{h2}");
                    let byte = u8::from_str_radix(&hex, 16).ok()?;
                    if byte > 0x7F {
                        return None;
                    }
                    unescaped.push(byte as char);
                }
                Some('u') => {
                    if chars.next() != Some('{') {
                        return None;
                    }
                    let mut hex = String::new();
                    let mut closed = false;
                    for ch in chars.by_ref() {
                        if ch == '}' {
                            closed = true;
                            break;
                        }
                        if hex.len() >= 6 || !ch.is_ascii_hexdigit() {
                            return None;
                        }
                        hex.push(ch);
                    }
                    if !closed || hex.is_empty() {
                        return None;
                    }
                    let code = u32::from_str_radix(&hex, 16).ok()?;
                    let scalar = char::from_u32(code)?;
                    unescaped.push(scalar);
                }
                Some(other) => {
                    unescaped.push('\\');
                    unescaped.push(other);
                }
                None => unescaped.push('\\'),
            }
        } else {
            unescaped.push(c);
        }
    }
    Some(unescaped)
}

#[derive(Logos, Debug, Clone, PartialEq)]
#[logos(skip r"[ \t\r\n\f]+")] // Skip whitespace
pub enum Token {
    // First-class Doc Comments: /// ...
    #[regex(r"///[^\r\n]*", |lex| {
        let s = lex.slice();
        let text = s.strip_prefix("///").unwrap_or(s);
        let text = text.strip_prefix(' ').unwrap_or(text);
        text.to_string()
    })]
    DocComment(String),

    // Regular line comments: // ... (filtered in tokenize)
    #[regex(r"//[^\r\n]*", |_| ())]
    // Nested-safe block comments: /* ... */ (filtered in tokenize)
    #[token("/*", lex_block_comment)]
    Comment,

    // Keywords - Modules & Namespaces
    #[token("namespace")]
    Namespace,
    #[token("import")]
    Import,

    // Keywords - Functions & Control Flow
    #[token("extern")]
    Extern,
    #[token("func")]
    #[token("fn")]
    Func,
    #[token("async")]
    Async,
    #[token("await")]
    Await,
    #[token("return")]
    Return,
    #[token("break")]
    Break,
    #[token("continue")]
    Continue,
    #[token("if")]
    If,
    #[token("else")]
    Else,
    #[token("while")]
    While,
    #[token("for")]
    For,
    #[token("in")]
    In,
    #[token("try")]
    Try,
    #[token("catch")]
    Catch,
    #[token("finally")]
    Finally,
    #[token("throw")]
    Throw,

    // Keywords - OOP & Types
    #[token("class")]
    Class,
    #[token("enum")]
    Enum,
    #[token("custom")]
    Custom,
    #[token("struct")]
    Struct,
    #[token("interface")]
    Interface,
    #[token("implements")]
    Implements,
    #[token("extends")]
    Extends,
    #[token("new")]
    New,
    #[token("this")]
    This,
    #[token("super")]
    Super,
    #[token("public")]
    Public,
    #[token("private")]
    Private,
    #[token("static")]
    Static,
    #[token("override")]
    Override,
    #[token("const")]
    Const,

    // Core Built-in Type Keywords
    #[token("int")]
    IntType,
    #[token("float")]
    FloatType,
    #[token("bool")]
    BoolType,
    #[token("string")]
    StringType,
    #[token("void")]
    VoidType,

    // Boolean & Null Literals
    #[token("true")]
    True,
    #[token("false")]
    False,
    #[token("null")]
    Null,

    // Punctuation & Delimiters
    #[token("(")]
    LParen,
    #[token(")")]
    RParen,
    #[token("{")]
    LBrace,
    #[token("}")]
    RBrace,
    #[token("[")]
    LBracket,
    #[token("]")]
    RBracket,
    #[token(";")]
    Semicolon,
    #[token(":")]
    Colon,
    #[token(",")]
    Comma,
    #[token(".")]
    Dot,
    #[token("?.")]
    QuestionDot,
    #[token("?[")]
    QuestionBracket,
    #[token("??")]
    QuestionQuestion,
    #[token("?")]
    Question,

    // Operators - Arithmetic & Compound Assignment
    #[token("=")]
    Assign,
    #[token("=>")]
    FatArrow,
    #[token("+=")]
    PlusEq,
    #[token("-=")]
    MinusEq,
    #[token("*=")]
    StarEq,
    #[token("/=")]
    SlashEq,
    #[token("%=")]
    PercentEq,
    #[token("+")]
    Plus,
    #[token("-")]
    Minus,
    #[token("*")]
    Star,
    #[token("/")]
    Slash,
    #[token("%")]
    Percent,

    // Operators - Bitwise
    #[token("&")]
    Amp,
    #[token("|")]
    Pipe,
    #[token("^")]
    Caret,
    #[token("~")]
    Tilde,
    #[token("<<")]
    LessLess,
    #[token(">>")]
    GreaterGreater,

    // Operators - Comparisons
    #[token("==")]
    EqualEqual,
    #[token("!=")]
    NotEqual,
    #[token("<")]
    Less,
    #[token("<=")]
    LessEqual,
    #[token(">")]
    Greater,
    #[token(">=")]
    GreaterEqual,

    // Operators - Logical
    #[token("!")]
    Bang,
    #[token("&&")]
    AmpAmp,
    #[token("||")]
    PipePipe,

    // Literals & Identifiers
    #[regex(r"[0-9]+\.[0-9]+([eE][+-]?[0-9]+)?|[0-9]+[eE][+-]?[0-9]+", |lex| lex.slice().parse::<f64>().ok())]
    FloatLit(f64),

    #[regex(r"0[xX][0-9a-fA-F]+", |lex| parse_u64_int_lit(&lex.slice()[2..], 16))]
    #[regex(r"0[bB][01]+", |lex| parse_u64_int_lit(&lex.slice()[2..], 2))]
    #[regex(r"0[oO][0-7]+", |lex| parse_u64_int_lit(&lex.slice()[2..], 8))]
    #[regex(r"[0-9]+", |lex| parse_u64_int_lit(lex.slice(), 10))]
    IntegerLit(u64),

    #[regex(r#""([^"\\]|\\.)*""#, |lex| {
        let s = lex.slice();
        unescape_string_body(&s[1..s.len() - 1], false)
    })]
    StringLit(String),

    #[regex(r#"\$"([^"\\]|\\.)*""#, |lex| {
        let s = lex.slice();
        Some(s[2..s.len() - 1].to_string())
    })]
    InterpolatedStringLit(String),

    #[regex(r"[a-zA-Z_][a-zA-Z0-9_]*", |lex| lex.slice().to_string())]
    Ident(String),
}

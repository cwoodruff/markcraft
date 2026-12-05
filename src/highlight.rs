//! Syntax highlighting for fenced code blocks.
//!
//! Covers every language in the "markdown supported languages" list
//! (abap … yaml) plus the common aliases editors accept (js, ts, py, sh,
//! c++, json, rust, swift, …). Each language maps to a family that knows
//! its comments, strings, numbers and keywords; markup, CSS, diff and
//! console output get their own rules.

use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tok {
    Plain,
    Keyword,
    Type,
    Str,
    Number,
    Comment,
    Tag,
    Attr,
    Meta,
    Added,
    Removed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Generic,
    Markup,
    Css,
    Diff,
    Console,
    Plain,
}

#[derive(Clone, Copy)]
pub struct Spec {
    kind: Kind,
    line_comments: &'static [&'static str],
    blocks: &'static [(&'static str, &'static str, Tok)],
    quotes: &'static [char],
    keywords: &'static [&'static str],
    types: &'static [&'static str],
    case_insensitive: bool,
    /// `#include` lines (C family) or `@decorator` words.
    meta_prefix: Option<char>,
    /// `key:` / `key =` at the start of a line is an attribute (YAML, INI, JSON).
    keys: bool,
    /// `\command` words are keywords (TeX).
    backslash_words: bool,
    /// `$var` words are variables (shell, PHP, Perl).
    dollar_vars: bool,
}

/// Remembers open block comments, strings and tags between lines.
#[derive(Clone, Copy, Default)]
pub struct State {
    block: Option<usize>,
    in_tag: bool,
    css_depth: u32,
}

const NONE: &[&str] = &[];

const C_KW: &[&str] = &[
    "auto", "break", "case", "const", "continue", "default", "do", "else", "enum", "extern", "for", "goto", "if",
    "inline", "register", "restrict", "return", "sizeof", "static", "struct", "switch", "typedef", "union",
    "volatile", "while", "true", "false", "NULL",
];
const C_TY: &[&str] = &[
    "char", "double", "float", "int", "long", "short", "signed", "unsigned", "void", "bool", "size_t", "uint8_t",
    "uint16_t", "uint32_t", "uint64_t", "int8_t", "int16_t", "int32_t", "int64_t", "FILE",
];
const CPP_KW: &[&str] = &[
    "auto", "break", "case", "catch", "class", "const", "constexpr", "const_cast", "continue", "decltype", "default",
    "delete", "do", "dynamic_cast", "else", "enum", "explicit", "export", "extern", "false", "for", "friend", "goto",
    "if", "inline", "mutable", "namespace", "new", "noexcept", "nullptr", "operator", "override", "private",
    "protected", "public", "reinterpret_cast", "return", "sizeof", "static", "static_cast", "struct", "switch",
    "template", "this", "throw", "true", "try", "typedef", "typename", "union", "using", "virtual", "volatile",
    "while", "final", "concept", "requires",
];
const CPP_TY: &[&str] = &[
    "bool", "char", "double", "float", "int", "long", "short", "signed", "unsigned", "void", "wchar_t", "size_t",
    "std", "string", "vector", "map", "set", "unique_ptr", "shared_ptr",
];
const JAVA_KW: &[&str] = &[
    "abstract", "assert", "break", "case", "catch", "class", "const", "continue", "default", "do", "else", "enum",
    "extends", "final", "finally", "for", "goto", "if", "implements", "import", "instanceof", "interface",
    "native", "new", "package", "private", "protected", "public", "return", "static", "strictfp", "super",
    "switch", "synchronized", "this", "throw", "throws", "transient", "try", "volatile", "while", "true", "false",
    "null", "var", "record", "yield", "sealed", "permits", "def",
];
const JAVA_TY: &[&str] =
    &["boolean", "byte", "char", "double", "float", "int", "long", "short", "void", "String", "Object", "List", "Map"];
const CS_KW: &[&str] = &[
    "abstract", "as", "async", "await", "base", "break", "case", "catch", "checked", "class", "const", "continue",
    "default", "delegate", "do", "else", "enum", "event", "explicit", "extern", "false", "finally", "fixed", "for",
    "foreach", "get", "goto", "if", "implicit", "in", "interface", "internal", "is", "lock", "namespace", "new",
    "null", "operator", "out", "override", "params", "private", "protected", "public", "readonly", "record", "ref",
    "return", "sealed", "set", "sizeof", "static", "struct", "switch", "this", "throw", "true", "try", "typeof",
    "unchecked", "unsafe", "using", "var", "virtual", "void", "volatile", "while", "yield", "init", "where",
];
const CS_TY: &[&str] = &[
    "bool", "byte", "char", "decimal", "double", "dynamic", "float", "int", "long", "object", "sbyte", "short",
    "string", "uint", "ulong", "ushort", "String", "Task", "List",
];
const JS_KW: &[&str] = &[
    "async", "await", "break", "case", "catch", "class", "const", "continue", "debugger", "default", "delete", "do",
    "else", "export", "extends", "finally", "for", "from", "function", "get", "if", "import", "in", "instanceof",
    "let", "new", "of", "return", "set", "static", "super", "switch", "this", "throw", "try", "typeof", "var",
    "void", "while", "with", "yield", "true", "false", "null", "undefined", "NaN", "as",
];
const JS_TY: &[&str] = &["console", "window", "document", "Math", "JSON", "Promise", "Array", "Object", "String", "Number"];
const TS_KW: &[&str] = &[
    "abstract", "as", "async", "await", "break", "case", "catch", "class", "const", "continue", "declare",
    "default", "delete", "do", "else", "enum", "export", "extends", "finally", "for", "from", "function", "get",
    "if", "implements", "import", "in", "instanceof", "interface", "is", "keyof", "let", "namespace", "new", "of",
    "private", "protected", "public", "readonly", "return", "set", "static", "super", "switch", "this", "throw",
    "try", "type", "typeof", "var", "void", "while", "yield", "true", "false", "null", "undefined", "satisfies",
];
const TS_TY: &[&str] =
    &["any", "boolean", "never", "number", "object", "string", "symbol", "unknown", "bigint", "Promise", "Array", "Record"];
const GO_KW: &[&str] = &[
    "break", "case", "chan", "const", "continue", "default", "defer", "else", "fallthrough", "for", "func", "go",
    "goto", "if", "import", "interface", "map", "package", "range", "return", "select", "struct", "switch", "type",
    "var", "true", "false", "nil", "iota",
];
const GO_TY: &[&str] = &[
    "bool", "byte", "complex128", "error", "float32", "float64", "int", "int16", "int32", "int64", "int8", "rune",
    "string", "uint", "uint16", "uint32", "uint64", "uint8", "uintptr", "any",
];
const RUST_KW: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false", "fn",
    "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "self", "Self",
    "static", "struct", "super", "trait", "true", "type", "unsafe", "use", "where", "while",
];
const RUST_TY: &[&str] = &[
    "bool", "char", "f32", "f64", "i8", "i16", "i32", "i64", "i128", "isize", "str", "u8", "u16", "u32", "u64",
    "u128", "usize", "String", "Vec", "Option", "Result", "Box", "Some", "None", "Ok", "Err",
];
const SWIFT_KW: &[&str] = &[
    "as", "associatedtype", "break", "case", "catch", "class", "continue", "default", "defer", "do", "else", "enum",
    "extension", "fallthrough", "false", "fileprivate", "for", "func", "guard", "if", "import", "in", "init",
    "inout", "internal", "is", "let", "nil", "open", "operator", "private", "protocol", "public", "repeat",
    "rethrows", "return", "self", "Self", "static", "struct", "subscript", "super", "switch", "throw", "throws",
    "true", "try", "var", "where", "while", "async", "await",
];
const SWIFT_TY: &[&str] = &["Int", "Double", "Float", "String", "Bool", "Array", "Dictionary", "Optional", "Any", "Void"];
const KOTLIN_KW: &[&str] = &[
    "as", "break", "class", "continue", "do", "else", "false", "for", "fun", "if", "in", "interface", "is", "null",
    "object", "package", "return", "super", "this", "throw", "true", "try", "typealias", "val", "var", "when",
    "while", "import", "override", "private", "public", "internal", "data", "sealed", "open", "companion", "suspend",
];
const KOTLIN_TY: &[&str] = &["Int", "String", "Boolean", "Long", "Double", "Unit", "Any", "List"];
const DART_KW: &[&str] = &[
    "abstract", "as", "async", "await", "break", "case", "catch", "class", "const", "continue", "default", "do",
    "else", "enum", "extends", "false", "final", "finally", "for", "if", "implements", "import", "in", "is", "late",
    "new", "null", "required", "return", "super", "switch", "this", "throw", "true", "try", "var", "void", "while",
    "with",
];
const DART_TY: &[&str] = &["int", "double", "String", "bool", "List", "Map", "Future", "dynamic"];
const SCALA_KW: &[&str] = &[
    "abstract", "case", "catch", "class", "def", "do", "else", "extends", "false", "final", "finally", "for",
    "forSome", "if", "implicit", "import", "lazy", "match", "new", "null", "object", "override", "package",
    "private", "protected", "return", "sealed", "super", "this", "throw", "trait", "try", "true", "type", "val",
    "var", "while", "with", "yield", "given", "using", "enum", "then",
];
const OBJC_TY: &[&str] =
    &["id", "NSString", "NSObject", "BOOL", "YES", "NO", "nil", "self", "int", "void", "char", "float", "double"];
const PY_KW: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del",
    "elif", "else", "except", "finally", "for", "from", "global", "if", "import", "in", "is", "lambda", "nonlocal",
    "not", "or", "pass", "raise", "return", "try", "while", "with", "yield", "match", "case", "self", "cdef",
    "cpdef", "ctypedef",
];
const PY_TY: &[&str] = &[
    "int", "float", "str", "bool", "list", "dict", "set", "tuple", "bytes", "object", "print", "len", "range",
    "open", "type", "isinstance", "super",
];
const RB_KW: &[&str] = &[
    "BEGIN", "END", "alias", "and", "begin", "break", "case", "class", "def", "defined?", "do", "else", "elsif",
    "end", "ensure", "false", "for", "if", "in", "module", "next", "nil", "not", "or", "redo", "rescue", "retry",
    "return", "self", "super", "then", "true", "undef", "unless", "until", "when", "while", "yield", "require",
    "attr_accessor", "attr_reader", "puts", "include", "lambda", "proc",
];
const PHP_KW: &[&str] = &[
    "abstract", "and", "array", "as", "break", "callable", "case", "catch", "class", "clone", "const", "continue",
    "declare", "default", "do", "echo", "else", "elseif", "empty", "extends", "final", "finally", "fn", "for",
    "foreach", "function", "global", "if", "implements", "include", "instanceof", "interface", "isset", "list",
    "match", "namespace", "new", "or", "print", "private", "protected", "public", "require", "require_once",
    "return", "static", "switch", "throw", "trait", "try", "unset", "use", "var", "while", "xor", "yield", "true",
    "false", "null",
];
const SH_KW: &[&str] = &[
    "if", "then", "else", "elif", "fi", "case", "esac", "for", "while", "until", "do", "done", "in", "function",
    "return", "exit", "export", "local", "readonly", "declare", "unset", "shift", "break", "continue", "echo", "cd",
    "source", "alias", "set", "trap", "eval", "exec", "test", "true", "false", "printf", "read", "sudo", "foreach",
    "end", "setenv", "endif", "endsw", "switch",
];
const PS_KW: &[&str] = &[
    "function", "param", "if", "else", "elseif", "foreach", "for", "while", "return", "switch", "try", "catch",
    "finally", "begin", "process", "end", "in",
];
const SQL_KW: &[&str] = &[
    "select", "from", "where", "insert", "into", "values", "update", "set", "delete", "create", "table", "drop",
    "alter", "add", "column", "index", "view", "join", "inner", "left", "right", "outer", "full", "cross", "on",
    "as", "and", "or", "not", "null", "is", "in", "exists", "between", "like", "group", "by", "order", "having",
    "limit", "offset", "union", "all", "distinct", "case", "when", "then", "else", "end", "primary", "key",
    "foreign", "references", "default", "unique", "check", "constraint", "asc", "desc", "begin", "commit",
    "rollback", "transaction", "with", "returning", "if", "database", "schema", "grant", "revoke", "trigger",
];
const SQL_TY: &[&str] = &[
    "int", "integer", "bigint", "smallint", "varchar", "char", "text", "date", "datetime", "timestamp", "boolean",
    "decimal", "numeric", "float", "real", "blob", "serial", "count", "sum", "avg", "min", "max", "coalesce",
];
const LUA_KW: &[&str] = &[
    "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "goto", "if", "in", "local", "nil",
    "not", "or", "repeat", "return", "then", "true", "until", "while", "require", "self",
];
const HS_KW: &[&str] = &[
    "case", "class", "data", "default", "deriving", "do", "else", "foreign", "if", "import", "in", "infix",
    "infixl", "infixr", "instance", "let", "module", "newtype", "of", "then", "type", "where", "qualified",
];
const HS_TY: &[&str] = &[
    "Int", "Integer", "Bool", "Char", "String", "Maybe", "Either", "IO", "Double", "Float", "True", "False", "Just",
    "Nothing",
];
const PERL_KW: &[&str] = &[
    "my", "our", "local", "sub", "if", "elsif", "else", "unless", "while", "until", "for", "foreach", "do", "last",
    "next", "redo", "return", "use", "package", "require", "print", "say", "die", "eq", "ne", "lt", "gt", "and",
    "or", "not", "undef", "shift",
];
const R_KW: &[&str] = &[
    "if", "else", "repeat", "while", "function", "for", "in", "next", "break", "TRUE", "FALSE", "NULL", "Inf",
    "NaN", "NA", "library", "return", "require",
];
const JULIA_KW: &[&str] = &[
    "function", "end", "if", "else", "elseif", "for", "while", "return", "do", "def", "defp", "defmodule", "module",
    "using", "import", "case", "when", "fn", "true", "false", "nil", "struct", "begin", "let", "in", "cond",
];
const LISP_KW: &[&str] = &[
    "define", "defn", "defun", "defmacro", "defvar", "defparameter", "let", "let*", "lambda", "if", "cond", "when",
    "unless", "loop", "do", "fn", "def", "ns", "require", "quote", "setq", "setf", "progn", "car", "cdr", "cons",
    "list", "nil", "t", "begin", "else", "and", "or", "not",
];
const ERL_KW: &[&str] = &[
    "after", "and", "andalso", "band", "begin", "bnot", "bor", "bsl", "bsr", "bxor", "case", "catch", "cond",
    "div", "end", "fun", "if", "let", "not", "of", "or", "orelse", "receive", "rem", "try", "when", "xor",
    "module", "export", "import",
];
const ML_KW: &[&str] = &[
    "and", "as", "assert", "begin", "class", "constraint", "do", "done", "downto", "else", "end", "exception",
    "external", "false", "for", "fun", "function", "functor", "if", "in", "include", "inherit", "initializer",
    "lazy", "let", "match", "method", "module", "mutable", "new", "object", "of", "open", "or", "private", "rec",
    "sig", "struct", "then", "to", "true", "try", "type", "val", "virtual", "when", "while", "with",
];
const PASCAL_KW: &[&str] = &[
    "and", "array", "begin", "case", "const", "div", "do", "downto", "else", "end", "file", "for", "function",
    "goto", "if", "in", "label", "mod", "nil", "not", "of", "or", "packed", "procedure", "program", "record",
    "repeat", "set", "then", "to", "type", "until", "var", "while", "with", "uses", "unit", "interface",
    "implementation", "module", "import", "export", "from", "pointer", "class", "true", "false", "model",
    "equation", "parameter", "real",
];
const FORTRAN_KW: &[&str] = &[
    "program", "end", "subroutine", "function", "call", "do", "if", "then", "else", "endif", "enddo", "integer",
    "real", "character", "logical", "implicit", "none", "module", "use", "contains", "return", "stop", "print",
    "write", "read", "allocate", "deallocate", "parameter", "dimension", "intent", "in", "out", "inout",
];
const ADA_KW: &[&str] = &[
    "begin", "end", "procedure", "function", "is", "if", "then", "else", "elsif", "loop", "while", "for", "in",
    "out", "return", "package", "body", "type", "record", "null", "declare", "exception", "when", "others", "with",
    "use", "case", "new", "array", "of", "range", "constant", "and", "or", "not", "signal", "process", "entity",
    "architecture", "port", "map",
];
const VB_KW: &[&str] = &[
    "dim", "as", "if", "then", "else", "elseif", "end", "sub", "function", "return", "for", "next", "each", "in",
    "while", "do", "loop", "class", "module", "public", "private", "protected", "shared", "new", "nothing", "true",
    "false", "and", "or", "not", "imports", "namespace", "string", "integer", "boolean", "byval", "byref",
    "select", "case", "try", "catch", "finally", "property", "get", "set", "me", "local", "global", "type",
    "method", "field", "wend", "print",
];
const BAT_KW: &[&str] = &[
    "echo", "set", "if", "else", "goto", "call", "exit", "for", "in", "do", "not", "exist", "errorlevel", "pause",
    "cls", "setlocal", "endlocal", "off", "on", "shift", "start", "defined",
];
const APPLESCRIPT_KW: &[&str] = &[
    "tell", "end", "set", "to", "if", "then", "else", "repeat", "return", "on", "property", "of", "get", "the",
    "with", "times", "try", "error", "application", "display", "dialog", "my", "and", "or", "not",
];
const CMAKE_KW: &[&str] = &[
    "add_executable", "add_library", "target_link_libraries", "target_include_directories", "set", "if", "else",
    "elseif", "endif", "foreach", "endforeach", "function", "endfunction", "project", "cmake_minimum_required",
    "include_directories", "find_package", "message", "option", "install", "add_subdirectory", "include",
];
const DOCKER_KW: &[&str] = &[
    "FROM", "RUN", "CMD", "COPY", "ADD", "ENV", "EXPOSE", "WORKDIR", "ENTRYPOINT", "ARG", "LABEL", "USER",
    "VOLUME", "HEALTHCHECK", "SHELL", "AS", "ONBUILD", "STOPSIGNAL",
];
const YAML_KW: &[&str] = &["true", "false", "null", "yes", "no", "on", "off", "True", "False", "Null"];
const CONF_KW: &[&str] = &[
    "true", "false", "deb", "deb-src", "server", "location", "listen", "include", "allow", "deny", "acl",
    "http_access", "resource", "variable", "module", "provider", "output", "Package", "Version", "Depends",
];
const TCL_KW: &[&str] = &[
    "proc", "set", "if", "else", "elseif", "for", "foreach", "while", "return", "puts", "expr", "global",
    "namespace", "switch", "break", "continue", "catch", "list", "lappend",
];
const SMALLTALK_KW: &[&str] = &["self", "super", "nil", "true", "false", "thisContext", "new"];
const PROLOG_KW: &[&str] =
    &["is", "not", "fail", "true", "false", "halt", "write", "nl", "assert", "retract", "findall", "member", "append"];
const MATLAB_KW: &[&str] = &[
    "function", "end", "if", "else", "elseif", "for", "while", "return", "switch", "case", "otherwise", "break",
    "continue", "global", "persistent",
];
const PS_POST_KW: &[&str] = &[
    "def", "begin", "end", "dup", "exch", "pop", "moveto", "lineto", "stroke", "fill", "showpage", "setgray",
    "newpath",
];
const VIM_KW: &[&str] = &[
    "let", "set", "if", "else", "elseif", "endif", "function", "endfunction", "call", "for", "endfor", "while",
    "endwhile", "return", "map", "nnoremap", "inoremap", "noremap", "syntax", "autocmd", "augroup", "command",
];
const ASM_KW: &[&str] = &[
    "mov", "push", "pop", "call", "ret", "jmp", "je", "jne", "jz", "jnz", "cmp", "add", "sub", "mul", "div", "inc",
    "dec", "and", "or", "xor", "not", "lea", "int", "section", "global", "db", "dw", "dd", "resb", "syscall",
    "nop", "shl", "shr", "test", "dat", "spl", "slt", "djn",
];
const LLVM_KW: &[&str] = &[
    "define", "declare", "ret", "br", "call", "load", "store", "alloca", "add", "sub", "mul", "icmp", "fcmp",
    "phi", "getelementptr", "global", "private", "internal", "i1", "i8", "i32", "i64", "void", "label", "type",
];
const PROTO_KW: &[&str] = &[
    "syntax", "package", "import", "option", "message", "enum", "service", "rpc", "returns", "repeated",
    "optional", "required", "oneof", "map", "reserved", "extend",
];
const PROTO_TY: &[&str] =
    &["int32", "int64", "uint32", "uint64", "string", "bool", "bytes", "double", "float", "sint32", "fixed32"];
const GQL_KW: &[&str] = &[
    "query", "mutation", "subscription", "fragment", "on", "type", "input", "enum", "interface", "schema", "extend",
    "scalar", "union", "implements",
];
const GQL_TY: &[&str] = &["String", "Int", "Float", "Boolean", "ID"];
const GLSL_TY: &[&str] = &[
    "vec2", "vec3", "vec4", "mat2", "mat3", "mat4", "float", "int", "bool", "void", "sampler2D", "uniform",
    "varying", "attribute", "in", "out", "precision", "highp", "mediump", "lowp",
];
const PLOT_KW: &[&str] =
    &["plot", "splot", "set", "unset", "replot", "using", "with", "lines", "points", "title", "for", "if", "else"];
const MAKE_KW: &[&str] =
    &["ifeq", "ifneq", "ifdef", "ifndef", "else", "endif", "include", "define", "endef", "export", "override"];
const ABAP_KW: &[&str] = &[
    "data", "type", "types", "begin", "end", "of", "if", "else", "endif", "loop", "at", "endloop", "select",
    "from", "into", "where", "write", "report", "form", "endform", "perform", "method", "endmethod", "class",
    "endclass", "call", "function", "exporting", "importing", "value", "table", "like", "do", "enddo",
];
const AHK_KW: &[&str] = &[
    "if", "else", "loop", "return", "send", "msgbox", "run", "sleep", "global", "local", "static", "while", "gosub",
    "goto", "exitapp",
];
const TEMPLATE_KW: &[&str] =
    &["if", "else", "each", "for", "in", "unless", "case", "when", "block", "extends", "include", "mixin", "end"];
const PO_KW: &[&str] = &["msgid", "msgstr", "msgctxt", "msgid_plural"];
const GHERKIN_KW: &[&str] =
    &["Feature", "Scenario", "Given", "When", "Then", "And", "But", "Background", "Examples", "Outline"];
const GROFF_KW: &[&str] = &["TH", "SH", "PP", "B", "I", "TP", "BR", "IR", "SS"];
const GENERIC_KW: &[&str] = &[
    "if", "else", "elif", "elseif", "then", "end", "for", "foreach", "while", "do", "return", "function", "def",
    "class", "import", "export", "module", "let", "var", "const", "true", "false", "null", "nil", "and", "or",
    "not", "in", "new", "this", "self", "try", "catch", "finally", "throw", "case", "switch", "break", "continue",
    "public", "private", "static", "void",
];

const Q2: &[char] = &['"', '\''];
const Q3: &[char] = &['"', '\'', '`'];
const QD: &[char] = &['"'];
const QS: &[char] = &['\''];
const NO_Q: &[char] = &[];
const C_BLOCK: &[(&str, &str, Tok)] = &[("/*", "*/", Tok::Comment)];
const PY_BLOCK: &[(&str, &str, Tok)] = &[("\"\"\"", "\"\"\"", Tok::Str), ("'''", "'''", Tok::Str)];
const LUA_BLOCK: &[(&str, &str, Tok)] = &[("--[[", "]]", Tok::Comment), ("[[", "]]", Tok::Str)];
const HS_BLOCK: &[(&str, &str, Tok)] = &[("{-", "-}", Tok::Comment)];
const ML_BLOCK: &[(&str, &str, Tok)] = &[("(*", "*)", Tok::Comment)];
const PASCAL_BLOCK: &[(&str, &str, Tok)] = &[("(*", "*)", Tok::Comment), ("{", "}", Tok::Comment)];
const RB_BLOCK: &[(&str, &str, Tok)] = &[("=begin", "=end", Tok::Comment)];
const COFFEE_BLOCK: &[(&str, &str, Tok)] = &[("###", "###", Tok::Comment)];
const PS_BLOCK: &[(&str, &str, Tok)] = &[("<#", "#>", Tok::Comment)];
const NOBLOCK: &[(&str, &str, Tok)] = &[];
const ST_BLOCK: &[(&str, &str, Tok)] = &[("\"", "\"", Tok::Comment)];
const TEMPLATE_BLOCK: &[(&str, &str, Tok)] = &[
    ("<!--", "-->", Tok::Comment),
    ("<%--", "--%>", Tok::Comment),
    ("{#", "#}", Tok::Comment),
    ("{*", "*}", Tok::Comment),
    ("(:", ":)", Tok::Comment),
];

const fn generic(
    line_comments: &'static [&'static str],
    blocks: &'static [(&'static str, &'static str, Tok)],
    quotes: &'static [char],
    keywords: &'static [&'static str],
    types: &'static [&'static str],
) -> Spec {
    Spec {
        kind: Kind::Generic,
        line_comments,
        blocks,
        quotes,
        keywords,
        types,
        case_insensitive: false,
        meta_prefix: None,
        keys: false,
        backslash_words: false,
        dollar_vars: false,
    }
}

const fn of_kind(kind: Kind) -> Spec {
    let mut s = generic(NONE, NOBLOCK, Q2, NONE, NONE);
    s.kind = kind;
    s
}
const fn ci(mut s: Spec) -> Spec {
    s.case_insensitive = true;
    s
}
const fn meta(mut s: Spec, c: char) -> Spec {
    s.meta_prefix = Some(c);
    s
}
const fn keys(mut s: Spec) -> Spec {
    s.keys = true;
    s
}
const fn dollars(mut s: Spec) -> Spec {
    s.dollar_vars = true;
    s
}

/// Every language name and alias the code blocks understand.
#[cfg_attr(not(test), allow(dead_code))]
pub const LANGUAGES: &[&str] = &[
    // The supported-languages list
    "cucumber", "abap", "ada", "ahk", "apacheconf", "applescript", "as", "as3", "asy", "bash", "bat", "befunge",
    "blitzmax", "boo", "brainfuck", "c", "cfm", "cheetah", "cl", "clojure", "cmake", "coffeescript", "console",
    "control", "cpp", "csharp", "css", "cython", "d", "delphi", "diff", "dpatch", "duel", "dylan", "erb", "erl",
    "erlang", "evoque", "factor", "felix", "fortran", "gas", "genshi", "gitignore", "glsl", "gnuplot", "go",
    "groff", "haml", "haskell", "html", "hx", "hybris", "ini", "io", "ioke", "irc", "jade", "java", "js", "jsp",
    "lhs", "llvm", "logtalk", "lua", "make", "mako", "maql", "mason", "markdown", "modelica", "modula2", "moocode",
    "mupad", "mxml", "myghty", "nasm", "newspeak", "objdump", "objectivec", "objectivej", "ocaml", "ooc", "perl",
    "php", "postscript", "pot", "pov", "prolog", "properties", "protobuf", "py3tb", "pytb", "python", "r", "rb",
    "rconsole", "rebol", "redcode", "rhtml", "rst", "sass", "scala", "scaml", "scheme", "scss", "smalltalk",
    "smarty", "sourceslist", "splus", "sql", "sqlite3", "squidconf", "ssp", "tcl", "tcsh", "tex", "text", "v",
    "vala", "vbnet", "velocity", "vim", "xml", "xquery", "xslt", "yaml",
    // Common aliases and modern languages
    "javascript", "jsx", "typescript", "ts", "tsx", "json", "jsonc", "rust", "rs", "swift", "kotlin", "kt",
    "dart", "py", "python3", "ruby", "sh", "shell", "zsh", "fish", "powershell", "ps1", "c++", "cc", "h", "hpp",
    "cs", "c#", "fsharp", "golang", "objc", "objective-c", "md", "yml", "toml", "dockerfile", "docker",
    "makefile", "graphql", "gql", "vue", "svelte", "less", "lisp", "elisp", "elixir", "groovy", "gradle",
    "matlab", "octave", "julia", "nim", "zig", "solidity", "latex", "plaintext", "txt", "nginx", "terraform",
    "hcl", "verilog", "vhdl", "asm", "x86asm", "csv", "pascal", "vb", "batch", "cmd", "coffee", "ml", "pug",
    "gherkin", "xhtml", "svg", "patch",
];

/// Highlighting rules for a code block's language (case-insensitive).
pub fn spec(lang: &str) -> Option<Spec> {
    let l = lang.trim().to_lowercase();
    let l = l.split(|c: char| c.is_whitespace() || c == '{' || c == ',').next().unwrap_or("");
    let s = match l {
        "" => return None,
        // C family
        "c" | "h" => meta(generic(&["//"], C_BLOCK, Q2, C_KW, C_TY), '#'),
        "cpp" | "c++" | "cc" | "hpp" | "cxx" | "arduino" => meta(generic(&["//"], C_BLOCK, Q2, CPP_KW, CPP_TY), '#'),
        "objectivec" | "objc" | "objective-c" => meta(generic(&["//"], C_BLOCK, Q2, CPP_KW, OBJC_TY), '#'),
        "objectivej" => meta(generic(&["//"], C_BLOCK, Q2, JS_KW, OBJC_TY), '@'),
        "csharp" | "cs" | "c#" => meta(generic(&["//"], C_BLOCK, Q2, CS_KW, CS_TY), '#'),
        "java" | "groovy" | "gradle" => meta(generic(&["//"], C_BLOCK, Q2, JAVA_KW, JAVA_TY), '@'),
        "scala" => meta(generic(&["//"], C_BLOCK, Q2, SCALA_KW, JAVA_TY), '@'),
        "kotlin" | "kt" => meta(generic(&["//"], C_BLOCK, Q2, KOTLIN_KW, KOTLIN_TY), '@'),
        "dart" => meta(generic(&["//"], C_BLOCK, Q2, DART_KW, DART_TY), '@'),
        "swift" => meta(generic(&["//"], C_BLOCK, Q2, SWIFT_KW, SWIFT_TY), '@'),
        "js" | "javascript" | "jsx" | "mjs" | "cjs" | "duel" | "evoque" => generic(&["//"], C_BLOCK, Q3, JS_KW, JS_TY),
        "coffeescript" | "coffee" => generic(&["#"], COFFEE_BLOCK, Q3, JS_KW, JS_TY),
        "ts" | "typescript" | "tsx" => meta(generic(&["//"], C_BLOCK, Q3, TS_KW, TS_TY), '@'),
        "as" | "as3" | "actionscript" | "hx" | "haxe" => generic(&["//"], C_BLOCK, Q2, JS_KW, NONE),
        "vala" | "ooc" | "felix" | "flx" | "hybris" | "d" | "pov" | "asy" | "io" | "mupad" | "v" | "verilog"
        | "solidity" | "zig" | "dylan" => meta(generic(&["//"], C_BLOCK, Q2, CPP_KW, C_TY), '#'),
        "glsl" | "hlsl" => meta(generic(&["//"], C_BLOCK, Q2, C_KW, GLSL_TY), '#'),
        "nim" => generic(&["#"], NOBLOCK, Q2, GENERIC_KW, NONE),
        "go" | "golang" => generic(&["//"], C_BLOCK, Q3, GO_KW, GO_TY),
        "rust" | "rs" => meta(generic(&["//"], C_BLOCK, QD, RUST_KW, RUST_TY), '#'),
        "php" => dollars(generic(&["//", "#"], C_BLOCK, Q2, PHP_KW, NONE)),
        "protobuf" | "proto" => generic(&["//"], C_BLOCK, Q2, PROTO_KW, PROTO_TY),
        "graphql" | "gql" => generic(&["#"], NOBLOCK, Q2, GQL_KW, GQL_TY),
        "json" | "jsonc" | "json5" => keys(generic(&["//"], C_BLOCK, QD, &["true", "false", "null"], NONE)),
        // Hash-comment scripting
        "python" | "py" | "python3" | "cython" | "pyx" | "boo" => meta(generic(&["#"], PY_BLOCK, Q2, PY_KW, PY_TY), '@'),
        "rb" | "ruby" | "rake" | "gemspec" | "duby" => generic(&["#"], RB_BLOCK, Q2, RB_KW, NONE),
        "perl" | "pl" | "pm" | "perl6" | "raku" => dollars(generic(&["#"], NOBLOCK, Q2, PERL_KW, NONE)),
        "bash" | "sh" | "shell" | "zsh" | "ksh" | "fish" | "tcsh" | "csh" | "ebuild" => {
            dollars(generic(&["#"], NOBLOCK, Q3, SH_KW, NONE))
        }
        "powershell" | "ps1" | "pwsh" => dollars(ci(generic(&["#"], PS_BLOCK, Q2, PS_KW, NONE))),
        "r" | "splus" => generic(&["#"], NOBLOCK, Q2, R_KW, NONE),
        "julia" | "elixir" | "ex" | "exs" => generic(&["#"], NOBLOCK, Q2, JULIA_KW, NONE),
        "tcl" => dollars(generic(&["#"], NOBLOCK, QD, TCL_KW, NONE)),
        "make" | "makefile" | "mak" | "gnumakefile" => dollars(generic(&["#"], NOBLOCK, Q2, MAKE_KW, NONE)),
        "cmake" => ci(generic(&["#"], NOBLOCK, QD, CMAKE_KW, NONE)),
        "dockerfile" | "docker" => generic(&["#"], NOBLOCK, Q2, DOCKER_KW, NONE),
        "yaml" | "yml" => keys(generic(&["#"], NOBLOCK, Q2, YAML_KW, NONE)),
        "toml" | "ini" | "cfg" | "properties" | "conf" | "editorconfig" => {
            keys(generic(&["#", ";", "!"], NOBLOCK, Q2, &["true", "false"], NONE))
        }
        "apacheconf" | "squidconf" | "nginx" | "sourceslist" | "control" | "gitignore" | "terraform" | "hcl" => {
            keys(generic(&["#"], NOBLOCK, Q2, CONF_KW, NONE))
        }
        "gnuplot" => generic(&["#"], NOBLOCK, Q2, PLOT_KW, NONE),
        "pot" | "po" => generic(&["#"], NOBLOCK, QD, PO_KW, NONE),
        "cucumber" | "gherkin" | "feature" => generic(&["#"], NOBLOCK, QD, GHERKIN_KW, NONE),
        // SQL
        "sql" | "sqlite3" | "mysql" | "postgresql" | "psql" | "plsql" | "maql" => {
            ci(generic(&["--", "#"], C_BLOCK, Q2, SQL_KW, SQL_TY))
        }
        // Double-dash comments
        "lua" | "wlua" => generic(&["--"], LUA_BLOCK, Q2, LUA_KW, NONE),
        "haskell" | "hs" | "lhs" => generic(&["--"], HS_BLOCK, QD, HS_KW, HS_TY),
        "ada" | "adb" | "ads" | "vhdl" => ci(generic(&["--"], NOBLOCK, QD, ADA_KW, NONE)),
        "applescript" => generic(&["--", "#"], ML_BLOCK, QD, APPLESCRIPT_KW, NONE),
        "moocode" | "moo" => generic(&["//"], NOBLOCK, QD, GENERIC_KW, NONE),
        // ML / Pascal / Modula
        "ocaml" | "ml" | "sml" | "fsharp" | "fs" => generic(&["//"], ML_BLOCK, QD, ML_KW, NONE),
        "delphi" | "pascal" | "pas" | "modula2" | "modula-2" | "modelica" => {
            ci(generic(&["//"], PASCAL_BLOCK, Q2, PASCAL_KW, NONE))
        }
        // Lisps and friends
        "cl" | "lisp" | "elisp" | "emacs-lisp" | "clojure" | "clj" | "cljs" | "scheme" | "scm" | "rebol" | "ioke" => {
            generic(&[";"], NOBLOCK, QD, LISP_KW, NONE)
        }
        "factor" => generic(&["! "], NOBLOCK, QD, LISP_KW, NONE),
        "newspeak" => generic(NONE, ST_BLOCK, QS, SMALLTALK_KW, NONE),
        // Percent comments
        "erlang" | "erl" | "hrl" => generic(&["%"], NOBLOCK, Q2, ERL_KW, NONE),
        "prolog" | "logtalk" | "lgt" => generic(&["%"], C_BLOCK, Q2, PROLOG_KW, NONE),
        "postscript" | "ps" | "eps" => generic(&["%"], NOBLOCK, &['('], PS_POST_KW, NONE),
        "matlab" | "octave" => generic(&["%"], NOBLOCK, Q2, MATLAB_KW, NONE),
        "tex" | "latex" | "aux" | "toc" => {
            let mut s = generic(&["%"], NOBLOCK, NO_Q, NONE, NONE);
            s.backslash_words = true;
            s
        }
        // Other comment styles
        "fortran" | "f" | "f90" => ci(generic(&["!"], NOBLOCK, Q2, FORTRAN_KW, NONE)),
        "vbnet" | "vb" | "visualbasic" | "bas" | "blitzmax" | "bmx" => {
            ci(generic(&["'", "rem "], NOBLOCK, QD, VB_KW, NONE))
        }
        "bat" | "batch" | "cmd" => ci(generic(&["rem ", "::", "@rem "], NOBLOCK, QD, BAT_KW, NONE)),
        "vim" | "vimrc" | "viml" => generic(&["\""], NOBLOCK, QS, VIM_KW, NONE),
        "smalltalk" | "st" => generic(NONE, ST_BLOCK, QS, SMALLTALK_KW, NONE),
        "nasm" | "asm" | "assembly" | "x86asm" | "gas" | "redcode" | "objdump" => {
            ci(generic(&[";", "#", "//"], C_BLOCK, Q2, ASM_KW, NONE))
        }
        "llvm" | "ll" => generic(&[";"], NOBLOCK, QD, LLVM_KW, NONE),
        "ahk" | "autohotkey" => ci(generic(&[";"], C_BLOCK, QD, AHK_KW, NONE)),
        "abap" => ci(generic(&["\"", "* "], NOBLOCK, QS, ABAP_KW, NONE)),
        "groff" | "man" | "roff" => generic(&[".\\\"", "\\\""], NOBLOCK, NO_Q, GROFF_KW, NONE),
        "befunge" | "brainfuck" | "bf" => of_kind(Kind::Plain),
        // Markup and templates
        "html" | "htm" | "xhtml" | "xml" | "xsl" | "xslt" | "svg" | "rss" | "mxml" | "vue" | "svelte" | "jsp"
        | "erb" | "rhtml" | "genshi" | "kid" | "mako" | "mason" | "myghty" | "cheetah" | "smarty" | "velocity"
        | "ssp" | "cfm" | "xquery" | "xqy" | "plist" => {
            let mut s = of_kind(Kind::Markup);
            s.blocks = TEMPLATE_BLOCK;
            s
        }
        "haml" | "scaml" | "jade" | "pug" => generic(&["-#", "//"], NOBLOCK, Q2, TEMPLATE_KW, NONE),
        "css" | "scss" | "sass" | "less" => of_kind(Kind::Css),
        // Line-based
        "diff" | "patch" | "dpatch" | "darcspatch" => of_kind(Kind::Diff),
        "console" | "shell-session" | "rconsole" | "irc" | "py3tb" | "pytb" => of_kind(Kind::Console),
        "markdown" | "md" | "rst" | "rest" | "text" | "txt" | "plaintext" | "plain" | "csv" | "regex" => {
            of_kind(Kind::Plain)
        }
        _ => return None,
    };
    Some(s)
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Splits one line of code into coloured pieces (byte ranges covering the line).
pub fn line(spec: &Spec, line: &str, st: &mut State) -> Vec<(Range<usize>, Tok)> {
    let mut out: Vec<(Range<usize>, Tok)> = match spec.kind {
        Kind::Plain => vec![(0..line.len(), Tok::Plain)],
        Kind::Diff => vec![(0..line.len(), diff_tok(line))],
        Kind::Console => console_line(line),
        Kind::Markup => markup_line(spec, line, st),
        Kind::Css => css_line(line, st),
        Kind::Generic => generic_line(spec, line, st),
    };
    out.retain(|(r, _)| !r.is_empty());
    // Merge neighbours of the same colour.
    let mut merged: Vec<(Range<usize>, Tok)> = Vec::with_capacity(out.len());
    for (r, t) in out {
        match merged.last_mut() {
            Some(last) if last.1 == t && last.0.end == r.start => last.0.end = r.end,
            _ => merged.push((r, t)),
        }
    }
    merged
}

fn diff_tok(line: &str) -> Tok {
    if line.starts_with("+++") || line.starts_with("---") || line.starts_with("diff ") || line.starts_with("index ") {
        Tok::Keyword
    } else if line.starts_with('+') || line.starts_with('>') {
        Tok::Added
    } else if line.starts_with('-') || line.starts_with('<') {
        Tok::Removed
    } else if line.starts_with("@@") {
        Tok::Meta
    } else {
        Tok::Plain
    }
}

fn console_line(line: &str) -> Vec<(Range<usize>, Tok)> {
    for p in ["$ ", "# ", "> ", ">>> ", "... ", "sqlite> ", "PS> ", "% "] {
        if line.starts_with(p) {
            return vec![(0..p.len(), Tok::Meta), (p.len()..line.len(), Tok::Plain)];
        }
    }
    let t = if line.starts_with("Traceback") || line.contains("Error") { Tok::Removed } else { Tok::Comment };
    vec![(0..line.len(), t)]
}

fn generic_line(spec: &Spec, line: &str, st: &mut State) -> Vec<(Range<usize>, Tok)> {
    let mut out: Vec<(Range<usize>, Tok)> = Vec::new();
    let lower;
    let hay = if spec.case_insensitive {
        lower = line.to_lowercase();
        if lower.len() == line.len() { lower.as_str() } else { line }
    } else {
        line
    };
    let mut i = 0;

    // Preprocessor lines (#include, #define…) in the C family.
    if st.block.is_none() && spec.meta_prefix == Some('#') && line.trim_start().starts_with('#') {
        return vec![(0..line.len(), Tok::Meta)];
    }
    // `[section]` and `key:` / `key =` lines.
    if spec.keys && st.block.is_none() {
        let t = line.trim_start();
        let indent = line.len() - t.len();
        if t.starts_with('[') && t.ends_with(']') {
            return vec![(0..line.len(), Tok::Keyword)];
        }
        let item = t.strip_prefix("- ").unwrap_or(t);
        let off = indent + (t.len() - item.len());
        let commented = spec.line_comments.iter().any(|c| item.starts_with(c));
        if let Some(k) = item.find([':', '=']) {
            let key = &item[..k];
            if k > 0 && !commented && !key.contains(['"', '\'', '{', '[', '#', ';']) {
                out.push((0..off, Tok::Plain));
                out.push((off..off + k, Tok::Attr));
                i = off + k;
            }
        }
    }

    while i < line.len() {
        let rest = &line[i..];
        let hrest = &hay[i..];
        // Inside a block comment / multi-line string.
        if let Some(k) = st.block {
            let (_, close, tok) = spec.blocks[k];
            match rest.find(close) {
                Some(j) => {
                    out.push((i..i + j + close.len(), tok));
                    i += j + close.len();
                    st.block = None;
                    continue;
                }
                None => {
                    out.push((i..line.len(), tok));
                    return out;
                }
            }
        }
        // Block openers.
        if let Some((k, &(open, close, tok))) = spec.blocks.iter().enumerate().find(|(_, b)| rest.starts_with(b.0)) {
            match rest[open.len()..].find(close) {
                Some(j) => {
                    let end = i + open.len() + j + close.len();
                    out.push((i..end, tok));
                    i = end;
                    continue;
                }
                None => {
                    out.push((i..line.len(), tok));
                    st.block = Some(k);
                    return out;
                }
            }
        }
        // Line comments ("rem " style ones must start a word).
        if let Some(c) = spec.line_comments.iter().find(|c| hrest.starts_with(**c)) {
            let wordy = c.chars().next().is_some_and(char::is_alphabetic);
            let at_word_start = i == 0 || line[..i].ends_with([' ', '\t']);
            if !wordy || at_word_start {
                out.push((i..line.len(), Tok::Comment));
                return out;
            }
        }
        let c = rest.chars().next().unwrap();
        // Strings.
        if spec.quotes.contains(&c) {
            let close = if c == '(' { ')' } else { c };
            let mut j = rest.len();
            let mut esc = false;
            for (k, ch) in rest.char_indices().skip(1) {
                if esc {
                    esc = false;
                } else if ch == '\\' {
                    esc = true;
                } else if ch == close {
                    j = k + ch.len_utf8();
                    break;
                }
            }
            let tok = if spec.keys && rest[j..].trim_start().starts_with(':') { Tok::Attr } else { Tok::Str };
            out.push((i..i + j, tok));
            i += j;
            continue;
        }
        let prev_ident = line[..i].chars().next_back().is_some_and(is_ident);
        // Numbers.
        if c.is_ascii_digit() && !prev_ident {
            let n = rest
                .char_indices()
                .find(|&(_, ch)| !(ch.is_ascii_hexdigit() || matches!(ch, '.' | 'x' | 'X' | '_' | 'o')))
                .map(|(k, _)| k)
                .unwrap_or(rest.len());
            out.push((i..i + n, Tok::Number));
            i += n;
            continue;
        }
        // $variables, \commands, @decorators.
        let sigil = (spec.dollar_vars && c == '$')
            || (spec.backslash_words && c == '\\')
            || (spec.meta_prefix == Some('@') && c == '@');
        if sigil {
            let n = 1 + rest[1..].find(|ch: char| !is_ident(ch)).unwrap_or(rest.len() - 1);
            let tok = match c {
                '$' => Tok::Attr,
                '\\' => Tok::Keyword,
                _ => Tok::Meta,
            };
            out.push((i..i + n, tok));
            i += n;
            continue;
        }
        // Words: keywords, types, function calls.
        if is_ident(c) {
            let n = rest
                .char_indices()
                .find(|&(_, ch)| !(is_ident(ch) || ch == '?' || ch == '*'))
                .map(|(k, _)| k)
                .unwrap_or(rest.len());
            let w = &hrest[..n];
            let tok = if spec.keywords.contains(&w) {
                Tok::Keyword
            } else if spec.types.contains(&w) {
                Tok::Type
            } else if rest[n..].starts_with('(') {
                Tok::Attr
            } else {
                Tok::Plain
            };
            out.push((i..i + n, tok));
            i += n;
            continue;
        }
        out.push((i..i + c.len_utf8(), Tok::Plain));
        i += c.len_utf8();
    }
    out
}

fn markup_line(spec: &Spec, line: &str, st: &mut State) -> Vec<(Range<usize>, Tok)> {
    let mut out: Vec<(Range<usize>, Tok)> = Vec::new();
    let mut i = 0;
    while i < line.len() {
        let rest = &line[i..];
        if let Some(k) = st.block {
            let close = spec.blocks[k].1;
            match rest.find(close) {
                Some(j) => {
                    out.push((i..i + j + close.len(), Tok::Comment));
                    i += j + close.len();
                    st.block = None;
                    continue;
                }
                None => {
                    out.push((i..line.len(), Tok::Comment));
                    return out;
                }
            }
        }
        if let Some((k, &(open, close, _))) = spec.blocks.iter().enumerate().find(|(_, b)| rest.starts_with(b.0)) {
            match rest[open.len()..].find(close) {
                Some(j) => {
                    let end = i + open.len() + j + close.len();
                    out.push((i..end, Tok::Comment));
                    i = end;
                    continue;
                }
                None => {
                    out.push((i..line.len(), Tok::Comment));
                    st.block = Some(k);
                    return out;
                }
            }
        }
        let c = rest.chars().next().unwrap();
        if st.in_tag {
            if c == '>' || rest.starts_with("/>") || rest.starts_with("?>") || rest.starts_with("%>") {
                let n = if c == '>' { 1 } else { 2 };
                out.push((i..i + n, Tok::Tag));
                i += n;
                st.in_tag = false;
            } else if c == '"' || c == '\'' {
                let j = rest[1..].find(c).map(|j| j + 2).unwrap_or(rest.len());
                out.push((i..i + j, Tok::Str));
                i += j;
            } else if is_ident(c) || matches!(c, '-' | ':' | '@') {
                let n = rest
                    .find(|ch: char| !(is_ident(ch) || matches!(ch, '-' | ':' | '.' | '@')))
                    .unwrap_or(rest.len())
                    .max(c.len_utf8());
                out.push((i..i + n, Tok::Attr));
                i += n;
            } else {
                out.push((i..i + c.len_utf8(), Tok::Plain));
                i += c.len_utf8();
            }
            continue;
        }
        if c == '<' {
            let special = rest.starts_with("<?") || rest.starts_with("<!") || rest.starts_with("<%");
            let open = if special || rest.starts_with("</") { 2 } else { 1 };
            let n = rest[open..]
                .find(|ch: char| !(is_ident(ch) || matches!(ch, '-' | ':' | '.')))
                .unwrap_or(rest.len() - open);
            out.push((i..i + open + n, if special { Tok::Meta } else { Tok::Tag }));
            i += open + n;
            st.in_tag = true;
            continue;
        }
        if c == '&' {
            if let Some(j) = rest.find(';').filter(|&j| j < 10) {
                out.push((i..i + j + 1, Tok::Number));
                i += j + 1;
                continue;
            }
        }
        if rest.starts_with("{{") || rest.starts_with("${") {
            let j = rest.find('}').map(|j| if rest[j..].starts_with("}}") { j + 2 } else { j + 1 }).unwrap_or(rest.len());
            out.push((i..i + j, Tok::Meta));
            i += j;
            continue;
        }
        let n = match rest[c.len_utf8()..].find(['<', '&', '{', '$']) {
            Some(n) => n + c.len_utf8(),
            None => rest.len(),
        };
        out.push((i..i + n, Tok::Plain));
        i += n;
    }
    out
}

fn css_line(line: &str, st: &mut State) -> Vec<(Range<usize>, Tok)> {
    let mut out: Vec<(Range<usize>, Tok)> = Vec::new();
    let mut i = 0;
    let mut in_value = false;
    while i < line.len() {
        let rest = &line[i..];
        if st.block.is_some() {
            match rest.find("*/") {
                Some(j) => {
                    out.push((i..i + j + 2, Tok::Comment));
                    i += j + 2;
                    st.block = None;
                    continue;
                }
                None => {
                    out.push((i..line.len(), Tok::Comment));
                    return out;
                }
            }
        }
        if rest.starts_with("/*") {
            st.block = Some(0);
            continue;
        }
        if rest.starts_with("//") {
            out.push((i..line.len(), Tok::Comment));
            return out;
        }
        let c = rest.chars().next().unwrap();
        let (n, tok) = match c {
            '{' => {
                st.css_depth += 1;
                in_value = false;
                (1, Tok::Plain)
            }
            '}' => {
                st.css_depth = st.css_depth.saturating_sub(1);
                in_value = false;
                (1, Tok::Plain)
            }
            ':' if st.css_depth > 0 && !in_value => {
                in_value = true;
                (1, Tok::Plain)
            }
            ';' => {
                in_value = false;
                (1, Tok::Plain)
            }
            '"' | '\'' => (rest[1..].find(c).map(|j| j + 2).unwrap_or(rest.len()), Tok::Str),
            '@' | '$' => {
                let n = 1 + rest[1..].find(|ch: char| !(is_ident(ch) || ch == '-')).unwrap_or(rest.len() - 1);
                (n, if c == '@' { Tok::Keyword } else { Tok::Attr })
            }
            '#' if in_value => {
                (1 + rest[1..].find(|ch: char| !ch.is_ascii_hexdigit()).unwrap_or(rest.len() - 1), Tok::Number)
            }
            _ if c.is_ascii_digit() && in_value => (
                rest.find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '.' || ch == '%')).unwrap_or(rest.len()),
                Tok::Number,
            ),
            _ if is_ident(c) || matches!(c, '-' | '.' | '#') => {
                let n = rest
                    .find(|ch: char| !(is_ident(ch) || matches!(ch, '-' | '.' | '#')))
                    .unwrap_or(rest.len())
                    .max(c.len_utf8());
                let tok = if in_value {
                    Tok::Type
                } else if st.css_depth > 0 && rest[n..].trim_start().starts_with(':') {
                    Tok::Attr
                } else {
                    Tok::Tag
                };
                (n, tok)
            }
            _ => (c.len_utf8(), Tok::Plain),
        };
        out.push((i..i + n, tok));
        i += n;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(lang: &str, src: &str) -> Vec<(String, Tok)> {
        let s = spec(lang).unwrap();
        let mut st = State::default();
        line(&s, src, &mut st).into_iter().map(|(r, t)| (src[r].to_string(), t)).collect()
    }

    #[test]
    fn every_listed_language_is_known() {
        for l in LANGUAGES {
            assert!(spec(l).is_some(), "{l} has no rules");
        }
    }

    #[test]
    fn pieces_cover_every_line() {
        let samples = [
            "fn main() { let x = 42; // hi",
            "def f(x): return 'a' # c",
            "<a href=\"x\">link &amp; more</a> {{ v }}",
            "a { color: #fff; margin: 0 2px; } /* c */",
            "SELECT * FROM t WHERE id = 1 -- x",
            "name: \"value\" # c",
            "echo $HOME && ls 'ü' \"中文\" ünï",
            "+added line",
            "{\"a\": [1, true]}",
            "\\section{Hi} % note",
            "unterminated \"string",
            "/* open block",
            "",
        ];
        for lang in LANGUAGES {
            let s = spec(lang).unwrap();
            for src in samples {
                let mut st = State::default();
                let parts = line(&s, src, &mut st);
                let mut at = 0;
                for (r, _) in &parts {
                    assert_eq!(r.start, at, "{lang}: gap in {src:?}");
                    assert!(src.is_char_boundary(r.end), "{lang}: split a character in {src:?}");
                    at = r.end;
                }
                assert_eq!(at, src.len(), "{lang}: pieces must cover {src:?}");
            }
        }
    }

    #[test]
    fn colours_the_basics() {
        assert!(kinds("rust", "fn x() // c").contains(&("fn".into(), Tok::Keyword)));
        assert!(kinds("rust", "fn x() // c").contains(&("// c".into(), Tok::Comment)));
        assert!(kinds("python", "s = 'hi'").contains(&("'hi'".into(), Tok::Str)));
        assert!(kinds("sql", "SELECT 1").contains(&("SELECT".into(), Tok::Keyword)));
        assert!(kinds("html", "<b>x</b>").contains(&("<b>".into(), Tok::Tag)));
        assert!(kinds("yaml", "name: x").contains(&("name".into(), Tok::Attr)));
        assert_eq!(kinds("diff", "-gone")[0].1, Tok::Removed);
    }
}

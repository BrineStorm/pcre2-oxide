//! Modifiers of pattern and subject lines. After the modifier tables in
//! pcre2test.c and `check_modifier()` and `decode_modifiers()` in
//! pcre2test_inc.h.

use crate::colour::Clr;
use pcre2_oxide::raw::config::{BSR_DEFAULT, MAX_NAME_SIZE, NEWLINE_DEFAULT};
use pcre2_oxide::raw::*;

use crate::command::NEWLINES;
use crate::input::is_space;
use crate::Session;

// Control bits. Some apply to compiling, some to matching, and some can be
// set on a pattern or on a subject line, so they are all distinct.

pub(crate) const CTL_AFTERTEXT: u32 = 0x0000_0001;
pub(crate) const CTL_ALLAFTERTEXT: u32 = 0x0000_0002;
pub(crate) const CTL_ALLCAPTURES: u32 = 0x0000_0004;
pub(crate) const CTL_ALLUSEDTEXT: u32 = 0x0000_0008;
pub(crate) const CTL_ALTGLOBAL: u32 = 0x0000_0010;
pub(crate) const CTL_BINCODE: u32 = 0x0000_0020;
pub(crate) const CTL_CALLOUT_CAPTURE: u32 = 0x0000_0040;
pub(crate) const CTL_CALLOUT_INFO: u32 = 0x0000_0080;
pub(crate) const CTL_CALLOUT_NONE: u32 = 0x0000_0100;
pub(crate) const CTL_DFA: u32 = 0x0000_0200;
pub(crate) const CTL_EXPAND: u32 = 0x0000_0400;
pub(crate) const CTL_FINDLIMITS: u32 = 0x0000_0800;
pub(crate) const CTL_FINDLIMITS_NOHEAP: u32 = 0x0000_1000;
pub(crate) const CTL_FULLBINCODE: u32 = 0x0000_2000;
pub(crate) const CTL_GETALL: u32 = 0x0000_4000;
pub(crate) const CTL_GLOBAL: u32 = 0x0000_8000;
pub(crate) const CTL_HEXPAT: u32 = 0x0001_0000;
pub(crate) const CTL_INFO: u32 = 0x0002_0000;
pub(crate) const CTL_JITFAST: u32 = 0x0004_0000;
pub(crate) const CTL_JITVERIFY: u32 = 0x0008_0000;
pub(crate) const CTL_MARK: u32 = 0x0010_0000;
pub(crate) const CTL_MEMORY: u32 = 0x0020_0000;
pub(crate) const CTL_NULLCONTEXT: u32 = 0x0040_0000;
pub(crate) const CTL_POSIX: u32 = 0x0080_0000;
pub(crate) const CTL_POSIX_NOSUB: u32 = 0x0100_0000;
pub(crate) const CTL_PUSH: u32 = 0x0200_0000;
pub(crate) const CTL_PUSHCOPY: u32 = 0x0400_0000;
pub(crate) const CTL_PUSHTABLESCOPY: u32 = 0x0800_0000;
pub(crate) const CTL_STARTCHAR: u32 = 0x1000_0000;
pub(crate) const CTL_USE_LENGTH: u32 = 0x2000_0000;
pub(crate) const CTL_UTF8_INPUT: u32 = 0x4000_0000;
pub(crate) const CTL_ZERO_TERMINATE: u32 = 0x8000_0000;

/// What the `debug` modifier sets.
pub(crate) const CTL_DEBUG: u32 = CTL_FULLBINCODE | CTL_INFO;

// The second control word.

pub(crate) const CTL2_SUBSTITUTE_CALLOUT: u32 = 0x0000_0001;
pub(crate) const CTL2_SUBSTITUTE_EXTENDED: u32 = 0x0000_0002;
pub(crate) const CTL2_SUBSTITUTE_LITERAL: u32 = 0x0000_0004;
pub(crate) const CTL2_SUBSTITUTE_MATCHED: u32 = 0x0000_0008;
pub(crate) const CTL2_SUBSTITUTE_OVERFLOW_LENGTH: u32 = 0x0000_0010;
pub(crate) const CTL2_SUBSTITUTE_REPLACEMENT_ONLY: u32 = 0x0000_0020;
pub(crate) const CTL2_SUBSTITUTE_UNKNOWN_UNSET: u32 = 0x0000_0040;
pub(crate) const CTL2_SUBSTITUTE_UNSET_EMPTY: u32 = 0x0000_0080;
pub(crate) const CTL2_SUBJECT_LITERAL: u32 = 0x0000_0100;
pub(crate) const CTL2_CALLOUT_NO_WHERE: u32 = 0x0000_0200;
pub(crate) const CTL2_CALLOUT_EXTRA: u32 = 0x0000_0400;
pub(crate) const CTL2_ALLVECTOR: u32 = 0x0000_0800;
pub(crate) const CTL2_NULL_PATTERN: u32 = 0x0000_1000;
pub(crate) const CTL2_NULL_SUBJECT: u32 = 0x0000_2000;
pub(crate) const CTL2_NULL_REPLACEMENT: u32 = 0x0000_4000;
pub(crate) const CTL2_FRAMESIZE: u32 = 0x0000_8000;
pub(crate) const CTL2_SUBSTITUTE_CASE_CALLOUT: u32 = 0x0001_0000;
pub(crate) const CTL2_NULL_SUBSTITUTE_MATCH_DATA: u32 = 0x0002_0000;
pub(crate) const CTL2_NULL_SUBSTITUTE_BUFFER: u32 = 0x0004_0000;
pub(crate) const CTL2_HEAPFRAMES_SIZE: u32 = 0x2000_0000;
/// A newline convention was set by a modifier.
pub(crate) const CTL2_NL_SET: u32 = 0x4000_0000;
/// A `\R` convention was set by a modifier.
pub(crate) const CTL2_BSR_SET: u32 = 0x8000_0000;

/// The controls that `#pop` and `#popcopy` refuse.
const NOTPOP_CONTROLS: u32 = CTL_HEXPAT
    | CTL_POSIX
    | CTL_POSIX_NOSUB
    | CTL_PUSH
    | CTL_PUSHCOPY
    | CTL_PUSHTABLESCOPY
    | CTL_USE_LENGTH;

/// The value of an unset `convert_type` or `convert_length`.
pub(crate) const CONVERT_UNSET: u32 = u32::MAX;
/// The value of an unset `posix_startend`, `callout_fail` or `callout_error`.
pub(crate) const CFORE_UNSET: u32 = u32::MAX;
pub(crate) const DEFAULT_OVECCOUNT: u32 = 15;
const LOCALESIZE: u32 = 32;
const REPLACE_MODSIZE: u32 = 100;
const SUBSTITUTE_SUBJECT_MODSIZE: u32 = 100;
/// The greatest count of `copy` or `get` numbers plus one.
pub(crate) const MAXCPYGET: usize = 10;
/// The room for the names of `copy` or `get`, each with a zero after it and
/// one more zero at the end.
pub(crate) const LENCPYGET: usize = 64;
pub(crate) const JIT_DEFAULT: u32 =
    PCRE2_JIT_COMPLETE | PCRE2_JIT_PARTIAL_SOFT | PCRE2_JIT_PARTIAL_HARD;

const PCRE2_EXTRA_ASCII_ALL: u32 =
    PCRE2_EXTRA_ASCII_BSD | PCRE2_EXTRA_ASCII_BSS | PCRE2_EXTRA_ASCII_BSW | PCRE2_EXTRA_ASCII_POSIX;

/// `convertlist` in pcre2test.c.
const CONVERT_TYPES: &[(&str, u32)] = &[
    ("glob", PCRE2_CONVERT_GLOB),
    ("glob_no_starstar", PCRE2_CONVERT_GLOB_NO_STARSTAR),
    (
        "glob_no_wild_separator",
        PCRE2_CONVERT_GLOB_NO_WILD_SEPARATOR,
    ),
    ("posix_basic", PCRE2_CONVERT_POSIX_BASIC),
    ("posix_extended", PCRE2_CONVERT_POSIX_EXTENDED),
    ("unset", CONVERT_UNSET),
];

/// The modifiers that can be given for a pattern and for a subject line.
#[derive(Debug, Clone, Default)]
pub(crate) struct SharedCtl {
    pub options: u32,
    pub control: u32,
    pub control2: u32,
    pub jitstack: u32,
    pub replacement: Option<Vec<u8>>,
    pub substitute_skip: u32,
    pub substitute_stop: u32,
}

/// The modifiers of a pattern, `patctl` in pcre2test.c.
#[derive(Debug, Clone)]
pub(crate) struct PatCtl {
    pub shared: SharedCtl,
    pub jit: u32,
    pub stackguard_test: u32,
    pub tables_id: u32,
    pub convert_type: u32,
    pub convert_length: u32,
    pub convert_glob_escape: u32,
    pub convert_glob_separator: u32,
    pub regerror_buffsize: i32,
    pub locale: Option<Vec<u8>>,
}

impl Default for PatCtl {
    /// `patctl_zero()`.
    fn default() -> Self {
        PatCtl {
            shared: SharedCtl::default(),
            jit: 0,
            stackguard_test: 0,
            tables_id: 0,
            convert_type: CONVERT_UNSET,
            convert_length: CONVERT_UNSET,
            convert_glob_escape: 0,
            convert_glob_separator: 0,
            regerror_buffsize: -1,
            locale: None,
        }
    }
}

/// The modifiers of a subject line, `datctl` in pcre2test.c.
#[derive(Debug, Clone)]
pub(crate) struct DatCtl {
    pub shared: SharedCtl,
    pub substitute_subject: Option<Vec<u8>>,
    pub startend: [u32; 2],
    pub cerror: [u32; 2],
    pub cfail: [u32; 2],
    pub callout_data: i32,
    /// Group numbers, ended by a negative value.
    pub copy_numbers: [i32; MAXCPYGET],
    pub get_numbers: [i32; MAXCPYGET],
    pub oveccount: u32,
    pub offset: usize,
    /// Group names, each followed by a zero, with one more zero at the end.
    pub copy_names: [u8; LENCPYGET],
    pub get_names: [u8; LENCPYGET],
}

impl Default for DatCtl {
    /// `datctl_zero()`.
    fn default() -> Self {
        let mut numbers = [0; MAXCPYGET];
        numbers[0] = -1;
        DatCtl {
            shared: SharedCtl::default(),
            substitute_subject: None,
            startend: [CFORE_UNSET; 2],
            cerror: [CFORE_UNSET; 2],
            cfail: [CFORE_UNSET; 2],
            callout_data: 0,
            copy_numbers: numbers,
            get_numbers: numbers,
            oveccount: DEFAULT_OVECCOUNT,
            offset: 0,
            copy_names: [0; LENCPYGET],
            get_names: [0; LENCPYGET],
        }
    }
}

/// Which modifier list is decoded, the `CTX_` values of pcre2test.c.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ctx {
    /// The modifiers of a pattern line.
    Pat,
    /// The modifiers of `#pop` and `#popcopy`.
    #[allow(dead_code)] // Constructed once the pattern stack exists.
    PopPat,
    /// The defaults set by `#pattern`.
    DefPat,
    /// The modifiers of a subject line.
    Dat,
    /// The defaults set by `#subject`.
    DefDat,
}

/// What a modifier applies to, the first group of `MOD_` values. The
/// variants that end in `p` are allowed after `#perltest`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Which {
    /// A compile context.
    Ctc,
    /// A match context.
    Ctm,
    /// A pattern.
    Pat,
    Patp,
    /// A subject line.
    Dat,
    Datp,
    /// A pattern or a subject line.
    Pd,
    /// The same, but not a default pattern.
    Pnd,
    Pndp,
}

/// The type of a modifier value, the second group of `MOD_` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A single character.
    Chr,
    /// A list of convert types.
    Con,
    /// A control bit.
    Ctl,
    /// A `\R` convention.
    Bsr,
    /// One or two unsigned integers.
    In2,
    /// A signed integer.
    Ins,
    /// An unsigned integer.
    Int,
    /// An unsigned integer with a default for a missing value.
    Ind,
    /// A newline convention.
    Nl,
    /// A number or a name. Several may be given.
    Nn,
    /// An option bit.
    Opt,
    /// An optimization directive.
    Optmz,
    /// A size.
    Siz,
    /// A string.
    Str,
}

/// The field that a modifier sets. The original keeps the offset of the
/// field in its structure instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    // Shared by patterns and subject lines.
    Options,
    Control,
    Control2,
    Jitstack,
    Replacement,
    SubstituteSkip,
    SubstituteStop,
    // Patterns.
    Jit,
    StackguardTest,
    TablesId,
    ConvertType,
    ConvertLength,
    ConvertGlobEscape,
    ConvertGlobSeparator,
    RegerrorBuffsize,
    Locale,
    // Subject lines.
    SubstituteSubject,
    Startend,
    Cerror,
    Cfail,
    CalloutData,
    CopyNames,
    GetNames,
    Oveccount,
    Offset,
    // Compile contexts.
    ExtraOptions,
    BsrConvention,
    Newline,
    MaxPatternCompiledLength,
    MaxPatternLength,
    MaxVarlookbehind,
    ParensNestLimit,
    Optimize,
    // Match contexts.
    DepthLimit,
    HeapLimit,
    MatchLimit,
    OffsetLimit,
}

struct Modifier {
    name: &'static str,
    which: Which,
    kind: Kind,
    /// A bit mask, a directive, a default or a size limit, by `kind`.
    value: u32,
    field: Field,
}

const fn m(name: &'static str, which: Which, kind: Kind, value: u32, field: Field) -> Modifier {
    Modifier {
        name,
        which,
        kind,
        value,
        field,
    }
}

/// `modlist` in pcre2test.c, in the order of the names, because it is
/// searched by binary chop.
#[rustfmt::skip]
const MODLIST: &[Modifier] = &[
    m("aftertext",                   Which::Pndp, Kind::Ctl,   CTL_AFTERTEXT,                    Field::Control),
    m("allaftertext",                Which::Pndp, Kind::Ctl,   CTL_ALLAFTERTEXT,                 Field::Control),
    m("allcaptures",                 Which::Pnd,  Kind::Ctl,   CTL_ALLCAPTURES,                  Field::Control),
    m("allow_empty_class",           Which::Pat,  Kind::Opt,   PCRE2_ALLOW_EMPTY_CLASS,          Field::Options),
    m("allow_lookaround_bsk",        Which::Ctc,  Kind::Opt,   PCRE2_EXTRA_ALLOW_LOOKAROUND_BSK, Field::ExtraOptions),
    m("allow_surrogate_escapes",     Which::Ctc,  Kind::Opt,   PCRE2_EXTRA_ALLOW_SURROGATE_ESCAPES, Field::ExtraOptions),
    m("allusedtext",                 Which::Pndp, Kind::Ctl,   CTL_ALLUSEDTEXT,                  Field::Control),
    m("allvector",                   Which::Pnd,  Kind::Ctl,   CTL2_ALLVECTOR,                   Field::Control2),
    m("alt_bsux",                    Which::Pat,  Kind::Opt,   PCRE2_ALT_BSUX,                   Field::Options),
    m("alt_circumflex",              Which::Pat,  Kind::Opt,   PCRE2_ALT_CIRCUMFLEX,             Field::Options),
    m("alt_extended_class",          Which::Pat,  Kind::Opt,   PCRE2_ALT_EXTENDED_CLASS,         Field::Options),
    m("alt_verbnames",               Which::Pat,  Kind::Opt,   PCRE2_ALT_VERBNAMES,              Field::Options),
    m("altglobal",                   Which::Pnd,  Kind::Ctl,   CTL_ALTGLOBAL,                    Field::Control),
    m("anchored",                    Which::Pd,   Kind::Opt,   PCRE2_ANCHORED,                   Field::Options),
    m("ascii_all",                   Which::Ctc,  Kind::Opt,   PCRE2_EXTRA_ASCII_ALL,            Field::ExtraOptions),
    m("ascii_bsd",                   Which::Ctc,  Kind::Opt,   PCRE2_EXTRA_ASCII_BSD,            Field::ExtraOptions),
    m("ascii_bss",                   Which::Ctc,  Kind::Opt,   PCRE2_EXTRA_ASCII_BSS,            Field::ExtraOptions),
    m("ascii_bsw",                   Which::Ctc,  Kind::Opt,   PCRE2_EXTRA_ASCII_BSW,            Field::ExtraOptions),
    m("ascii_digit",                 Which::Ctc,  Kind::Opt,   PCRE2_EXTRA_ASCII_DIGIT,          Field::ExtraOptions),
    m("ascii_posix",                 Which::Ctc,  Kind::Opt,   PCRE2_EXTRA_ASCII_POSIX,          Field::ExtraOptions),
    m("auto_callout",                Which::Pat,  Kind::Opt,   PCRE2_AUTO_CALLOUT,               Field::Options),
    m("auto_possess",                Which::Ctc,  Kind::Optmz, PCRE2_AUTO_POSSESS,               Field::Optimize),
    m("auto_possess_off",            Which::Ctc,  Kind::Optmz, PCRE2_AUTO_POSSESS_OFF,           Field::Optimize),
    m("bad_escape_is_literal",       Which::Ctc,  Kind::Opt,   PCRE2_EXTRA_BAD_ESCAPE_IS_LITERAL, Field::ExtraOptions),
    m("bincode",                     Which::Pat,  Kind::Ctl,   CTL_BINCODE,                      Field::Control),
    m("bsr",                         Which::Ctc,  Kind::Bsr,   0,                                Field::BsrConvention),
    m("callout_capture",             Which::Dat,  Kind::Ctl,   CTL_CALLOUT_CAPTURE,              Field::Control),
    m("callout_data",                Which::Dat,  Kind::Ins,   0,                                Field::CalloutData),
    m("callout_error",               Which::Dat,  Kind::In2,   0,                                Field::Cerror),
    m("callout_extra",               Which::Dat,  Kind::Ctl,   CTL2_CALLOUT_EXTRA,               Field::Control2),
    m("callout_fail",                Which::Dat,  Kind::In2,   0,                                Field::Cfail),
    m("callout_info",                Which::Pat,  Kind::Ctl,   CTL_CALLOUT_INFO,                 Field::Control),
    m("callout_no_where",            Which::Dat,  Kind::Ctl,   CTL2_CALLOUT_NO_WHERE,            Field::Control2),
    m("callout_none",                Which::Dat,  Kind::Ctl,   CTL_CALLOUT_NONE,                 Field::Control),
    m("caseless",                    Which::Patp, Kind::Opt,   PCRE2_CASELESS,                   Field::Options),
    m("caseless_restrict",           Which::Ctc,  Kind::Opt,   PCRE2_EXTRA_CASELESS_RESTRICT,    Field::ExtraOptions),
    m("convert",                     Which::Pat,  Kind::Con,   0,                                Field::ConvertType),
    m("convert_glob_escape",         Which::Pat,  Kind::Chr,   0,                                Field::ConvertGlobEscape),
    m("convert_glob_separator",      Which::Pat,  Kind::Chr,   0,                                Field::ConvertGlobSeparator),
    m("convert_length",              Which::Pat,  Kind::Int,   0,                                Field::ConvertLength),
    m("copy",                        Which::Dat,  Kind::Nn,    0,                                Field::CopyNames),
    m("copy_matched_subject",        Which::Dat,  Kind::Opt,   PCRE2_COPY_MATCHED_SUBJECT,       Field::Options),
    m("debug",                       Which::Pat,  Kind::Ctl,   CTL_DEBUG,                        Field::Control),
    m("depth_limit",                 Which::Ctm,  Kind::Int,   0,                                Field::DepthLimit),
    m("dfa",                         Which::Dat,  Kind::Ctl,   CTL_DFA,                          Field::Control),
    m("dfa_restart",                 Which::Dat,  Kind::Opt,   PCRE2_DFA_RESTART,                Field::Options),
    m("dfa_shortest",                Which::Dat,  Kind::Opt,   PCRE2_DFA_SHORTEST,               Field::Options),
    m("disable_recurseloop_check",   Which::Dat,  Kind::Opt,   PCRE2_DISABLE_RECURSELOOP_CHECK,  Field::Options),
    m("dollar_endonly",              Which::Pat,  Kind::Opt,   PCRE2_DOLLAR_ENDONLY,             Field::Options),
    m("dotall",                      Which::Patp, Kind::Opt,   PCRE2_DOTALL,                     Field::Options),
    m("dotstar_anchor",              Which::Ctc,  Kind::Optmz, PCRE2_DOTSTAR_ANCHOR,             Field::Optimize),
    m("dotstar_anchor_off",          Which::Ctc,  Kind::Optmz, PCRE2_DOTSTAR_ANCHOR_OFF,         Field::Optimize),
    m("dupnames",                    Which::Patp, Kind::Opt,   PCRE2_DUPNAMES,                   Field::Options),
    m("endanchored",                 Which::Pd,   Kind::Opt,   PCRE2_ENDANCHORED,                Field::Options),
    m("escaped_cr_is_lf",            Which::Ctc,  Kind::Opt,   PCRE2_EXTRA_ESCAPED_CR_IS_LF,     Field::ExtraOptions),
    m("expand",                      Which::Pat,  Kind::Ctl,   CTL_EXPAND,                       Field::Control),
    m("extended",                    Which::Patp, Kind::Opt,   PCRE2_EXTENDED,                   Field::Options),
    m("extended_more",               Which::Patp, Kind::Opt,   PCRE2_EXTENDED_MORE,              Field::Options),
    m("extra_alt_bsux",              Which::Ctc,  Kind::Opt,   PCRE2_EXTRA_ALT_BSUX,             Field::ExtraOptions),
    m("find_limits",                 Which::Dat,  Kind::Ctl,   CTL_FINDLIMITS,                   Field::Control),
    m("find_limits_noheap",          Which::Dat,  Kind::Ctl,   CTL_FINDLIMITS_NOHEAP,            Field::Control),
    m("firstline",                   Which::Pat,  Kind::Opt,   PCRE2_FIRSTLINE,                  Field::Options),
    m("framesize",                   Which::Pat,  Kind::Ctl,   CTL2_FRAMESIZE,                   Field::Control2),
    m("fullbincode",                 Which::Pat,  Kind::Ctl,   CTL_FULLBINCODE,                  Field::Control),
    m("get",                         Which::Dat,  Kind::Nn,    0,                                Field::GetNames),
    m("getall",                      Which::Dat,  Kind::Ctl,   CTL_GETALL,                       Field::Control),
    m("global",                      Which::Pndp, Kind::Ctl,   CTL_GLOBAL,                       Field::Control),
    m("heap_limit",                  Which::Ctm,  Kind::Int,   0,                                Field::HeapLimit),
    m("heapframes_size",             Which::Pnd,  Kind::Ctl,   CTL2_HEAPFRAMES_SIZE,             Field::Control2),
    m("hex",                         Which::Patp, Kind::Ctl,   CTL_HEXPAT,                       Field::Control),
    m("info",                        Which::Pat,  Kind::Ctl,   CTL_INFO,                         Field::Control),
    m("jit",                         Which::Pat,  Kind::Ind,   7,                                Field::Jit),
    m("jitfast",                     Which::Pat,  Kind::Ctl,   CTL_JITFAST,                      Field::Control),
    m("jitstack",                    Which::Pndp, Kind::Int,   0,                                Field::Jitstack),
    m("jitverify",                   Which::Pat,  Kind::Ctl,   CTL_JITVERIFY,                    Field::Control),
    m("literal",                     Which::Pat,  Kind::Opt,   PCRE2_LITERAL,                    Field::Options),
    m("locale",                      Which::Patp, Kind::Str,   LOCALESIZE,                       Field::Locale),
    m("mark",                        Which::Pndp, Kind::Ctl,   CTL_MARK,                         Field::Control),
    m("match_invalid_utf",           Which::Pat,  Kind::Opt,   PCRE2_MATCH_INVALID_UTF,          Field::Options),
    m("match_limit",                 Which::Ctm,  Kind::Int,   0,                                Field::MatchLimit),
    m("match_line",                  Which::Ctc,  Kind::Opt,   PCRE2_EXTRA_MATCH_LINE,           Field::ExtraOptions),
    m("match_unset_backref",         Which::Pat,  Kind::Opt,   PCRE2_MATCH_UNSET_BACKREF,        Field::Options),
    m("match_word",                  Which::Ctc,  Kind::Opt,   PCRE2_EXTRA_MATCH_WORD,           Field::ExtraOptions),
    m("max_pattern_compiled_length", Which::Ctc,  Kind::Siz,   0,                                Field::MaxPatternCompiledLength),
    m("max_pattern_length",          Which::Ctc,  Kind::Siz,   0,                                Field::MaxPatternLength),
    m("max_varlookbehind",           Which::Ctc,  Kind::Int,   0,                                Field::MaxVarlookbehind),
    m("memory",                      Which::Pd,   Kind::Ctl,   CTL_MEMORY,                       Field::Control),
    m("multiline",                   Which::Patp, Kind::Opt,   PCRE2_MULTILINE,                  Field::Options),
    m("never_backslash_c",           Which::Pat,  Kind::Opt,   PCRE2_NEVER_BACKSLASH_C,          Field::Options),
    m("never_callout",               Which::Ctc,  Kind::Opt,   PCRE2_EXTRA_NEVER_CALLOUT,        Field::ExtraOptions),
    m("never_ucp",                   Which::Pat,  Kind::Opt,   PCRE2_NEVER_UCP,                  Field::Options),
    m("never_utf",                   Which::Pat,  Kind::Opt,   PCRE2_NEVER_UTF,                  Field::Options),
    m("newline",                     Which::Ctc,  Kind::Nl,    0,                                Field::Newline),
    m("no_auto_capture",             Which::Pat,  Kind::Opt,   PCRE2_NO_AUTO_CAPTURE,            Field::Options),
    m("no_auto_possess",             Which::Patp, Kind::Opt,   PCRE2_NO_AUTO_POSSESS,            Field::Options),
    m("no_bs0",                      Which::Ctc,  Kind::Opt,   PCRE2_EXTRA_NO_BS0,               Field::ExtraOptions),
    m("no_dotstar_anchor",           Which::Pat,  Kind::Opt,   PCRE2_NO_DOTSTAR_ANCHOR,          Field::Options),
    m("no_jit",                      Which::Datp, Kind::Opt,   PCRE2_NO_JIT,                     Field::Options),
    m("no_start_optimize",           Which::Patp, Kind::Opt,   PCRE2_NO_START_OPTIMIZE,          Field::Options),
    m("no_utf_check",                Which::Pd,   Kind::Opt,   PCRE2_NO_UTF_CHECK,               Field::Options),
    m("notbol",                      Which::Dat,  Kind::Opt,   PCRE2_NOTBOL,                     Field::Options),
    m("notempty",                    Which::Dat,  Kind::Opt,   PCRE2_NOTEMPTY,                   Field::Options),
    m("notempty_atstart",            Which::Dat,  Kind::Opt,   PCRE2_NOTEMPTY_ATSTART,           Field::Options),
    m("noteol",                      Which::Dat,  Kind::Opt,   PCRE2_NOTEOL,                     Field::Options),
    m("null_context",                Which::Pd,   Kind::Ctl,   CTL_NULLCONTEXT,                  Field::Control),
    m("null_pattern",                Which::Pat,  Kind::Ctl,   CTL2_NULL_PATTERN,                Field::Control2),
    m("null_replacement",            Which::Dat,  Kind::Ctl,   CTL2_NULL_REPLACEMENT,            Field::Control2),
    m("null_subject",                Which::Dat,  Kind::Ctl,   CTL2_NULL_SUBJECT,                Field::Control2),
    m("null_substitute_buffer",      Which::Dat,  Kind::Ctl,   CTL2_NULL_SUBSTITUTE_BUFFER,      Field::Control2),
    m("null_substitute_match_data",  Which::Pnd,  Kind::Ctl,   CTL2_NULL_SUBSTITUTE_MATCH_DATA,  Field::Control2),
    m("offset",                      Which::Dat,  Kind::Siz,   0,                                Field::Offset),
    m("offset_limit",                Which::Ctm,  Kind::Siz,   0,                                Field::OffsetLimit),
    m("optimization_full",           Which::Ctc,  Kind::Optmz, PCRE2_OPTIMIZATION_FULL,          Field::Optimize),
    m("optimization_none",           Which::Ctc,  Kind::Optmz, PCRE2_OPTIMIZATION_NONE,          Field::Optimize),
    m("ovector",                     Which::Dat,  Kind::Int,   0,                                Field::Oveccount),
    m("parens_nest_limit",           Which::Ctc,  Kind::Int,   0,                                Field::ParensNestLimit),
    m("partial_hard",                Which::Dat,  Kind::Opt,   PCRE2_PARTIAL_HARD,               Field::Options),
    m("partial_soft",                Which::Dat,  Kind::Opt,   PCRE2_PARTIAL_SOFT,               Field::Options),
    m("ph",                          Which::Dat,  Kind::Opt,   PCRE2_PARTIAL_HARD,               Field::Options),
    m("posix",                       Which::Pat,  Kind::Ctl,   CTL_POSIX,                        Field::Control),
    m("posix_nosub",                 Which::Pat,  Kind::Ctl,   CTL_POSIX | CTL_POSIX_NOSUB,      Field::Control),
    m("posix_startend",              Which::Dat,  Kind::In2,   0,                                Field::Startend),
    m("ps",                          Which::Dat,  Kind::Opt,   PCRE2_PARTIAL_SOFT,               Field::Options),
    m("push",                        Which::Pat,  Kind::Ctl,   CTL_PUSH,                         Field::Control),
    m("pushcopy",                    Which::Pat,  Kind::Ctl,   CTL_PUSHCOPY,                     Field::Control),
    m("pushtablescopy",              Which::Pat,  Kind::Ctl,   CTL_PUSHTABLESCOPY,               Field::Control),
    m("python_octal",                Which::Ctc,  Kind::Opt,   PCRE2_EXTRA_PYTHON_OCTAL,         Field::ExtraOptions),
    // An obsolete synonym of depth_limit.
    m("recursion_limit",             Which::Ctm,  Kind::Int,   0,                                Field::DepthLimit),
    m("regerror_buffsize",           Which::Pat,  Kind::Ins,   0,                                Field::RegerrorBuffsize),
    m("replace",                     Which::Pnd,  Kind::Str,   REPLACE_MODSIZE,                  Field::Replacement),
    m("stackguard",                  Which::Pat,  Kind::Int,   0,                                Field::StackguardTest),
    m("start_optimize",              Which::Ctc,  Kind::Optmz, PCRE2_START_OPTIMIZE,             Field::Optimize),
    m("start_optimize_off",          Which::Ctc,  Kind::Optmz, PCRE2_START_OPTIMIZE_OFF,         Field::Optimize),
    m("startchar",                   Which::Pnd,  Kind::Ctl,   CTL_STARTCHAR,                    Field::Control),
    m("startoffset",                 Which::Dat,  Kind::Siz,   0,                                Field::Offset),
    m("subject_literal",             Which::Patp, Kind::Ctl,   CTL2_SUBJECT_LITERAL,             Field::Control2),
    m("substitute_callout",          Which::Pnd,  Kind::Ctl,   CTL2_SUBSTITUTE_CALLOUT,          Field::Control2),
    m("substitute_case_callout",     Which::Pnd,  Kind::Ctl,   CTL2_SUBSTITUTE_CASE_CALLOUT,     Field::Control2),
    m("substitute_extended",         Which::Pnd,  Kind::Ctl,   CTL2_SUBSTITUTE_EXTENDED,         Field::Control2),
    m("substitute_literal",          Which::Pnd,  Kind::Ctl,   CTL2_SUBSTITUTE_LITERAL,          Field::Control2),
    m("substitute_matched",          Which::Pnd,  Kind::Ctl,   CTL2_SUBSTITUTE_MATCHED,          Field::Control2),
    m("substitute_overflow_length",  Which::Pnd,  Kind::Ctl,   CTL2_SUBSTITUTE_OVERFLOW_LENGTH,  Field::Control2),
    m("substitute_replacement_only", Which::Pnd,  Kind::Ctl,   CTL2_SUBSTITUTE_REPLACEMENT_ONLY, Field::Control2),
    m("substitute_skip",             Which::Pnd,  Kind::Int,   0,                                Field::SubstituteSkip),
    m("substitute_stop",             Which::Pnd,  Kind::Int,   0,                                Field::SubstituteStop),
    m("substitute_subject",          Which::Dat,  Kind::Str,   SUBSTITUTE_SUBJECT_MODSIZE,       Field::SubstituteSubject),
    m("substitute_unknown_unset",    Which::Pnd,  Kind::Ctl,   CTL2_SUBSTITUTE_UNKNOWN_UNSET,    Field::Control2),
    m("substitute_unset_empty",      Which::Pnd,  Kind::Ctl,   CTL2_SUBSTITUTE_UNSET_EMPTY,      Field::Control2),
    m("tables",                      Which::Pat,  Kind::Int,   0,                                Field::TablesId),
    m("turkish_casing",              Which::Ctc,  Kind::Opt,   PCRE2_EXTRA_TURKISH_CASING,       Field::ExtraOptions),
    m("ucp",                         Which::Patp, Kind::Opt,   PCRE2_UCP,                        Field::Options),
    m("ungreedy",                    Which::Pat,  Kind::Opt,   PCRE2_UNGREEDY,                   Field::Options),
    m("use_length",                  Which::Pat,  Kind::Ctl,   CTL_USE_LENGTH,                   Field::Control),
    m("use_offset_limit",            Which::Pat,  Kind::Opt,   PCRE2_USE_OFFSET_LIMIT,           Field::Options),
    m("utf",                         Which::Patp, Kind::Opt,   PCRE2_UTF,                        Field::Options),
    m("utf8_input",                  Which::Pat,  Kind::Ctl,   CTL_UTF8_INPUT,                   Field::Control),
    m("zero_terminate",              Which::Dat,  Kind::Ctl,   CTL_ZERO_TERMINATE,               Field::Control),
];

/// `c1modlist` in pcre2test.c, the modifiers that have a single-letter form.
const C1MODLIST: &[(u8, &str)] = &[
    (b'B', "bincode"),
    (b'I', "info"),
    (b'a', "ascii_all"),
    (b'g', "global"),
    (b'i', "caseless"),
    (b'm', "multiline"),
    (b'n', "no_auto_capture"),
    (b'r', "caseless_restrict"),
    (b's', "dotall"),
    (b'x', "extended"),
];

/// The names of the modifiers with what they apply to, in the order of
/// `modlist`.
pub(crate) fn modifier_list() -> impl Iterator<Item = (&'static str, Which)> {
    MODLIST
        .iter()
        .map(|modifier| (modifier.name, modifier.which))
}

/// The single letter of a modifier that has a short form.
pub(crate) fn single_letter_of(name: &str) -> Option<u8> {
    C1MODLIST
        .iter()
        .find(|&&(_, full_name)| full_name == name)
        .map(|&(letter, _)| letter)
}

/// Finds a modifier by its full name, `scan_modifiers()` in pcre2test.c.
fn scan_modifiers(name: &[u8]) -> Option<&'static Modifier> {
    MODLIST
        .binary_search_by(|modifier| modifier.name.as_bytes().cmp(name))
        .ok()
        .map(|index| &MODLIST[index])
}

/// The bits of `long` in the C library of the target. It has 32 bits on
/// Windows and on targets of 32 bits, and 64 on the others, such as the
/// systems where the expected outputs of the original were made.
const LONG_BITS: u32 = if cfg!(any(windows, target_pointer_width = "32")) {
    32
} else {
    64
};

/// `ULONG_MAX` of the target.
pub(crate) const ULONG_MAX: u64 = u64::MAX >> (64 - LONG_BITS);

/// `LONG_MAX` and `LONG_MIN` of the target.
const LONG_MAX: i64 = i64::MAX >> (64 - LONG_BITS);
const LONG_MIN: i64 = -LONG_MAX - 1;

/// `U32OVERFLOW()` of pcre2test.c. `range` is set when the number does not
/// fit in the `unsigned long` of the target, as `errno` is set to `ERANGE`.
/// With a `long` of 32 bits the value itself always fits.
pub(crate) fn u32_overflow(value: u64, range: bool) -> bool {
    range || value > u64::from(u32::MAX)
}

/// `S32OVERFLOW()` of pcre2test.c, with `range` as for `u32_overflow()`.
pub(crate) fn s32_overflow(value: i64, range: bool) -> bool {
    range || value > i64::from(i32::MAX) || value < i64::from(i32::MIN)
}

/// `strtoul()` with base 10 for the `unsigned long` of the target. Returns
/// the value, the number of bytes used, which is 0 when there is no number,
/// and whether the number does not fit, when `errno` is `ERANGE`. A value
/// that does not fit is `ULONG_MAX`, and a negative one is negated in the
/// width of the type.
// Where `unsigned long` has 64 bits, the check against `ULONG_MAX` is always
// true. It matters on Windows, where the type has 32.
#[allow(clippy::absurd_extreme_comparisons)]
pub(crate) fn strtoul(text: &[u8]) -> (u64, usize, bool) {
    let (negative, digits_start) = sign_and_start(text);
    let mut value: u64 = 0;
    let mut overflow = false;
    let mut end = digits_start;
    while let Some(digit) = text.get(end).filter(|c| c.is_ascii_digit()) {
        let digit = u64::from(digit - b'0');
        match value.checked_mul(10).and_then(|v| v.checked_add(digit)) {
            Some(next) if next <= ULONG_MAX => value = next,
            _ => overflow = true,
        }
        end += 1;
    }
    if end == digits_start {
        return (0, 0, false);
    }
    if overflow {
        (ULONG_MAX, end, true)
    } else if negative {
        (value.wrapping_neg() & ULONG_MAX, end, false)
    } else {
        (value, end, false)
    }
}

/// `strtol()` with base 10 for the `long` of the target, with the same
/// results as `strtoul()`.
pub(crate) fn strtol(text: &[u8]) -> (i64, usize, bool) {
    let (negative, digits_start) = sign_and_start(text);
    // The magnitude of the most negative value is one more than LONG_MAX.
    let limit = if negative {
        LONG_MAX as u64 + 1
    } else {
        LONG_MAX as u64
    };
    let mut value: u64 = 0;
    let mut overflow = false;
    let mut end = digits_start;
    while let Some(digit) = text.get(end).filter(|c| c.is_ascii_digit()) {
        let digit = u64::from(digit - b'0');
        match value.checked_mul(10).and_then(|v| v.checked_add(digit)) {
            Some(next) if next <= limit => value = next,
            _ => overflow = true,
        }
        end += 1;
    }
    if end == digits_start {
        return (0, 0, false);
    }
    if overflow {
        return (if negative { LONG_MIN } else { LONG_MAX }, end, true);
    }
    if negative {
        (0i64.wrapping_sub_unsigned(value), end, false)
    } else {
        (value as i64, end, false)
    }
}

/// Skips the white space and the sign that `strtol()` and `strtoul()` accept
/// before the digits.
fn sign_and_start(text: &[u8]) -> (bool, usize) {
    let mut start = text.iter().take_while(|&&c| is_space(c)).count();
    let negative = text.get(start) == Some(&b'-');
    if negative || text.get(start) == Some(&b'+') {
        start += 1;
    }
    (negative, start)
}

/// Where a modifier stores its value. `check_modifier()` of the original
/// returns a pointer to the structure instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    CompileContext,
    MatchContext,
    Pattern,
    Data,
}

/// A modifier list as the original sees it, a string in a buffer. The string
/// stops at `end`, where the original has a zero. The bytes after `end` are
/// what is left in the buffer after trailing white space was cut off.
struct List<'a> {
    bytes: &'a [u8],
    end: usize,
}

impl List<'_> {
    /// The byte at an index. It is zero at `end` and after the last byte.
    /// Between them it is a byte that was cut off, which the original can
    /// see when it steps over the end of the string.
    fn at(&self, index: usize) -> u8 {
        if index == self.end {
            0
        } else {
            self.bytes.get(index).copied().unwrap_or(0)
        }
    }
}

fn ends_item(c: u8) -> bool {
    matches!(c, b',' | b'\n' | b' ' | 0)
}

impl<U: CodeUnit> Session<'_, U> {
    fn compile_context_mut(&mut self, ctx: Ctx) -> &mut CompileContext {
        if ctx == Ctx::DefPat {
            &mut self.default_pat_context
        } else {
            &mut self.pat_context
        }
    }

    fn match_context_mut(&mut self, ctx: Ctx) -> &mut MatchContext<U> {
        if ctx == Ctx::DefDat {
            &mut self.default_dat_context
        } else {
            &mut self.dat_context
        }
    }

    fn patctl_mut(&mut self, ctx: Ctx) -> &mut PatCtl {
        if ctx == Ctx::DefPat {
            &mut self.def_patctl
        } else {
            &mut self.pat_patctl
        }
    }

    fn datctl_mut(&mut self, ctx: Ctx) -> &mut DatCtl {
        if ctx == Ctx::DefDat {
            &mut self.def_datctl
        } else {
            &mut self.dat_datctl
        }
    }

    fn shared_mut(&mut self, ctx: Ctx, target: Target) -> &mut SharedCtl {
        if target == Target::Data {
            &mut self.datctl_mut(ctx).shared
        } else {
            &mut self.patctl_mut(ctx).shared
        }
    }

    /// Checks that a modifier is allowed in this list and finds what it
    /// applies to. `single` is the letter of an abbreviated modifier.
    fn check_modifier(&mut self, m: &Modifier, ctx: Ctx, single: Option<u8>) -> Option<Target> {
        if self.restrict_for_perl_test
            && !matches!(m.which, Which::Pndp | Which::Patp | Which::Datp)
        {
            self.cprint(
                Clr::TestError,
                &format!(
                    "** \"{}\" is not allowed in a Perl-compatible test\n",
                    m.name
                ),
            );
            return None;
        }

        let for_pattern = matches!(ctx, Ctx::Pat | Ctx::PopPat | Ctx::DefPat);
        let target = match m.which {
            Which::Ctc if matches!(ctx, Ctx::DefPat | Ctx::Pat) => Some(Target::CompileContext),
            Which::Ctm if matches!(ctx, Ctx::DefDat | Ctx::Dat) => Some(Target::MatchContext),
            Which::Dat | Which::Datp if !for_pattern => Some(Target::Data),
            Which::Pat | Which::Patp if for_pattern => Some(Target::Pattern),
            Which::Pd | Which::Pnd | Which::Pndp if !for_pattern => Some(Target::Data),
            Which::Pd => Some(Target::Pattern),
            Which::Pnd | Which::Pndp if ctx != Ctx::DefPat => Some(Target::Pattern),
            _ => None,
        };

        if target.is_none() {
            match single {
                None => self.cprint(
                    Clr::TestError,
                    &format!("** \"{}\" is not valid here\n", m.name),
                ),
                Some(c) => {
                    let mut message = b"** /".to_vec();
                    message.push(c);
                    message.extend_from_slice(b" is not valid here\n");
                    self.cprint_bytes(Clr::TestError, &message);
                }
            }
        }
        target
    }

    /// Changes a 32-bit field of a control structure or a context.
    fn update_u32(&mut self, ctx: Ctx, target: Target, field: Field, f: impl FnOnce(u32) -> u32) {
        match (target, field) {
            (Target::CompileContext, Field::ExtraOptions) => {
                let context = self.compile_context_mut(ctx);
                context.set_compile_extra_options(f(context.compile_extra_options()));
            }
            (Target::CompileContext, Field::ParensNestLimit) => {
                let context = self.compile_context_mut(ctx);
                context.set_parens_nest_limit(f(context.parens_nest_limit()));
            }
            (Target::CompileContext, Field::MaxVarlookbehind) => {
                let context = self.compile_context_mut(ctx);
                context.set_max_varlookbehind(f(context.max_varlookbehind()));
            }
            (Target::MatchContext, Field::DepthLimit) => {
                let context = self.match_context_mut(ctx);
                context.set_depth_limit(f(context.depth_limit()));
            }
            (Target::MatchContext, Field::HeapLimit) => {
                let context = self.match_context_mut(ctx);
                context.set_heap_limit(f(context.heap_limit()));
            }
            (Target::MatchContext, Field::MatchLimit) => {
                let context = self.match_context_mut(ctx);
                context.set_match_limit(f(context.match_limit()));
            }
            (Target::Pattern | Target::Data, _) => {
                let slot = match field {
                    Field::Options => &mut self.shared_mut(ctx, target).options,
                    Field::Control => &mut self.shared_mut(ctx, target).control,
                    Field::Control2 => &mut self.shared_mut(ctx, target).control2,
                    Field::Jitstack => &mut self.shared_mut(ctx, target).jitstack,
                    Field::SubstituteSkip => &mut self.shared_mut(ctx, target).substitute_skip,
                    Field::SubstituteStop => &mut self.shared_mut(ctx, target).substitute_stop,
                    Field::Jit => &mut self.patctl_mut(ctx).jit,
                    Field::StackguardTest => &mut self.patctl_mut(ctx).stackguard_test,
                    Field::TablesId => &mut self.patctl_mut(ctx).tables_id,
                    Field::ConvertType => &mut self.patctl_mut(ctx).convert_type,
                    Field::ConvertLength => &mut self.patctl_mut(ctx).convert_length,
                    Field::ConvertGlobEscape => &mut self.patctl_mut(ctx).convert_glob_escape,
                    Field::ConvertGlobSeparator => &mut self.patctl_mut(ctx).convert_glob_separator,
                    Field::Oveccount => &mut self.datctl_mut(ctx).oveccount,
                    _ => return,
                };
                *slot = f(*slot);
            }
            _ => {}
        }
    }

    /// Decodes a modifier list. Returns false after an error, which is
    /// reported in the output.
    pub(crate) fn decode_modifiers(&mut self, bytes: &[u8], ctx: Ctx) -> bool {
        let mut list = List {
            bytes,
            end: bytes.len(),
        };
        let mut p = 0;
        let mut first = true;

        loop {
            while is_space(list.at(p)) || list.at(p) == b',' {
                p += 1;
            }
            if list.at(p) == 0 {
                return true;
            }

            // Find the end of the item.
            let mut ep = p;
            while !matches!(list.at(ep), 0 | b',') {
                ep += 1;
            }
            if list.at(ep) == 0 {
                // The original cuts trailing white space off the last item
                // by writing a zero into its buffer.
                while ep > p && is_space(list.bytes[ep - 1]) {
                    ep -= 1;
                }
                list.end = ep;
            }

            let off = list.bytes[p] == b'-';
            if off {
                p += 1;
            }

            // Find the end of a full-length modifier name, and look it up.
            let mut pp = p;
            while pp < ep && list.bytes[pp] != b'=' {
                pp += 1;
            }

            // An unrecognized first item may be a sequence of single-letter
            // modifiers. They have no data, they set option or control bits.
            let Some(m) = scan_modifiers(&list.bytes[p..pp]) else {
                if !first {
                    let mut message = b"** Unrecognized modifier \"".to_vec();
                    message.extend_from_slice(&list.bytes[p..ep]);
                    message.extend_from_slice(b"\"\n");
                    self.cprint_bytes(Clr::TestError, &message);
                    if ep - p == 1 {
                        self.cprint(
                            Clr::TestError,
                            "** Single-character modifiers must come first\n",
                        );
                    }
                    return false;
                }
                first = false;

                let start = p;
                loop {
                    let c = list.at(p);
                    if matches!(c, b',' | b'\n' | 0) {
                        break;
                    }
                    let Some(&(_, full_name)) = C1MODLIST.iter().find(|&&(letter, _)| letter == c)
                    else {
                        let mut message = b"** Unrecognized modifier '".to_vec();
                        message.push(c);
                        message.extend_from_slice(b"' in modifier string \"");
                        message.extend_from_slice(&list.bytes[start..ep]);
                        message.extend_from_slice(b"\"\n");
                        self.cprint_bytes(Clr::TestError, &message);
                        return false;
                    };
                    let Some(m) = scan_modifiers(full_name.as_bytes()) else {
                        self.cprint(
                            Clr::TestError,
                            &format!(
                                "** Internal error: single-character equivalent modifier \
                             \"{full_name}\" not found\n"
                            ),
                        );
                        return false;
                    };
                    let Some(target) = self.check_modifier(m, ctx, Some(c)) else {
                        return false;
                    };
                    // A second /x changes PCRE2_EXTENDED to
                    // PCRE2_EXTENDED_MORE.
                    self.update_u32(ctx, target, m.field, |bits| {
                        if c == b'x' && bits & PCRE2_EXTENDED != 0 {
                            (bits & !PCRE2_EXTENDED) | PCRE2_EXTENDED_MORE
                        } else {
                            bits | m.value
                        }
                    });
                    p += 1;
                }
                continue;
            };

            // A full-name modifier. Check for the data of the types that
            // need it.
            let on_off = matches!(m.kind, Kind::Ctl | Kind::Opt | Kind::Optmz);
            if !on_off && (m.kind != Kind::Ind || list.at(pp) == b'=') {
                if list.at(pp) != b'=' {
                    self.cprint(
                        Clr::TestError,
                        &format!("** '=' expected after \"{}\"\n", m.name),
                    );
                    return false;
                }
                pp += 1;
                if off {
                    self.cprint(
                        Clr::TestError,
                        &format!("** '-' is not valid for \"{}\"\n", m.name),
                    );
                    return false;
                }
            } else if !ends_item(list.at(pp)) {
                let mut message = b"** Unrecognized modifier '".to_vec();
                message.extend_from_slice(&list.bytes[p..ep]);
                message.extend_from_slice(b"'\n");
                self.cprint_bytes(Clr::TestError, &message);
                return false;
            }

            let Some(target) = self.check_modifier(m, ctx, None) else {
                return false;
            };

            match self.set_modifier(m, ctx, target, off, &list, pp, ep) {
                Ok(end) => pp = end,
                Err(SetError::Reported) => return false,
                Err(SetError::InvalidValue) => {
                    let mut message = b"** Invalid value in \"".to_vec();
                    message.extend_from_slice(&list.bytes[p..ep]);
                    message.extend_from_slice(b"\"\n");
                    self.cprint_bytes(Clr::TestError, &message);
                    return false;
                }
            }

            if !ends_item(list.at(pp)) {
                self.cprint(
                    Clr::TestError,
                    &format!("** Comma expected after modifier item \"{}\"\n", m.name),
                );
                return false;
            }
            p = pp;

            if ctx == Ctx::PopPat {
                let pctl = &self.pat_patctl;
                if pctl.shared.options != 0
                    || pctl.tables_id != 0
                    || pctl.locale.is_some()
                    || pctl.shared.control & NOTPOP_CONTROLS != 0
                {
                    self.cprint(
                        Clr::TestError,
                        &format!("** \"{}\" is not valid here\n", m.name),
                    );
                    return false;
                }
            }
        }
    }

    /// Stores the value of a full-name modifier. The value runs from `pp` to
    /// `ep`, the end of the item. Returns the index after the part of the
    /// value that was used.
    #[allow(clippy::too_many_arguments)]
    fn set_modifier(
        &mut self,
        m: &Modifier,
        ctx: Ctx,
        target: Target,
        off: bool,
        list: &List,
        pp: usize,
        ep: usize,
    ) -> Result<usize, SetError> {
        let value = list.bytes.get(pp..ep).unwrap_or_default();
        // A number may run on after the item, up to the end of the string.
        let rest = list.bytes.get(pp..list.end).unwrap_or_default();
        let starts_with_digit = list.at(pp).is_ascii_digit();

        match m.kind {
            Kind::Ctl | Kind::Opt => {
                self.update_u32(ctx, target, m.field, |bits| {
                    if off {
                        bits & !m.value
                    } else {
                        bits | m.value
                    }
                });
                Ok(pp)
            }

            Kind::Optmz => {
                self.compile_context_mut(ctx).set_optimize(m.value);
                Ok(pp)
            }

            Kind::Bsr => {
                let (convention, set) = if value.eq_ignore_ascii_case(b"default") {
                    (BSR_DEFAULT, false)
                } else if value.eq_ignore_ascii_case(b"anycrlf") {
                    (PCRE2_BSR_ANYCRLF, true)
                } else if value.eq_ignore_ascii_case(b"unicode") {
                    (PCRE2_BSR_UNICODE, true)
                } else {
                    return Err(SetError::InvalidValue);
                };
                self.compile_context_mut(ctx).set_bsr(convention);
                self.flag_control2(ctx, CTL2_BSR_SET, set);
                Ok(ep)
            }

            Kind::Chr => {
                let c = u32::from(list.at(pp));
                self.update_u32(ctx, target, m.field, |_| c);
                Ok(pp + 1)
            }

            // A list of convert types with colons between them. A name may
            // be shortened, and the first entry of the table that starts
            // with it is taken.
            Kind::Con => {
                let mut pp = pp;
                loop {
                    let rest = list.bytes.get(pp..ep).unwrap_or_default();
                    let colon = rest.iter().position(|&c| c == b':');
                    let name = &rest[..colon.unwrap_or(rest.len())];
                    let Some(&(_, option)) = CONVERT_TYPES.iter().find(|(full, _)| {
                        full.len() >= name.len()
                            && full.as_bytes()[..name.len()].eq_ignore_ascii_case(name)
                    }) else {
                        return Err(SetError::InvalidValue);
                    };
                    self.update_u32(ctx, target, m.field, |bits| {
                        if bits == CONVERT_UNSET {
                            option
                        } else {
                            bits | option
                        }
                    });
                    pp += name.len();
                    if list.at(pp) != b':' {
                        return Ok(pp);
                    }
                    pp += 1;
                }
            }

            Kind::In2 => {
                if !starts_with_digit {
                    return Err(SetError::InvalidValue);
                }
                let (first, used, range) = strtoul(rest);
                if u32_overflow(first, range) {
                    return Err(SetError::InvalidValue);
                }
                let first = first as u32;
                // The first number is stored before the second is checked.
                let Some(pair) = self.pair_mut(ctx, m.field) else {
                    return Err(self.internal_error(m));
                };
                pair[0] = first;
                let mut end = pp + used;
                let mut second = 0;
                if list.at(end) == b':' {
                    let (number, used, range) =
                        strtoul(list.bytes.get(end + 1..list.end).unwrap_or_default());
                    if u32_overflow(number, range) {
                        return Err(SetError::InvalidValue);
                    }
                    second = number as u32;
                    end += 1 + used;
                }
                if let Some(pair) = self.pair_mut(ctx, m.field) {
                    pair[1] = second;
                }
                Ok(end)
            }

            Kind::Siz => {
                if !starts_with_digit {
                    return Err(SetError::InvalidValue);
                }
                let (number, used, range) = strtoul(rest);
                if range {
                    return Err(SetError::InvalidValue);
                }
                let size = usize::try_from(number).map_err(|_| SetError::InvalidValue)?;
                match (target, m.field) {
                    (Target::CompileContext, Field::MaxPatternCompiledLength) => {
                        self.compile_context_mut(ctx)
                            .set_max_pattern_compiled_length(size);
                    }
                    (Target::CompileContext, Field::MaxPatternLength) => {
                        self.compile_context_mut(ctx).set_max_pattern_length(size);
                    }
                    (Target::MatchContext, Field::OffsetLimit) => {
                        self.match_context_mut(ctx).set_offset_limit(size);
                    }
                    (Target::Data, Field::Offset) => self.datctl_mut(ctx).offset = size,
                    _ => return Err(self.internal_error(m)),
                }
                Ok(pp + used)
            }

            Kind::Ind if value.is_empty() => {
                self.update_u32(ctx, target, m.field, |_| m.value);
                Ok(pp)
            }

            Kind::Ind | Kind::Int => {
                if !starts_with_digit {
                    return Err(SetError::InvalidValue);
                }
                let (number, used, range) = strtoul(rest);
                if u32_overflow(number, range) {
                    return Err(SetError::InvalidValue);
                }
                let number = number as u32;
                self.update_u32(ctx, target, m.field, |_| number);
                Ok(pp + used)
            }

            Kind::Ins => {
                if !starts_with_digit && list.at(pp) != b'-' {
                    return Err(SetError::InvalidValue);
                }
                let (number, used, range) = strtol(rest);
                if s32_overflow(number, range) {
                    return Err(SetError::InvalidValue);
                }
                let number = number as i32;
                match m.field {
                    Field::CalloutData => self.datctl_mut(ctx).callout_data = number,
                    Field::RegerrorBuffsize => self.patctl_mut(ctx).regerror_buffsize = number,
                    _ => return Err(self.internal_error(m)),
                }
                Ok(pp + used)
            }

            Kind::Nl => {
                let Some(index) = NEWLINES
                    .iter()
                    .position(|name| value.eq_ignore_ascii_case(name.as_bytes()))
                else {
                    return Err(SetError::InvalidValue);
                };
                let newline = if index == 0 {
                    NEWLINE_DEFAULT
                } else {
                    index as u32
                };
                self.compile_context_mut(ctx).set_newline(newline);
                self.flag_control2(ctx, CTL2_NL_SET, index != 0);
                Ok(ep)
            }

            Kind::Nn if starts_with_digit || list.at(pp) == b'-' => {
                let (number, used, range) = strtol(rest);
                if s32_overflow(number, range) {
                    return Err(SetError::InvalidValue);
                }
                let number = number as i32;
                let numbers = match m.field {
                    Field::CopyNames => &mut self.datctl_mut(ctx).copy_numbers,
                    Field::GetNames => &mut self.datctl_mut(ctx).get_numbers,
                    _ => return Err(self.internal_error(m)),
                };
                // A number that is not negative goes after the previous
                // ones. A negative one restarts the list.
                let mut room = MAXCPYGET as i32 - 1;
                let mut index = 0;
                if number >= 0 {
                    while numbers[index] >= 0 {
                        room -= 1;
                        if room < 0 {
                            break;
                        }
                        index += 1;
                    }
                    if room <= 0 {
                        self.cprint(
                            Clr::TestError,
                            &format!("** Too many numeric \"{}\" modifiers\n", m.name),
                        );
                        return Err(SetError::Reported);
                    }
                }
                numbers[index] = number;
                if room > 0 {
                    numbers[index + 1] = -1;
                }
                Ok(pp + used)
            }

            // Several names are put end to end. An empty name restarts the
            // list.
            Kind::Nn => {
                let names = match m.field {
                    Field::CopyNames => &mut self.datctl_mut(ctx).copy_names,
                    Field::GetNames => &mut self.datctl_mut(ctx).get_names,
                    _ => return Err(self.internal_error(m)),
                };
                let mut start = 0;
                if !value.is_empty() {
                    if value.len() > MAX_NAME_SIZE {
                        self.cprint(
                            Clr::TestError,
                            &format!("** Group name in \"{}\" is too long\n", m.name),
                        );
                        return Err(SetError::Reported);
                    }
                    while names[start] != 0 {
                        // The list ends with two zeros inside the array, so
                        // every name has a zero after it.
                        let length = names[start..]
                            .iter()
                            .position(|&c| c == 0)
                            .unwrap_or(LENCPYGET - start);
                        start += length + 1;
                    }
                    if start + value.len() + 2 > LENCPYGET {
                        self.cprint(
                            Clr::TestError,
                            &format!("** Too many characters in named \"{}\" modifiers\n", m.name),
                        );
                        return Err(SetError::Reported);
                    }
                    names[start..start + value.len()].copy_from_slice(value);
                }
                names[start + value.len()] = 0;
                names[start + value.len() + 1] = 0;
                Ok(ep)
            }

            Kind::Str => {
                if value.len() + 1 > m.value as usize {
                    self.cprint(
                        Clr::TestError,
                        &format!(
                            "** Overlong value for \"{}\" (max {} code units)\n",
                            m.name,
                            m.value - 1
                        ),
                    );
                    return Err(SetError::Reported);
                }
                let slot = match m.field {
                    Field::Locale => &mut self.patctl_mut(ctx).locale,
                    Field::SubstituteSubject => &mut self.datctl_mut(ctx).substitute_subject,
                    Field::Replacement => &mut self.shared_mut(ctx, target).replacement,
                    _ => return Err(self.internal_error(m)),
                };
                *slot = Some(value.to_vec());
                Ok(ep)
            }
        }
    }

    /// Reports a table entry whose field does not fit its type. A test walks
    /// the table, so this is not reached.
    fn internal_error(&mut self, m: &Modifier) -> SetError {
        self.cprint(
            Clr::TestError,
            &format!(
                "** Internal error: modifier \"{}\" has no field for its type\n",
                m.name
            ),
        );
        SetError::Reported
    }

    /// Sets or clears an informational bit of the second control word of a
    /// pattern.
    fn flag_control2(&mut self, ctx: Ctx, bit: u32, set: bool) {
        let control2 = &mut self.patctl_mut(ctx).shared.control2;
        if set {
            *control2 |= bit;
        } else {
            *control2 &= !bit;
        }
    }

    fn pair_mut(&mut self, ctx: Ctx, field: Field) -> Option<&mut [u32; 2]> {
        let dctl = self.datctl_mut(ctx);
        match field {
            Field::Cerror => Some(&mut dctl.cerror),
            Field::Cfail => Some(&mut dctl.cfail),
            Field::Startend => Some(&mut dctl.startend),
            _ => None,
        }
    }
}

/// The names of the control bits in the order in which `show_controls()` of
/// pcre2test.c prints them. The first field tells the control word.
const CONTROL_NAMES: &[(u8, u32, &str)] = &[
    (1, CTL_AFTERTEXT, "aftertext"),
    (1, CTL_ALLAFTERTEXT, "allaftertext"),
    (1, CTL_ALLCAPTURES, "allcaptures"),
    (1, CTL_ALLUSEDTEXT, "allusedtext"),
    (2, CTL2_ALLVECTOR, "allvector"),
    (1, CTL_ALTGLOBAL, "altglobal"),
    (1, CTL_BINCODE, "bincode"),
    (2, CTL2_BSR_SET, "bsr"),
    (1, CTL_CALLOUT_CAPTURE, "callout_capture"),
    (2, CTL2_CALLOUT_EXTRA, "callout_extra"),
    (1, CTL_CALLOUT_INFO, "callout_info"),
    (1, CTL_CALLOUT_NONE, "callout_none"),
    (2, CTL2_CALLOUT_NO_WHERE, "callout_no_where"),
    (1, CTL_DFA, "dfa"),
    (1, CTL_EXPAND, "expand"),
    (1, CTL_FINDLIMITS, "find_limits"),
    (1, CTL_FINDLIMITS_NOHEAP, "find_limits_noheap"),
    (2, CTL2_FRAMESIZE, "framesize"),
    (1, CTL_FULLBINCODE, "fullbincode"),
    (1, CTL_GETALL, "getall"),
    (1, CTL_GLOBAL, "global"),
    (2, CTL2_HEAPFRAMES_SIZE, "heapframes_size"),
    (1, CTL_HEXPAT, "hex"),
    (1, CTL_INFO, "info"),
    (1, CTL_JITFAST, "jitfast"),
    (1, CTL_JITVERIFY, "jitverify"),
    (1, CTL_MARK, "mark"),
    (1, CTL_MEMORY, "memory"),
    (2, CTL2_NL_SET, "newline"),
    (1, CTL_NULLCONTEXT, "null_context"),
    (2, CTL2_NULL_REPLACEMENT, "null_replacement"),
    (2, CTL2_NULL_SUBJECT, "null_subject"),
    (2, CTL2_NULL_SUBSTITUTE_BUFFER, "null_substitute_buffer"),
    (
        2,
        CTL2_NULL_SUBSTITUTE_MATCH_DATA,
        "null_substitute_match_data",
    ),
    (1, CTL_POSIX, "posix"),
    (1, CTL_POSIX_NOSUB, "posix_nosub"),
    (1, CTL_PUSH, "push"),
    (1, CTL_PUSHCOPY, "pushcopy"),
    (1, CTL_PUSHTABLESCOPY, "pushtablescopy"),
    (1, CTL_STARTCHAR, "startchar"),
    (2, CTL2_SUBSTITUTE_CALLOUT, "substitute_callout"),
    (2, CTL2_SUBSTITUTE_CASE_CALLOUT, "substitute_case_callout"),
    (2, CTL2_SUBSTITUTE_EXTENDED, "substitute_extended"),
    (2, CTL2_SUBSTITUTE_LITERAL, "substitute_literal"),
    (2, CTL2_SUBSTITUTE_MATCHED, "substitute_matched"),
    (
        2,
        CTL2_SUBSTITUTE_OVERFLOW_LENGTH,
        "substitute_overflow_length",
    ),
    (
        2,
        CTL2_SUBSTITUTE_REPLACEMENT_ONLY,
        "substitute_replacement_only",
    ),
    (2, CTL2_SUBSTITUTE_UNKNOWN_UNSET, "substitute_unknown_unset"),
    (2, CTL2_SUBSTITUTE_UNSET_EMPTY, "substitute_unset_empty"),
    (1, CTL_USE_LENGTH, "use_length"),
    (1, CTL_UTF8_INPUT, "utf8_input"),
    (1, CTL_ZERO_TERMINATE, "zero_terminate"),
];

/// Lists the names of the set control bits after `before`, each with a space
/// in front. `show_controls()` in pcre2test.c.
pub(crate) fn show_controls(controls: u32, controls2: u32, before: &str) -> String {
    let mut text = String::from(before);
    for &(word, bit, name) in CONTROL_NAMES {
        let bits = if word == 1 { controls } else { controls2 };
        if bits & bit != 0 {
            text.push(' ');
            text.push_str(name);
        }
    }
    text
}

/// Why a modifier value was not stored.
enum SetError {
    /// The caller reports the item as an invalid value.
    InvalidValue,
    /// The message is already in the output.
    Reported,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifier_table_is_sorted_and_searchable() {
        assert!(MODLIST.windows(2).all(|pair| pair[0].name < pair[1].name));
        for modifier in MODLIST {
            let found = scan_modifiers(modifier.name.as_bytes()).unwrap();
            assert_eq!(found.name, modifier.name);
        }
        assert!(scan_modifiers(b"").is_none());
        assert!(scan_modifiers(b"after").is_none());
        assert!(scan_modifiers(b"aftertextx").is_none());
        assert_eq!(MODLIST.len(), 157);
    }

    #[test]
    fn single_letters_name_modifiers_without_data() {
        for &(_, name) in C1MODLIST {
            let modifier = scan_modifiers(name.as_bytes()).unwrap();
            assert!(matches!(modifier.kind, Kind::Ctl | Kind::Opt));
        }
    }

    /// Decodes a list in a fresh session and returns the session, the
    /// result and the messages.
    fn decode(list: &[u8], ctx: Ctx) -> (Session<'static>, bool, String) {
        let mut session = Session::new(b"");
        let ok = session.decode_modifiers(list, ctx);
        let messages = String::from_utf8(session.out.clone()).unwrap();
        (session, ok, messages)
    }

    fn failure(list: &[u8], ctx: Ctx) -> String {
        let (_, ok, messages) = decode(list, ctx);
        assert!(!ok);
        messages
    }

    #[test]
    fn single_letters_set_options_and_controls() {
        let (session, ok, messages) = decode(b"Bgimnsx\n", Ctx::Pat);
        assert!(ok && messages.is_empty());
        let shared = &session.pat_patctl.shared;
        assert_eq!(
            shared.options,
            PCRE2_CASELESS
                | PCRE2_MULTILINE
                | PCRE2_NO_AUTO_CAPTURE
                | PCRE2_DOTALL
                | PCRE2_EXTENDED
        );
        assert_eq!(shared.control, CTL_BINCODE | CTL_GLOBAL);
        // The defaults are untouched.
        assert_eq!(session.def_patctl.shared.options, 0);
    }

    #[test]
    fn second_x_means_extended_more() {
        let (session, ok, _) = decode(b"xx", Ctx::Pat);
        assert!(ok);
        assert_eq!(session.pat_patctl.shared.options, PCRE2_EXTENDED_MORE);
    }

    #[test]
    fn letters_for_the_compile_context_set_extra_options() {
        let (session, ok, _) = decode(b"ar", Ctx::Pat);
        assert!(ok);
        assert_eq!(
            session.pat_context.compile_extra_options(),
            PCRE2_EXTRA_ASCII_ALL | PCRE2_EXTRA_CASELESS_RESTRICT
        );
        assert_eq!(session.default_pat_context.compile_extra_options(), 0);
    }

    #[test]
    fn full_names_follow_letters_and_minus_clears() {
        let (session, ok, _) = decode(b"i,aftertext, dotall,-caseless,info \n", Ctx::Pat);
        assert!(ok);
        let shared = &session.pat_patctl.shared;
        assert_eq!(shared.options, PCRE2_DOTALL);
        assert_eq!(shared.control, CTL_AFTERTEXT | CTL_INFO);
    }

    #[test]
    fn letters_may_follow_full_names_when_no_letters_came_first() {
        let (session, ok, _) = decode(b"aftertext,ig", Ctx::Pat);
        assert!(ok);
        assert_eq!(session.pat_patctl.shared.options, PCRE2_CASELESS);
        assert_eq!(
            failure(b"i,g", Ctx::Pat),
            "** Unrecognized modifier \"g\"\n** Single-character modifiers must come first\n"
        );
        assert_eq!(
            failure(b"i,bogus", Ctx::Pat),
            "** Unrecognized modifier \"bogus\"\n"
        );
    }

    #[test]
    fn unknown_letters_and_names_are_reported() {
        assert_eq!(
            failure(b"iq \n", Ctx::Pat),
            "** Unrecognized modifier 'q' in modifier string \"iq\"\n"
        );
        assert_eq!(
            failure(b"aftertext=1", Ctx::Pat),
            "** Unrecognized modifier 'aftertext=1'\n"
        );
    }

    #[test]
    fn data_is_required_and_cannot_be_switched_off() {
        assert_eq!(
            failure(b"jitstack", Ctx::Pat),
            "** '=' expected after \"jitstack\"\n"
        );
        assert_eq!(
            failure(b"-jitstack=1", Ctx::Pat),
            "** '-' is not valid for \"jitstack\"\n"
        );
        assert_eq!(
            failure(b"jitstack=1x", Ctx::Pat),
            "** Comma expected after modifier item \"jitstack\"\n"
        );
    }

    #[test]
    fn modifiers_are_checked_against_the_kind_of_list() {
        assert_eq!(
            failure(b"offset=1", Ctx::Pat),
            "** \"offset\" is not valid here\n"
        );
        assert_eq!(
            failure(b"mark", Ctx::DefPat),
            "** \"mark\" is not valid here\n"
        );
        assert_eq!(failure(b"i", Ctx::Dat), "** /i is not valid here\n");
        assert_eq!(
            failure(b"newline=cr", Ctx::PopPat),
            "** \"newline\" is not valid here\n"
        );
        assert_eq!(
            failure(b"match_limit=5", Ctx::Pat),
            "** \"match_limit\" is not valid here\n"
        );
        // A pattern-or-data modifier goes to the pattern or to the data.
        let (session, ok, _) = decode(b"mark,anchored", Ctx::Pat);
        assert!(ok);
        assert_eq!(session.pat_patctl.shared.control, CTL_MARK);
        let (session, ok, _) = decode(b"mark,anchored", Ctx::DefDat);
        assert!(ok);
        assert_eq!(session.def_datctl.shared.control, CTL_MARK);
        assert_eq!(session.def_datctl.shared.options, PCRE2_ANCHORED);
        assert_eq!(session.dat_datctl.shared.control, 0);
    }

    #[test]
    fn popped_patterns_refuse_options_and_some_controls() {
        let (session, ok, _) = decode(b"info,mark", Ctx::PopPat);
        assert!(ok);
        assert_eq!(session.pat_patctl.shared.control, CTL_INFO | CTL_MARK);
        assert_eq!(
            failure(b"caseless", Ctx::PopPat),
            "** \"caseless\" is not valid here\n"
        );
        assert_eq!(
            failure(b"info,push", Ctx::PopPat),
            "** \"push\" is not valid here\n"
        );
        assert_eq!(
            failure(b"tables=1", Ctx::PopPat),
            "** \"tables\" is not valid here\n"
        );
    }

    #[test]
    fn perl_tests_allow_marked_modifiers_only() {
        let mut session = Session::new(b"");
        session.restrict_for_perl_test = true;
        assert!(session.decode_modifiers(b"gi,aftertext,utf", Ctx::Pat));
        assert!(!session.decode_modifiers(b"info", Ctx::Pat));
        assert!(!session.decode_modifiers(b"I", Ctx::Pat));
        assert_eq!(
            String::from_utf8(session.out.clone()).unwrap(),
            "** \"info\" is not allowed in a Perl-compatible test\n\
             ** \"info\" is not allowed in a Perl-compatible test\n"
        );
    }

    #[test]
    fn numbers_are_stored_and_range_checked() {
        let (session, ok, _) = decode(
            b"jitstack=4294967294,parens_nest_limit=10,max_pattern_length=7,stackguard=3,\
              regerror_buffsize=-5,jit",
            Ctx::Pat,
        );
        assert!(ok);
        assert_eq!(session.pat_patctl.shared.jitstack, u32::MAX - 1);
        assert_eq!(session.pat_context.parens_nest_limit(), 10);
        assert_eq!(session.pat_context.max_pattern_length(), 7);
        assert_eq!(session.pat_patctl.stackguard_test, 3);
        assert_eq!(session.pat_patctl.regerror_buffsize, -5);
        assert_eq!(session.pat_patctl.jit, 7);
        assert_eq!(session.default_pat_context.parens_nest_limit(), 220);

        let (session, ok, _) = decode(b"jit=2", Ctx::Pat);
        assert!(ok);
        assert_eq!(session.pat_patctl.jit, 2);

        for list in [
            &b"jitstack=4294967296"[..],
            b"jitstack=-1",
            b"jitstack= 1",
            b"regerror_buffsize=2147483648",
            b"regerror_buffsize=-2147483649",
            b"regerror_buffsize=x",
            b"max_pattern_length=18446744073709551615",
            b"max_pattern_length=x",
        ] {
            let name = String::from_utf8_lossy(list).into_owned();
            assert_eq!(
                failure(list, Ctx::Pat),
                format!("** Invalid value in \"{name}\"\n")
            );
        }
        assert_eq!(
            failure(b"regerror_buffsize=-", Ctx::Pat),
            "** Comma expected after modifier item \"regerror_buffsize\"\n"
        );
    }

    #[test]
    fn match_context_and_subject_numbers_are_stored() {
        let (session, ok, _) = decode(
            b"match_limit=1,depth_limit=2,heap_limit=3,offset_limit=4,offset=5,ovector=6,\
              callout_data=-7,recursion_limit=8",
            Ctx::Dat,
        );
        assert!(ok);
        assert_eq!(session.dat_context.match_limit(), 1);
        assert_eq!(session.dat_context.depth_limit(), 8);
        assert_eq!(session.dat_context.heap_limit(), 3);
        assert_eq!(session.dat_context.offset_limit(), 4);
        assert_eq!(session.dat_datctl.offset, 5);
        assert_eq!(session.dat_datctl.oveccount, 6);
        assert_eq!(session.dat_datctl.callout_data, -7);
        assert_eq!(session.default_dat_context.match_limit(), 10_000_000);
    }

    #[test]
    fn pairs_take_one_or_two_numbers() {
        let (session, ok, _) = decode(
            b"callout_fail=3,callout_error=4:5,posix_startend=6:",
            Ctx::Dat,
        );
        assert!(ok);
        assert_eq!(session.dat_datctl.cfail, [3, 0]);
        assert_eq!(session.dat_datctl.cerror, [4, 5]);
        assert_eq!(session.dat_datctl.startend, [6, 0]);

        // The first number stays stored when the second is invalid.
        let (session, ok, messages) = decode(b"callout_fail=3:4294967296", Ctx::DefDat);
        assert!(!ok);
        assert_eq!(
            messages,
            "** Invalid value in \"callout_fail=3:4294967296\"\n"
        );
        assert_eq!(session.def_datctl.cfail, [3, CFORE_UNSET]);
        assert_eq!(
            failure(b"callout_fail=:1", Ctx::Dat),
            "** Invalid value in \"callout_fail=:1\"\n"
        );
    }

    #[test]
    fn newline_and_bsr_set_the_context_and_a_flag() {
        let (session, ok, _) = decode(b"newline=CRLF,bsr=anycrlf", Ctx::Pat);
        assert!(ok);
        assert_eq!(session.pat_context.newline(), PCRE2_NEWLINE_CRLF);
        assert_eq!(session.pat_context.bsr(), PCRE2_BSR_ANYCRLF);
        assert_eq!(
            session.pat_patctl.shared.control2,
            CTL2_NL_SET | CTL2_BSR_SET
        );

        let (session, ok, _) = decode(
            b"newline=nul,bsr=anycrlf,newline=default,bsr=Default",
            Ctx::DefPat,
        );
        assert!(ok);
        assert_eq!(session.default_pat_context.newline(), PCRE2_NEWLINE_LF);
        assert_eq!(session.default_pat_context.bsr(), PCRE2_BSR_UNICODE);
        assert_eq!(session.def_patctl.shared.control2, 0);

        assert_eq!(
            failure(b"newline=any2", Ctx::Pat),
            "** Invalid value in \"newline=any2\"\n"
        );
        assert_eq!(
            failure(b"bsr=unicod", Ctx::Pat),
            "** Invalid value in \"bsr=unicod\"\n"
        );
    }

    #[test]
    fn optimization_directives_reach_the_context() {
        let (session, ok, _) = decode(b"optimization_none,start_optimize", Ctx::Pat);
        assert!(ok);
        assert_eq!(session.pat_context.optimization_flags(), 4);
        let (session, ok, _) = decode(b"auto_possess_off", Ctx::Pat);
        assert!(ok);
        assert_eq!(session.pat_context.optimization_flags(), 6);
    }

    #[test]
    fn convert_types_combine_and_may_be_shortened() {
        let (session, ok, _) = decode(b"convert=glob:glob_no_starstar", Ctx::Pat);
        assert!(ok);
        assert_eq!(
            session.pat_patctl.convert_type,
            PCRE2_CONVERT_GLOB_NO_STARSTAR
        );

        let (session, ok, _) = decode(b"convert=POSIX,convert_length=9", Ctx::Pat);
        assert!(ok);
        assert_eq!(session.pat_patctl.convert_type, PCRE2_CONVERT_POSIX_BASIC);
        assert_eq!(session.pat_patctl.convert_length, 9);

        let (session, ok, _) = decode(b"convert=glob,convert=unset", Ctx::Pat);
        assert!(ok);
        assert_eq!(session.pat_patctl.convert_type, CONVERT_UNSET);

        assert_eq!(
            failure(b"convert=glob:bogus", Ctx::Pat),
            "** Invalid value in \"convert=glob:bogus\"\n"
        );
        assert_eq!(
            failure(b"convert=globx", Ctx::Pat),
            "** Invalid value in \"convert=globx\"\n"
        );
    }

    #[test]
    fn single_characters_are_stored_as_code_points() {
        let (session, ok, _) = decode(b"convert_glob_escape=!,convert_glob_separator=.", Ctx::Pat);
        assert!(ok);
        assert_eq!(session.pat_patctl.convert_glob_escape, u32::from(b'!'));
        assert_eq!(session.pat_patctl.convert_glob_separator, u32::from(b'.'));
        assert_eq!(
            failure(b"convert_glob_escape=ab", Ctx::Pat),
            "** Comma expected after modifier item \"convert_glob_escape\"\n"
        );
    }

    #[test]
    fn strings_are_stored_up_to_their_limit() {
        let (session, ok, _) = decode(b"replace=a b=c,locale=fr_FR \n", Ctx::Pat);
        assert!(ok);
        assert_eq!(
            session.pat_patctl.shared.replacement.as_deref(),
            Some(&b"a b=c"[..])
        );
        assert_eq!(session.pat_patctl.locale.as_deref(), Some(&b"fr_FR"[..]));

        let (session, ok, _) = decode(b"replace=", Ctx::Dat);
        assert!(ok);
        assert_eq!(
            session.dat_datctl.shared.replacement.as_deref(),
            Some(&b""[..])
        );

        let mut list = b"replace=".to_vec();
        list.extend([b'x'; 99]);
        assert!(decode(&list, Ctx::Pat).1);
        list.push(b'x');
        assert_eq!(
            failure(&list, Ctx::Pat),
            "** Overlong value for \"replace\" (max 99 code units)\n"
        );
    }

    #[test]
    fn copy_and_get_collect_numbers() {
        let (session, ok, _) = decode(b"copy=1,copy=2,get=0", Ctx::Dat);
        assert!(ok);
        assert_eq!(session.dat_datctl.copy_numbers[..3], [1, 2, -1]);
        assert_eq!(session.dat_datctl.get_numbers[..2], [0, -1]);

        // A negative number restarts the list.
        let (session, ok, _) = decode(b"copy=1,copy=2,copy=-1,copy=5", Ctx::Dat);
        assert!(ok);
        assert_eq!(session.dat_datctl.copy_numbers[..2], [5, -1]);

        let nine = b"get=1,get=2,get=3,get=4,get=5,get=6,get=7,get=8,get=9".to_vec();
        let (session, ok, _) = decode(&nine, Ctx::Dat);
        assert!(ok);
        assert_eq!(
            session.dat_datctl.get_numbers,
            [1, 2, 3, 4, 5, 6, 7, 8, 9, -1]
        );
        let mut ten = nine;
        ten.extend_from_slice(b",get=10");
        assert_eq!(
            failure(&ten, Ctx::Dat),
            "** Too many numeric \"get\" modifiers\n"
        );
    }

    #[test]
    fn copy_and_get_collect_names() {
        let (session, ok, _) = decode(b"copy=one,copy=two,get=three", Ctx::Dat);
        assert!(ok);
        assert_eq!(&session.dat_datctl.copy_names[..9], b"one\0two\0\0");
        assert_eq!(&session.dat_datctl.get_names[..7], b"three\0\0");

        // An empty name restarts the list.
        let (session, ok, _) = decode(b"copy=one,copy=,copy=x", Ctx::Dat);
        assert!(ok);
        assert_eq!(&session.dat_datctl.copy_names[..3], b"x\0\0");

        // 62 characters and the two zeros fill the room exactly.
        let mut list = b"get=".to_vec();
        list.extend([b'n'; 62]);
        assert!(decode(&list, Ctx::Dat).1);
        list.push(b'n');
        assert_eq!(
            failure(&list, Ctx::Dat),
            "** Too many characters in named \"get\" modifiers\n"
        );
        let mut list = b"get=".to_vec();
        list.extend([b'n'; 129]);
        assert_eq!(
            failure(&list, Ctx::Dat),
            "** Group name in \"get\" is too long\n"
        );
        assert_eq!(
            failure(
                b"get=abcdefghijklmnopqrstuvwxyzabcdef,get=abcdefghijklmnopqrstuvwxyzabcd",
                Ctx::Dat
            ),
            "** Too many characters in named \"get\" modifiers\n"
        );
    }

    #[test]
    fn empty_lists_and_stray_separators_are_accepted() {
        for list in [&b""[..], b"\n", b" , ,\n", b"-", b"aftertext,,i"] {
            let (_, ok, messages) = decode(list, Ctx::Pat);
            assert!(ok, "{messages}");
        }
    }

    #[test]
    fn controls_are_listed_in_the_order_of_the_original() {
        assert_eq!(
            show_controls(CTL_PUSH | CTL_PUSHCOPY | CTL_AFTERTEXT, CTL2_NL_SET, "x:"),
            "x: aftertext newline push pushcopy"
        );
        assert_eq!(show_controls(0, 0, "x"), "x");
        // Every bit that a modifier or the driver sets has a name.
        let named1 = CONTROL_NAMES
            .iter()
            .filter(|&&(word, _, _)| word == 1)
            .fold(0, |bits, &(_, bit, _)| bits | bit);
        assert_eq!(named1, u32::MAX);
    }

    /// Everything that a modifier list can change.
    fn state(session: &Session) -> String {
        format!(
            "{:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?}",
            session.default_pat_context,
            session.pat_context,
            session.default_dat_context,
            session.dat_context,
            session.def_patctl,
            session.pat_patctl,
            session.def_datctl,
            session.dat_datctl
        )
    }

    #[test]
    fn every_table_entry_reaches_a_field() {
        for m in MODLIST {
            let values: &[&str] = match m.kind {
                Kind::Ctl | Kind::Opt | Kind::Optmz => &[""],
                Kind::Bsr => &["=anycrlf"],
                Kind::Chr => &["=!"],
                Kind::Con => &["=glob"],
                Kind::Nl => &["=cr"],
                Kind::Str => &["=abc"],
                Kind::Nn => &["=3", "=abc"],
                Kind::In2 | Kind::Ins | Kind::Int | Kind::Ind | Kind::Siz => &["=3"],
            };
            let contexts: &[Ctx] = match m.which {
                Which::Ctc | Which::Pat | Which::Patp => &[Ctx::Pat],
                Which::Ctm | Which::Dat | Which::Datp => &[Ctx::Dat],
                Which::Pd | Which::Pnd | Which::Pndp => &[Ctx::Pat, Ctx::Dat],
            };
            // An optimization directive may ask for what is set already, so
            // it is tried on a context without optimizations as well.
            let preludes: &[&str] = match m.kind {
                Kind::Optmz => &["", "optimization_none"],
                _ => &[""],
            };
            for value in values {
                for &ctx in contexts {
                    let item = format!("{}{value}", m.name);
                    let changed = preludes.iter().any(|prelude| {
                        let mut session = Session::new(b"");
                        assert!(session.decode_modifiers(prelude.as_bytes(), ctx));
                        let before = state(&session);
                        assert!(session.decode_modifiers(item.as_bytes(), ctx), "{item}");
                        state(&session) != before
                    });
                    assert!(changed, "{item} changes nothing");
                }
            }
        }
    }

    #[test]
    fn control_structures_start_like_in_the_original() {
        let pattern = PatCtl::default();
        assert_eq!(pattern.convert_type, CONVERT_UNSET);
        assert_eq!(pattern.convert_length, CONVERT_UNSET);
        assert_eq!(pattern.regerror_buffsize, -1);
        assert!(pattern.locale.is_none() && pattern.shared.replacement.is_none());
        assert_eq!(
            (pattern.jit, pattern.stackguard_test, pattern.tables_id),
            (0, 0, 0)
        );

        let data = DatCtl::default();
        assert_eq!(data.oveccount, 15);
        assert_eq!(data.copy_numbers[0], -1);
        assert_eq!(data.get_numbers[0], -1);
        assert_eq!(data.startend, [u32::MAX; 2]);
        assert_eq!(data.cerror, [u32::MAX; 2]);
        assert_eq!(data.cfail, [u32::MAX; 2]);
        assert_eq!((data.offset, data.callout_data), (0, 0));
        assert!(data.substitute_subject.is_none() && data.shared.replacement.is_none());
    }

    #[test]
    fn a_space_ends_a_value() {
        let (session, ok, _) = decode(b"jitstack=1 i", Ctx::Pat);
        assert!(ok);
        assert_eq!(session.pat_patctl.shared.jitstack, 1);
        assert_eq!(session.pat_patctl.shared.options, PCRE2_CASELESS);
    }

    #[test]
    fn minus_is_ignored_where_the_original_ignores_it() {
        let (session, ok, _) = decode(b"-jit", Ctx::Pat);
        assert!(ok);
        assert_eq!(session.pat_patctl.jit, 7);
        let (session, ok, _) = decode(b"-optimization_none", Ctx::Pat);
        assert!(ok);
        assert_eq!(session.pat_context.optimization_flags(), 0);
    }

    #[test]
    fn empty_convert_name_selects_the_first_type() {
        let (session, ok, _) = decode(b"convert=", Ctx::Pat);
        assert!(ok);
        assert_eq!(session.pat_patctl.convert_type, PCRE2_CONVERT_GLOB);
        let (session, ok, _) = decode(b"convert=posix_e:", Ctx::Pat);
        assert!(ok);
        assert_eq!(
            session.pat_patctl.convert_type,
            PCRE2_CONVERT_POSIX_EXTENDED | PCRE2_CONVERT_GLOB
        );
    }

    #[test]
    fn popped_patterns_refuse_what_changes_the_compiled_code() {
        for (list, name) in [
            (&b"use_length"[..], "use_length"),
            (b"hex", "hex"),
            (b"locale=C", "locale"),
        ] {
            assert_eq!(
                failure(list, Ctx::PopPat),
                format!("** \"{name}\" is not valid here\n")
            );
        }
        // A list of letters is not checked.
        let (session, ok, _) = decode(b"i", Ctx::PopPat);
        assert!(ok);
        assert_eq!(session.pat_patctl.shared.options, PCRE2_CASELESS);
    }

    #[test]
    fn pattern_or_data_modifiers_fit_default_patterns_by_their_kind() {
        let (session, ok, _) = decode(b"anchored,memory", Ctx::DefPat);
        assert!(ok);
        assert_eq!(session.def_patctl.shared.options, PCRE2_ANCHORED);
        assert_eq!(session.def_patctl.shared.control, CTL_MEMORY);
        assert_eq!(
            failure(b"replace=x", Ctx::DefPat),
            "** \"replace\" is not valid here\n"
        );
    }

    #[test]
    fn empty_character_value_sees_the_cut_off_white_space() {
        // The original steps over the end of the string and meets the second
        // of the white space characters that it cut off.
        assert_eq!(
            failure(b"convert_glob_escape= \t\n", Ctx::Pat),
            "** Comma expected after modifier item \"convert_glob_escape\"\n"
        );
        assert_eq!(
            failure(b"convert_glob_separator=\r\r\n", Ctx::Pat),
            "** Comma expected after modifier item \"convert_glob_separator\"\n"
        );
        for list in [
            &b"convert_glob_escape="[..],
            b"convert_glob_escape=\n",
            b"convert_glob_escape= \n",
            b"convert_glob_escape=\t  \n",
        ] {
            let (session, ok, _) = decode(list, Ctx::Pat);
            assert!(ok);
            assert_eq!(session.pat_patctl.convert_glob_escape, 0);
        }
    }

    #[test]
    fn all_controls_are_listed_like_in_the_original() {
        assert_eq!(
            show_controls(u32::MAX, u32::MAX, ""),
            " aftertext allaftertext allcaptures allusedtext allvector altglobal bincode bsr \
             callout_capture callout_extra callout_info callout_none callout_no_where dfa expand \
             find_limits find_limits_noheap framesize fullbincode getall global heapframes_size \
             hex info jitfast jitverify mark memory newline null_context null_replacement \
             null_subject null_substitute_buffer null_substitute_match_data posix posix_nosub \
             push pushcopy \
             pushtablescopy startchar substitute_callout substitute_case_callout \
             substitute_extended substitute_literal substitute_matched \
             substitute_overflow_length substitute_replacement_only substitute_unknown_unset \
             substitute_unset_empty use_length utf8_input zero_terminate"
        );
    }

    #[test]
    fn strtoul_follows_the_c_function() {
        assert_eq!(strtoul(b"123,"), (123, 3, false));
        assert_eq!(strtoul(b"  +7x"), (7, 4, false));
        assert_eq!(strtoul(b"abc"), (0, 0, false));
        assert_eq!(strtoul(b"-"), (0, 0, false));
        assert_eq!(strtoul(b""), (0, 0, false));
        // The limits are those of the unsigned long of the target.
        assert_eq!(strtoul(b"-1"), (ULONG_MAX, 2, false));
        assert_eq!(strtoul(b"-2"), (ULONG_MAX - 1, 2, false));
        assert_eq!(strtoul(b"4294967295"), (u64::from(u32::MAX), 10, false));
        assert_eq!(strtoul(b"18446744073709551616"), (ULONG_MAX, 20, true));
        assert_eq!(strtoul(b"99999999999999999999999"), (ULONG_MAX, 23, true));
        // The greatest value of 32 bits is valid, the next one is not.
        let overflow = |text: &[u8]| {
            let (value, _, range) = strtoul(text);
            u32_overflow(value, range)
        };
        assert!(!overflow(b"4294967295"));
        assert!(overflow(b"4294967296"));
        assert!(overflow(b"18446744073709551616"));
    }

    #[test]
    fn strtol_follows_the_c_function() {
        assert_eq!(strtol(b"123,"), (123, 3, false));
        assert_eq!(strtol(b"-45:"), (-45, 3, false));
        assert_eq!(strtol(b"-x"), (0, 0, false));
        // The limits are those of the long of the target.
        assert_eq!(strtol(b"9223372036854775808"), (LONG_MAX, 19, true));
        assert_eq!(strtol(b"-9223372036854775809"), (LONG_MIN, 20, true));
        // The bounds of 32 bits are valid, the numbers past them are not.
        let overflow = |text: &[u8]| {
            let (value, _, range) = strtol(text);
            s32_overflow(value, range)
        };
        assert!(!overflow(b"2147483647"));
        assert!(!overflow(b"-2147483648"));
        assert!(overflow(b"2147483648"));
        assert!(overflow(b"-2147483649"));
        assert!(overflow(b"9223372036854775808"));
    }
}

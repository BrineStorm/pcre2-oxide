#! /usr/bin/env python3

# Generates the Unicode tables of the port from the Unicode data files that
# the original keeps in maint/Unicode.tables. The logic follows the scripts
# GenerateCommon.py, GenerateUcd.py, GenerateUcpHeader.py and
# GenerateUcpTables.py of the original, and the output has the same numbers
# as pcre2_ucd.c, pcre2_ucp.h and pcre2_ucptables_inc.h.
#
# Run it from any directory with Python 3. It needs the original in upstream/
# and writes three files into crates/pcre2/src/ucd/.
#
#   data.rs       the records, the two stages of the index and the sets
#   ucp.rs        the values of the properties
#   ucptables.rs  the table of property names
#
# The tables are described at the start of GenerateUcd.py of the original.

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DATA = ROOT / "upstream" / "maint" / "Unicode.tables"
OUT = ROOT / "crates" / "pcre2" / "src" / "ucd"

MAX_UNICODE = 0x110000

# The block size that the access functions assume, UCD_BLOCK_SIZE.
BLOCK_SIZE = 128


# ---------------------------------------------------------------------------
#                 DATA LISTS, AFTER GenerateCommon.py
# ---------------------------------------------------------------------------

# Bidi classes of DerivedBidiClass.txt, the short and the long identifier.

bidi_classes = [
    ("AL", "Arabic_Letter"),
    ("AN", "Arabic_Number"),
    ("B", "Paragraph_Separator"),
    ("BN", "Boundary_Neutral"),
    ("CS", "Common_Separator"),
    ("EN", "European_Number"),
    ("ES", "European_Separator"),
    ("ET", "European_Terminator"),
    ("FSI", "First_Strong_Isolate"),
    ("L", "Left_To_Right"),
    ("LRE", "Left_To_Right_Embedding"),
    ("LRI", "Left_To_Right_Isolate"),
    ("LRO", "Left_To_Right_Override"),
    ("NSM", "Nonspacing_Mark"),
    ("ON", "Other_Neutral"),
    ("PDF", "Pop_Directional_Format"),
    ("PDI", "Pop_Directional_Isolate"),
    ("R", "Right_To_Left"),
    ("RLE", "Right_To_Left_Embedding"),
    ("RLI", "Right_To_Left_Isolate"),
    ("RLO", "Right_To_Left_Override"),
    ("S", "Segment_Separator"),
    ("WS", "White_Space"),
]

# Particular categories with their descriptions. The table catposstab of
# pcre2_auto_possess.c depends on this order.

category_names = [
    ("Cc", "Control"),
    ("Cf", "Format"),
    ("Cn", "Unassigned"),
    ("Co", "Private use"),
    ("Cs", "Surrogate"),
    ("Ll", "Lower case letter"),
    ("Lm", "Modifier letter"),
    ("Lo", "Other letter"),
    ("Lt", "Title case letter"),
    ("Lu", "Upper case letter"),
    ("Mc", "Spacing mark"),
    ("Me", "Enclosing mark"),
    ("Mn", "Non-spacing mark"),
    ("Nd", "Decimal number"),
    ("Nl", "Letter number"),
    ("No", "Other number"),
    ("Pc", "Connector punctuation"),
    ("Pd", "Dash punctuation"),
    ("Pe", "Close punctuation"),
    ("Pf", "Final punctuation"),
    ("Pi", "Initial punctuation"),
    ("Po", "Other punctuation"),
    ("Ps", "Open punctuation"),
    ("Sc", "Currency symbol"),
    ("Sk", "Modifier symbol"),
    ("Sm", "Mathematical symbol"),
    ("So", "Other symbol"),
    ("Zl", "Line separator"),
    ("Zp", "Paragraph separator"),
    ("Zs", "Space separator"),
]

# Grapheme break properties. Extended_Pictographic comes from emoji-data.txt
# and stands here to get its index.

break_properties = [
    ("CR", ""),
    ("LF", ""),
    ("Control", ""),
    ("Extend", ""),
    ("Prepend", ""),
    ("SpacingMark", ""),
    ("L", "Hangul syllable type L"),
    ("V", "Hangul syllable type V"),
    ("T", "Hangul syllable type T"),
    ("LV", "Hangul syllable type LV"),
    ("LVT", "Hangul syllable type LVT"),
    ("Regional_Indicator", ""),
    ("Other", ""),
    ("ZWJ", ""),
    ("Extended_Pictographic", ""),
]

# The files with the names of Boolean properties, the patterns of the names
# to ignore and the names to add.

bool_propsfiles = ["PropList.txt", "DerivedCoreProperties.txt", "emoji-data.txt"]
bool_propsignore = [r"^Other_", r"^Hyphen$"]
bool_propsextras = ["ASCII", "Bidi_Mirrored"]


# ---------------------------------------------------------------------------
#                        READING THE DATA FILES
# ---------------------------------------------------------------------------

def data_lines(filename):
    path = DATA / filename
    try:
        with open(path, "r", encoding="utf-8") as file:
            return file.readlines()
    except IOError:
        sys.exit(f"** Couldn't open {path}, clone the original into upstream/")


# The fields of a line without its comment.

def fields(line):
    line = re.sub(r"#.*", "", line)
    return list(map(str.strip, line.split(";")))


# The first and the last code point of the first field of a line.

def code_range(field):
    m = re.match(r"([0-9a-fA-F]+)(\.\.([0-9a-fA-F]+))?$", field)
    first = int(m.group(1), 16)
    last = first if m.group(3) is None else int(m.group(3), 16)
    return first, last


# The names of the Boolean properties, in the order of their numbers.

def get_bool_properties():
    bplist = []
    bplast = ""
    for filename in bool_propsfiles:
        for line in data_lines(filename):
            data = fields(line)
            if len(data) <= 1 or data[1] == bplast:
                continue
            bplast = data[1]
            if any(re.match(pat, bplast) for pat in bool_propsignore):
                continue
            if bplast not in bplist:
                bplist.append(bplast)
    bplist.extend(bool_propsextras)
    bplist.sort()
    return bplist


# The names of the scripts in the order of Scripts.txt, and the abbreviations
# of the scripts and of the Boolean properties.

def collect_property_names(bool_properties):
    script_names = ["Unknown"]
    abbreviations = {}

    names_re = re.compile(r"^[0-9A-F]{4,6}(?:\.\.[0-9A-F]{4,6})? +; ([A-Za-z_]+) #")
    last_script_name = ""
    for line in data_lines("Scripts.txt"):
        m = names_re.match(line)
        if m is None or m.group(1) == last_script_name:
            continue
        last_script_name = m.group(1)
        script_names.append(last_script_name)

    # A line can have a comment, so a split around the semicolons is not
    # enough.
    value_alias_re = re.compile(
        r" *([A-Za-z_]+) *; *([A-Za-z_]+) *; *([A-Za-z_]+)(?: *; *([A-Za-z_ ]+))?")
    for line in data_lines("PropertyValueAliases.txt"):
        m = value_alias_re.match(line)
        if m is None or m.group(1) != "sc":
            continue
        if m.group(2) == m.group(3):
            abbreviations[m.group(3)] = ()
        elif m.group(4) is None:
            abbreviations[m.group(3)] = (m.group(2),)
        else:
            abbreviations[m.group(3)] = (m.group(2), m.group(4))

    bin_alias_re = re.compile(r" *([A-Za-z_]+) *; *([A-Za-z_]+)(?: *; *([A-Za-z_]+))?")
    for line in data_lines("PropertyAliases.txt"):
        m = bin_alias_re.match(line)
        if m is None:
            continue
        if m.group(2) != m.group(1) and m.group(2) in bool_properties:
            if m.group(3) is None:
                abbreviations[m.group(2)] = (m.group(1),)
            else:
                abbreviations[m.group(2)] = (m.group(1), m.group(3))

    return script_names, abbreviations


# Puts the scripts that occur in a script extension list first. Unknown and
# the rest follow. The number of a script is its index in the new list.

def reorder_scripts(script_names, abbreviations):
    script_abbrevs = []
    for name in script_names:
        abbrevs = abbreviations[name]
        script_abbrevs.append(name if len(abbrevs) == 0 else abbrevs[0])

    extended = set()
    names_re = re.compile(
        r"^[0-9A-F]{4,6}(?:\.\.[0-9A-F]{4,6})? +; ([A-Za-z_ ]+[A-Za-z]) +#")
    for line in data_lines("ScriptExtensions.txt"):
        m = names_re.match(line)
        if m is not None:
            extended.update(m.group(1).split(" "))

    order = [i for i, abbrev in enumerate(script_abbrevs) if abbrev in extended]
    order += [i for i, abbrev in enumerate(script_abbrevs) if abbrev not in extended]
    return [script_names[i] for i in order], [script_abbrevs[i] for i in order]


# Reads a table of one value for every character and checks that all the
# files belong to one version of Unicode.

unicode_version = ""

def read_table(filename, get_value, default_value):
    global unicode_version

    lines = data_lines(filename)
    file_base = filename[:-len(".txt")]
    m = re.match(r"^# " + re.escape(file_base) + r"-(\d+\.\d+\.\d+)\.txt$", lines[0])
    version = m.group(1)
    if unicode_version == "":
        unicode_version = version
    elif unicode_version != version:
        print(f"WARNING: Unicode version differs in {filename}", file=sys.stderr)

    table = [default_value] * MAX_UNICODE
    for line in lines[1:]:
        if file_base == "DerivedBidiClass":
            line = re.sub(r"# @missing: ", "", line)
        chardata = fields(line)
        if len(chardata) <= 1:
            continue
        value = get_value(chardata)
        if value is None:
            continue
        first, last = code_range(chardata[0])
        for i in range(first, last + 1):
            if file_base == "CaseFolding" and table[i] != default_value:
                print(f"WARNING: multiple rules for other_case[0x{i:X}]", file=sys.stderr)
            table[i] = value
    return table


# ---------------------------------------------------------------------------
#                 BUILDING THE TABLES, AFTER GenerateUcd.py
# ---------------------------------------------------------------------------

# The number of bytes of the smallest unsigned C type for the values of a
# table. The original chooses the block size by this measure.

def type_size(table):
    maxval = max(table)
    if min(table) < 0 or maxval > 0xffffffff:
        raise OverflowError("Too large to fit into C types")
    return 1 if maxval <= 0xff else 2 if maxval <= 0xffff else 4


# Compresses a table into the two stages.

def compress_table(table, block_size):
    blocks = {}
    stage1 = []
    stage2 = []
    for i in range(0, len(table), block_size):
        block = tuple(table[i:i + block_size])
        start = blocks.get(block)
        if start is None:
            start = len(stage2) // block_size
            stage2 += block
            blocks[block] = start
        stage1.append(start)
    return stage1, stage2


# Extracts the unique combinations of properties into records.

def combine_tables(*tables):
    records = {}
    index = []
    for t in zip(*tables):
        i = records.get(t)
        if i is None:
            i = records[t] = len(records)
        index.append(i)
    return index, list(records.keys())


class Tables:
    pass


def build_tables():
    t = Tables()

    t.bool_properties = get_bool_properties()
    t.bool_props_list_item_size = (len(t.bool_properties) + 31) // 32

    script_names, t.abbreviations = collect_property_names(t.bool_properties)
    t.script_names, script_abbrevs = reorder_scripts(script_names, t.abbreviations)
    t.script_list_item_size = (t.script_names.index("Unknown") + 31) // 32

    t.general_category_names = sorted(set(name[0] for name, _ in category_names))

    bidi_short = [short for short, _ in bidi_classes]
    bidi_long = [long for _, long in bidi_classes]
    break_names = [name for name, _ in break_properties]
    category_short = [name for name, _ in category_names]

    def get_names(enum):
        return lambda chardata: enum.index(chardata[1])

    def get_bidi(chardata):
        if len(chardata[1]) > 3:
            return bidi_long.index(chardata[1])
        return bidi_short.index(chardata[1])

    def get_other_case(chardata):
        if chardata[1] == "C" or chardata[1] == "S":
            return int(chardata[2], 16) - int(chardata[0], 16)
        return None

    # The list of unique script extension lists. The first one is empty and
    # serves the characters without script extensions.
    t.script_lists = [()]

    def get_script_extension(chardata):
        extension = tuple(script_abbrevs.index(abbrev) for abbrev in chardata[1].split(" "))
        if extension not in t.script_lists[1:]:
            t.script_lists.append(extension)
        return t.script_lists.index(extension, 1) * t.script_list_item_size

    script = read_table("Scripts.txt", get_names(t.script_names),
                        t.script_names.index("Unknown"))
    category = read_table("DerivedGeneralCategory.txt", get_names(category_short),
                          category_short.index("Cn"))
    break_props = read_table("GraphemeBreakProperty.txt", get_names(break_names),
                             break_names.index("Other"))
    other_case = read_table("CaseFolding.txt", get_other_case, 0)
    bidi_class = read_table("DerivedBidiClass.txt", get_bidi, bidi_short.index("L"))

    # Extended_Pictographic of emoji-data.txt becomes a grapheme break
    # property. The default of all these characters is Other.
    for line in data_lines("emoji-data.txt"):
        chardata = fields(line)
        if len(chardata) <= 1 or chardata[1] != "Extended_Pictographic":
            continue
        first, last = code_range(chardata[0])
        for i in range(first, last + 1):
            if break_props[i] != break_names.index("Other"):
                print(f"WARNING: Emoji 0x{i:x} has break property "
                      f"{break_names[break_props[i]]}, not 'Other'", file=sys.stderr)
            break_props[i] = break_names.index("Extended_Pictographic")

    # The script extension value shares a field with the bidi class.
    scriptx_bidi_class = read_table("ScriptExtensions.txt", get_script_extension, 0)
    for i in range(MAX_UNICODE):
        scriptx_bidi_class[i] |= bidi_class[i] << 11

    # The Boolean properties of every character.
    bprops = [[] for _ in range(MAX_UNICODE)]
    for filename in bool_propsfiles:
        for line in data_lines(filename):
            data = fields(line)
            if len(data) <= 1 or data[1] not in t.bool_properties:
                continue
            ix = t.bool_properties.index(data[1])
            first, last = code_range(data[0])
            for i in range(first, last + 1):
                bprops[i].append(ix)

    # No file lists the ASCII property.
    ix = t.bool_properties.index("ASCII")
    for i in range(128):
        bprops[i].append(ix)

    # Bidi_Mirrored is deduced from the file of the mirrored characters.
    ix = t.bool_properties.index("Bidi_Mirrored")
    for line in data_lines("BidiMirroring.txt"):
        data = fields(line)
        if len(data) > 1:
            bprops[int(data[0], 16)].append(ix)

    # The list of unique sets of Boolean properties and the offset of the
    # set of every character.
    t.bool_props_lists = [[]]
    seen = {frozenset(): 0}
    bool_props = [0] * MAX_UNICODE
    for c in range(MAX_UNICODE):
        key = frozenset(bprops[c])
        i = seen.get(key)
        if i is None:
            i = seen[key] = len(t.bool_props_lists)
            t.bool_props_lists.append(bprops[c])
        bool_props[c] = i * t.bool_props_list_item_size

    # CaseFolding.txt lists pairs in one direction. Set the offsets of the
    # other direction where they are not set.
    for c in range(MAX_UNICODE):
        if other_case[c] != 0 and other_case[c + other_case[c]] == 0:
            other_case[c + other_case[c]] = -other_case[c]

    # Find the sets of more than two characters that match each other
    # caselessly. A set starts where the other case of a character does not
    # point back to it.
    caseless_sets = []
    for c in range(MAX_UNICODE):
        o = c + other_case[c]
        if other_case[o] == -other_case[c]:
            continue
        chars = [c, o, o + other_case[o]]
        # A set that has one of the three characters takes the others. Like
        # in the original, it takes them only up to the first one that it
        # already has.
        appended = False
        for s in caseless_sets:
            if any(x in chars for x in s):
                found = False
                for y in chars:
                    found = found or y in s
                    if not found:
                        s.append(y)
                appended = True
        if not appended:
            caseless_sets.append(chars)

    caseless_offsets = [0] * MAX_UNICODE
    offset = 1
    for s in caseless_sets:
        for x in s:
            caseless_offsets[x] = offset
        offset += len(s) + 1

    # A character outside ASCII in a caseless set loses an other case that is
    # in ASCII. This helps the option that keeps ASCII apart in caseless
    # matching.
    for s in caseless_sets:
        for x in s:
            if x > 127 and x + other_case[x] < 128:
                other_case[x] = 0

    # Two more sets that no record refers to, for the Turkish casing.
    t.turkish_dotted_i_index = offset
    caseless_sets.append([0x69, 0x0130])
    caseless_sets.append([0x49, 0x0131])
    t.caseless_sets = caseless_sets

    # The ranges of more than eight characters without another case. The
    # start and the end are outside of a range.
    t.nocase_ranges = []
    range_start = 0
    for c in range(1, MAX_UNICODE):
        if other_case[c] != 0 or c in (0x0130, 0x0131):
            if c - range_start > 8:
                t.nocase_ranges.append((range_start, c))
            range_start = c
    if other_case[MAX_UNICODE - 1] == 0 and MAX_UNICODE - range_start > 8:
        t.nocase_ranges.append((range_start, MAX_UNICODE))

    # The code points of the '9' characters of the sets of decimal digits.
    t.digitsets = []
    digits_re = re.compile(r"([0-9a-fA-F]+)\.\.([0-9a-fA-F]+)\s+;\s+\S+\s+#\s+Nd\s+")
    for line in data_lines("Scripts.txt"):
        m = digits_re.match(line)
        if m is None:
            continue
        first = int(m.group(1), 16)
        last = int(m.group(2), 16)
        if (last - first + 1) % 10 != 0:
            sys.exit(f"ERROR: {first:04x}..{last:04x} does not contain a multiple "
                     "of 10 characters")
        while first < last:
            t.digitsets.append(first + 9)
            first += 10
    t.digitsets.sort()

    table, t.records = combine_tables(script, category, break_props, caseless_offsets,
                                      other_case, scriptx_bidi_class, bool_props)

    # Find the block size with the smallest two stages. The size of the
    # records does not depend on it.
    min_size = None
    for block_size in [2 ** i for i in range(5, 10)]:
        stage1, stage2 = compress_table(table, block_size)
        size = type_size(stage1) * len(stage1) + type_size(stage2) * len(stage2)
        if min_size is None or size < min_size:
            min_size = size
            t.stage1, t.stage2 = stage1, stage2
            t.block_size = block_size

    check_ranges(t)
    return t


# The fields of the records and the tables have fixed types in the port, the
# ones of ucd_record in pcre2_internal.h.

def check_ranges(t):
    if t.block_size != BLOCK_SIZE:
        sys.exit(f"** The best block size is {t.block_size}, UCD_BLOCK_SIZE "
                 f"and this script assume {BLOCK_SIZE}")
    limits = [(0, 0xff)] * 4 + [(-2 ** 31, 2 ** 31 - 1)] + [(0, 0xffff)] * 2
    for record in t.records:
        for value, (low, high) in zip(record, limits):
            if not low <= value <= high:
                sys.exit(f"** The record {record} does not fit its types")
    if max(t.stage1) > 0xffff or max(t.stage2) > 0xffff:
        sys.exit("** The stages do not fit 16 bits")
    if len(t.script_names) > 0xff or len(t.bool_properties) > 0xff:
        sys.exit("** The numbers of the properties do not fit 8 bits")


# ---------------------------------------------------------------------------
#                        WRITING THE RUST FILES
# ---------------------------------------------------------------------------

GENERATED = """\
//
// This file is generated by maint/unicode_tables.py from the Unicode data
// files of the original. Do not edit it by hand. Change the script and run
// it again.
"""


def open_output(name, title):
    OUT.mkdir(exist_ok=True)
    file = open(OUT / name, "w", encoding="utf-8", newline="\n")
    file.write(f"//! {title}\n{GENERATED}\n")
    return file


# The name of a constant of the port for a name of pcre2_ucp.h. The words
# "gb" and "bidi" at the start of a name of the original become a part of
# the prefix.

def const_name(name, prefix=""):
    return "UCP_" + prefix + name.upper()


def write_ucp(t):
    f = open_output("ucp.rs", "The values of the Unicode properties, after pcre2_ucp.h.")
    names = []

    def constant(name, value, doc=""):
        if doc:
            f.write(f"/// {doc}\n")
        f.write(f"pub const {name}: u8 = {value};\n")
        names.append(name)

    f.write("// The general character categories.\n\n")
    for i, name in enumerate(t.general_category_names):
        constant(const_name(name), i)

    f.write("\n// The particular character categories. The table of auto-possessification\n"
            "// depends on the values of these two groups.\n\n")
    for i, (name, doc) in enumerate(category_names):
        constant(const_name(name), i, doc)

    f.write("\n// The Boolean properties.\n\n")
    for i, name in enumerate(t.bool_properties):
        constant(const_name(name), i)
    f.write("\n/// The number of Boolean properties.\n")
    f.write(f"pub const UCP_BPROP_COUNT: usize = {len(t.bool_properties)};\n")
    f.write("\n/// The number of words in an entry of `UCD_BOOLPROP_SETS`.\n")
    f.write(f"pub const UCD_BOOLPROP_SETS_ITEM_SIZE: usize = {t.bool_props_list_item_size};\n")

    f.write("\n// The bidi classes.\n\n")
    for i, (name, doc) in enumerate(bidi_classes):
        constant(const_name(name, "BIDI_"), i, doc)

    f.write("\n// The grapheme break properties. Extended_Pictographic comes from the\n"
            "// file emoji-data.txt.\n\n")
    for i, (name, doc) in enumerate(break_properties):
        constant(const_name(name, "GB_"), i, doc)

    f.write("\n// The scripts. The ones that have characters in other scripts come first.\n\n")
    for i, name in enumerate(t.script_names):
        if name == "Unknown":
            f.write("\n// The scripts without characters in other scripts.\n\n")
        constant(const_name(name), i)
    f.write("\n/// The number of scripts.\n")
    f.write(f"pub const UCP_SCRIPT_COUNT: usize = {len(t.script_names)};\n")
    f.write("\n/// The number of words in an entry of `UCD_SCRIPT_SETS`.\n")
    f.write(f"pub const UCD_SCRIPT_SETS_ITEM_SIZE: usize = {t.script_list_item_size};\n")
    f.close()

    names += ["UCP_BPROP_COUNT", "UCP_SCRIPT_COUNT"]
    if len(set(names)) != len(names):
        sys.exit("** Two properties have the same name in upper case")


def write_array(f, doc, name, kind, rows):
    count = sum(len(row[0]) for row in rows)
    for line in doc.split("\n"):
        f.write(f"/// {line}\n")
    f.write(f"#[rustfmt::skip]\npub static {name}: [{kind}; {count}] = [\n")
    for items, comment in rows:
        f.write("    " + " ".join(item + "," for item in items))
        if comment:
            f.write(f" // {comment}")
        f.write("\n")
    f.write("];\n\n")


def bitset_rows(lists, item_size):
    rows = []
    for d in lists:
        words = [0] * item_size
        for idx in d:
            words[idx // 32] |= 1 << (idx & 31)
        rows.append(([f"0x{word:08x}" for word in words], ""))
    return rows


def write_data(t):
    f = open_output("data.rs", "The tables of Unicode properties, after pcre2_ucd.c.")
    f.write("use super::UcdRecord;\n")
    f.write("use crate::internal::{NOTACHAR, UCD_BLOCK_SIZE};\n\n")

    f.write("/// The version of Unicode that the tables follow.\n")
    f.write(f'pub const UNICODE_VERSION: &str = "{unicode_version}";\n\n')

    rows = [(["NOTACHAR"], "")]
    for s in t.caseless_sets:
        rows.append(([f"0x{x:04x}" for x in sorted(s)] + ["NOTACHAR"], ""))
    write_array(f, "The lists of characters that are caseless sets of more than one\n"
                "character. `NOTACHAR` ends every list.",
                "UCD_CASELESS_SETS", "u32", rows)

    f.write("/// The index in `UCD_CASELESS_SETS` of the Turkish case equivalences that no\n"
            "/// record refers to. The set of the dotted I is at this index and the set of\n"
            "/// the dotless I is three places after it.\n")
    f.write(f"pub const UCD_TURKISH_DOTTED_I_CASESET: u32 = {t.turkish_dotted_i_index};\n\n")

    rows = [([f"0x{start:04x}", f"0x{end:04x}"], str(end - start - 1))
            for start, end in t.nocase_ranges]
    rows.append((["0xffffffff", "0xffffffff"], "terminator"))
    write_array(f, "The ranges of characters without another case. The start and the end\n"
                "of a range are outside of it.",
                "UCD_NOCASE_RANGES", "u32", rows)
    f.write("/// The number of values in `UCD_NOCASE_RANGES` before the terminator.\n")
    f.write(f"pub const UCD_NOCASE_RANGES_SIZE: u32 = {2 * len(t.nocase_ranges)};\n\n")

    rows = [([str(len(t.digitsets))], "Number of subsequent values")]
    for i in range(0, len(t.digitsets), 8):
        rows.append(([f"0x{d:05x}" for d in t.digitsets[i:i + 8]], ""))
    write_array(f, "The code points of the '9' characters of every set of decimal digits.\n"
                "It serves to check that all the digits of a script run come from one\n"
                "set.",
                "UCD_DIGIT_SETS", "u32", rows)

    write_array(f, "The bitsets of scripts for the Script Extensions property, each of\n"
                "`UCD_SCRIPT_SETS_ITEM_SIZE` words.",
                "UCD_SCRIPT_SETS", "u32",
                bitset_rows(t.script_lists, t.script_list_item_size))

    write_array(f, "The bitsets of Boolean properties, each of\n"
                "`UCD_BOOLPROP_SETS_ITEM_SIZE` words.",
                "UCD_BOOLPROP_SETS", "u32",
                bitset_rows(t.bool_props_lists, t.bool_props_list_item_size))

    f.write("""\
const fn r(
    script: u8,
    chartype: u8,
    gbprop: u8,
    caseset: u8,
    other_case: i32,
    scriptx_bidiclass: u16,
    bprops: u16,
) -> UcdRecord {
    UcdRecord {
        script,
        chartype,
        gbprop,
        caseset,
        other_case,
        scriptx_bidiclass,
        bprops,
    }
}

/// The unique records of the characters. The fields are the script, the
/// character type, the grapheme break property, the offset of the caseless
/// set, the offset to the other case, the bidi class with the script
/// extension, and the offset of the Boolean properties.
#[rustfmt::skip]
""")
    f.write(f"pub static UCD_RECORDS: [UcdRecord; {len(t.records)}] = [\n")
    for i, record in enumerate(t.records):
        f.write("    r(" + ", ".join("%6d" % value for value in record) + f"), // {i:3d}\n")
    f.write("];\n\n")

    rows = [(["%3d" % value for value in t.stage1[i:i + 16]],
             "U+%04X" % (i * t.block_size))
            for i in range(0, len(t.stage1), 16)]
    write_array(f, "The first stage of the index. The code point of a character divided\n"
                "by the block size selects the number of its block in the second stage.",
                "UCD_STAGE1", "u16", rows)

    rows = []
    for i in range(0, len(t.stage2), 16):
        comment = f"block {i // t.block_size}" if i % t.block_size == 0 else ""
        rows.append((["%3d" % value for value in t.stage2[i:i + 16]], comment))
    write_array(f, "The second stage of the index. A block has the numbers of the records\n"
                "of its characters.",
                "UCD_STAGE2", "u16", rows)

    f.write(f"const _: () = assert!(UCD_BLOCK_SIZE == {t.block_size});\n")
    f.close()


def stdname(name):
    return name.lower().replace("_", "")


def write_ucptables(t):
    utt_table = []
    scx_end = t.script_names.index("Unknown")
    for idx, name in enumerate(t.script_names):
        pt_type = "PT_SCX" if idx < scx_end else "PT_SC"
        utt_table.append((stdname(name), const_name(name), pt_type))
        for abbrev in t.abbreviations[name]:
            utt_table.append((stdname(abbrev), const_name(name), pt_type))

    for name, _ in category_names:
        utt_table.append((stdname(name), const_name(name), "PT_PC"))
    for name in t.general_category_names:
        utt_table.append((stdname(name), const_name(name), "PT_GC"))
    for name, _ in bidi_classes:
        utt_table.append((stdname("bidi" + name), const_name(name, "BIDI_"), "PT_BIDICL"))

    for name in t.bool_properties:
        utt_table.append((stdname(name), const_name(name), "PT_BOOL"))
        for abbrev in t.abbreviations.get(name, ()):
            utt_table.append((stdname(abbrev), const_name(name), "PT_BOOL"))

    # The specials and the synonyms have no value.
    utt_table.append(("any", "0", "PT_ANY"))
    utt_table.append(("l&", "0", "PT_LAMP"))
    utt_table.append(("lc", "0", "PT_LAMP"))
    utt_table.append(("xan", "0", "PT_ALNUM"))
    utt_table.append(("xps", "0", "PT_PXSPACE"))
    utt_table.append(("xsp", "0", "PT_SPACE"))
    utt_table.append(("xuc", "0", "PT_UCNC"))
    utt_table.append(("xwd", "0", "PT_WORD"))

    utt_table = sorted(set(utt_table))

    f = open_output("ucptables.rs",
                    "The table of the names of Unicode properties, after\n"
                    "//! pcre2_ucptables_inc.h.")
    f.write("use super::ucp::*;\nuse super::UcpTypeTable;\n")
    for pt_type in sorted(set(pt_type for _, _, pt_type in utt_table)):
        f.write(f"use crate::internal::{pt_type};\n")
    f.write("\n")

    f.write("""\
/// The names of the properties, each with a zero byte at its end. All
/// letters are in lower case and the underscores are removed, like the
/// loose matching of Unicode asks.
#[rustfmt::skip]
pub static UTT_NAMES: &[u8] = concat!(
""")
    for name, _, _ in utt_table:
        f.write(f'    "{name}\\0",\n')
    f.write(").as_bytes();\n\n")

    f.write("""\
const fn u(name_offset: u16, ptype: u8, value: u8) -> UcpTypeTable {
    UcpTypeTable {
        name_offset,
        ptype: ptype as u16,
        value: value as u16,
    }
}

/// Translates the names of properties into types and values. The entries
/// are in the order of their names, for a binary chop.
#[rustfmt::skip]
""")
    f.write(f"pub static UTT: [UcpTypeTable; {len(utt_table)}] = [\n")
    offset = 0
    for name, value, pt_type in utt_table:
        f.write(f"    u({offset:4d}, {pt_type}, {value}),\n")
        offset += len(name) + 1
    f.write("];\n")
    f.close()
    if offset > 0xffff:
        sys.exit("** The names of the properties do not fit 16 bits of offset")


def main():
    t = build_tables()
    write_ucp(t)
    write_data(t)
    write_ucptables(t)
    print(f"Unicode {unicode_version}: {len(t.records)} records, "
          f"{len(t.script_names)} scripts, {len(t.bool_properties)} Boolean properties")


main()

//! The lists of `-LM`, `-LP` and `-LS`: `display_modifiers()` and
//! `display_properties()` of pcre2test.c.

use pcre2_oxide::raw::internal::{
    UcpTypeTable, PT_BOOL, PT_SC, PT_SCX, UCP_BPROP_COUNT, UCP_SCRIPT_COUNT, UTT,
};

use crate::modifiers::{modifier_list, single_letter_of, Which};

/// One modifier in a list, with the asterisk of a subject modifier that a
/// pattern may give and the single letter of its short form.
fn one_modifier(out: &mut String, name: &str, which: Which, for_pattern: bool) {
    let star = !for_pattern && matches!(which, Which::Pnd | Which::Pndp);
    out.push(if star { '*' } else { ' ' });
    out.push_str(name);
    if let Some(letter) = single_letter_of(name) {
        out.push_str(&format!(" ({})", letter as char));
    }
}

/// The modifiers of patterns or of subjects in two columns.
fn selected_modifiers(out: &mut String, for_pattern: bool, title: &str) {
    let list: Vec<(&str, Which)> = modifier_list()
        .filter(|&(_, which)| {
            let is_pattern = match which {
                Which::Ctc | Which::Pat | Which::Patp => true,
                Which::Ctm | Which::Dat | Which::Datp | Which::Pnd | Which::Pndp => false,
                Which::Pd => for_pattern,
            };
            is_pattern == for_pattern
        })
        .collect();
    out.push_str(&format!(
        "-------------- {title} MODIFIERS --------------\n"
    ));
    let n = list.len();
    let half = n.div_ceil(2);
    for i in 0..half {
        let (name, which) = list[i];
        one_modifier(out, name, which, for_pattern);
        if let Some(&(other, other_which)) = list.get(i + half) {
            let extra = if single_letter_of(name).is_some() {
                4
            } else {
                0
            };
            let pad = 27usize.saturating_sub(name.len() + extra);
            out.push_str(&" ".repeat(pad));
            one_modifier(out, other, other_which, for_pattern);
        }
        out.push('\n');
    }
}

/// The text of `-LM`.
pub fn modifiers_text() -> String {
    let mut out = String::from(
        "An asterisk on a subject modifier means that it may be given on a pattern\n\
         line, in order to apply to all subjects matched by that pattern. Modifiers\n\
         that are listed for both patterns and subjects have different effects in\n\
         each case.\n\n",
    );
    selected_modifiers(&mut out, true, "PATTERN");
    out.push('\n');
    selected_modifiers(&mut out, false, "SUBJECT");
    out
}

/// A property with its other names, `format_list_item()`. The longest name
/// comes first, or for a script the first name of three letters.
fn list_item(names: &[&UcpTypeTable], isscript: bool) -> String {
    let name = |entry: &UcpTypeTable| String::from_utf8_lossy(entry.name()).into_owned();
    let mut first = 0;
    let mut longest = 0;
    for (i, entry) in names.iter().enumerate() {
        let length = entry.name().len();
        if isscript && length == 3 {
            first = i;
            break;
        }
        if length > longest {
            longest = length;
            first = i;
        }
    }
    let mut item = name(names[first]);
    if names.len() > 1 {
        let others: Vec<String> = names
            .iter()
            .enumerate()
            .filter(|&(i, _)| i != first)
            .map(|(_, entry)| name(entry))
            .collect();
        item.push_str(&format!(" ({})", others.join(", ")));
    }
    item
}

/// The text of `-LP` or of `-LS`.
pub fn properties_text(wantscripts: bool) -> String {
    let mut seen: Vec<(u16, u16)> = Vec::new();
    let mut found: Vec<Vec<&UcpTypeTable>> = Vec::new();
    for (i, entry) in UTT.iter().enumerate() {
        let wanted = if wantscripts {
            entry.ptype == u16::from(PT_SC) || entry.ptype == u16::from(PT_SCX)
        } else {
            entry.ptype == u16::from(PT_BOOL)
        };
        if !wanted || seen.contains(&(entry.ptype, entry.value)) {
            continue;
        }
        seen.push((entry.ptype, entry.value));
        let mut names = vec![entry];
        names.extend(
            UTT[i + 1..]
                .iter()
                .filter(|other| other.ptype == entry.ptype && other.value == entry.value),
        );
        found.push(names);
    }

    let mut out = format!(
        "-------------------------- SUPPORTED {} --------------------------\n\n",
        if wantscripts { "SCRIPTS" } else { "PROPERTIES" }
    );
    if !wantscripts {
        out.push_str(
            "This release of PCRE2 supports Unicode's general category properties such\n\
             as Lu (upper case letter), bi-directional properties such as Bidi_Class,\n\
             and the following binary (yes/no) properties:\n\n",
        );
    }
    let n = if wantscripts {
        UCP_SCRIPT_COUNT
    } else {
        UCP_BPROP_COUNT
    };
    let half = n.div_ceil(2);
    for k in 0..half {
        let left = list_item(&found[k], wantscripts);
        let right = if k + half < n {
            list_item(&found[k + half], wantscripts)
        } else {
            String::new()
        };
        out.push_str(&format!("{left:<40}{right}\n"));
    }
    out
}

//! Minimal XKB keymap reader: turns evdev key codes into characters for the user's own layout.

use std::collections::HashMap;

use enki_ui::input::Key;

const SHIFT: u32 = 1;
const LOCK: u32 = 1 << 1;
const NUM_LOCK: u32 = 1 << 4;
const LEVEL3: u32 = 1 << 7;

/// Symbol names for `0xA0..=0xFF`, in code point order.
const LATIN1: &str = "nobreakspace exclamdown cent sterling currency yen brokenbar section \
diaeresis copyright ordfeminine guillemotleft notsign hyphen registered macron degree plusminus \
twosuperior threesuperior acute mu paragraph periodcentered cedilla onesuperior masculine \
guillemotright onequarter onehalf threequarters questiondown Agrave Aacute Acircumflex Atilde \
Adiaeresis Aring AE Ccedilla Egrave Eacute Ecircumflex Ediaeresis Igrave Iacute Icircumflex \
Idiaeresis ETH Ntilde Ograve Oacute Ocircumflex Otilde Odiaeresis multiply Oslash Ugrave Uacute \
Ucircumflex Udiaeresis Yacute THORN ssharp agrave aacute acircumflex atilde adiaeresis aring ae \
ccedilla egrave eacute ecircumflex ediaeresis igrave iacute icircumflex idiaeresis eth ntilde \
ograve oacute ocircumflex otilde odiaeresis division oslash ugrave uacute ucircumflex udiaeresis \
yacute thorn ydiaeresis";

const ASCII: [(&str, char); 36] = [
    ("space", ' '),
    ("exclam", '!'),
    ("quotedbl", '"'),
    ("numbersign", '#'),
    ("dollar", '$'),
    ("percent", '%'),
    ("ampersand", '&'),
    ("apostrophe", '\''),
    ("parenleft", '('),
    ("parenright", ')'),
    ("asterisk", '*'),
    ("plus", '+'),
    ("comma", ','),
    ("minus", '-'),
    ("period", '.'),
    ("slash", '/'),
    ("colon", ':'),
    ("semicolon", ';'),
    ("less", '<'),
    ("equal", '='),
    ("greater", '>'),
    ("question", '?'),
    ("at", '@'),
    ("bracketleft", '['),
    ("backslash", '\\'),
    ("bracketright", ']'),
    ("asciicircum", '^'),
    ("underscore", '_'),
    ("grave", '`'),
    ("braceleft", '{'),
    ("bar", '|'),
    ("braceright", '}'),
    ("asciitilde", '~'),
    ("KP_Add", '+'),
    ("KP_Subtract", '-'),
    ("KP_Decimal", '.'),
];

/// US layout by evdev code, for keymaps that cannot be read and for non-Latin layouts.
const US_ROWS: [(u32, &str, &str); 4] = [
    (2, "1234567890-=", "!@#$%^&*()_+"),
    (16, "qwertyuiop[]", "QWERTYUIOP{}"),
    (30, "asdfghjkl;'`", "ASDFGHJKL:\"~"),
    (43, "\\zxcvbnm,./", "|ZXCVBNM<>?"),
];

fn us_char(code: u32, shift: bool) -> Option<char> {
    if code == 57 {
        return Some(' ');
    }
    US_ROWS.iter().find_map(|(first, plain, shifted)| {
        let i = code.checked_sub(*first)? as usize;
        (if shift { shifted } else { plain }).chars().nth(i)
    })
}

fn special(name: &str) -> Option<Key> {
    Some(match name {
        "Escape" => Key::Escape,
        "Return" | "KP_Enter" => Key::Enter,
        "Tab" | "ISO_Left_Tab" => Key::Tab,
        "space" => Key::Space,
        "Left" | "KP_Left" => Key::Left,
        "Right" | "KP_Right" => Key::Right,
        "Up" | "KP_Up" => Key::Up,
        "Down" | "KP_Down" => Key::Down,
        "BackSpace" => Key::Backspace,
        "Delete" | "KP_Delete" => Key::Delete,
        _ => return None,
    })
}

const fn special_code(code: u32) -> Option<Key> {
    Some(match code {
        1 => Key::Escape,
        28 | 96 => Key::Enter,
        15 => Key::Tab,
        57 => Key::Space,
        105 => Key::Left,
        106 => Key::Right,
        103 => Key::Up,
        108 => Key::Down,
        14 => Key::Backspace,
        111 => Key::Delete,
        _ => return None,
    })
}

/// Keysyms by number, for keymaps that spell them as `0xff1b` instead of `Escape`.
const FUNCTION_KEYS: [(u32, &str); 24] = [
    (0x20, "space"),
    (0xfe20, "ISO_Left_Tab"),
    (0xff08, "BackSpace"),
    (0xff09, "Tab"),
    (0xff0d, "Return"),
    (0xff1b, "Escape"),
    (0xff51, "Left"),
    (0xff52, "Up"),
    (0xff53, "Right"),
    (0xff54, "Down"),
    (0xff8d, "KP_Enter"),
    (0xff95, "KP_Home"),
    (0xff96, "KP_Left"),
    (0xff97, "KP_Up"),
    (0xff98, "KP_Right"),
    (0xff99, "KP_Down"),
    (0xff9a, "KP_Prior"),
    (0xff9b, "KP_Next"),
    (0xff9c, "KP_End"),
    (0xff9f, "KP_Delete"),
    (0xffab, "KP_Add"),
    (0xffad, "KP_Subtract"),
    (0xffae, "KP_Decimal"),
    (0xffff, "Delete"),
];

fn hex_keysym(name: &str) -> Option<u32> {
    u32::from_str_radix(name.strip_prefix("0x")?, 16).ok()
}

fn canonical(name: &str) -> String {
    let Some(v) = hex_keysym(name) else {
        return name.to_string();
    };
    if let Some((_, known)) = FUNCTION_KEYS.iter().find(|(k, _)| *k == v) {
        return known.to_string();
    }
    match v {
        0 => "NoSymbol".to_string(),
        0xffb0..=0xffb9 => format!("KP_{}", v - 0xffb0),
        0xfe00..=0xffff => "VoidSymbol".to_string(),
        _ => name.to_string(),
    }
}

fn symbol_char(name: &str) -> Option<char> {
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        return Some(c);
    }
    if let Some((_, c)) = ASCII.iter().find(|(n, _)| *n == name) {
        return Some(*c);
    }
    if let Some(d) = name.strip_prefix("KP_").filter(|d| d.len() == 1) {
        return d.chars().next();
    }
    if let Some(i) = LATIN1.split_whitespace().position(|n| n == name) {
        return char::from_u32(0xA0 + i as u32);
    }
    if let Some(v) = hex_keysym(name) {
        return match v {
            0x21..=0xff => char::from_u32(v),
            0x0100_0100.. => char::from_u32(v - 0x0100_0000),
            _ => None,
        };
    }
    name.strip_prefix('U')
        .and_then(|h| u32::from_str_radix(h, 16).ok())
        .and_then(char::from_u32)
}

/// A key press resolved against the layout: the shortcut key and the text it types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Press {
    pub key: Option<Key>,
    pub text: Option<char>,
}

#[derive(Debug, Default)]
pub struct Keymap {
    /// Symbol names per layout group and level, by evdev code.
    keys: HashMap<u32, Vec<Vec<String>>>,
}

impl Keymap {
    /// Reads the text keymap a compositor sends; unknown syntax is skipped.
    pub fn parse(text: &str) -> Self {
        let mut codes: HashMap<&str, u32> = HashMap::new();
        let mut map = Self::default();
        let split = text.find("xkb_symbols").unwrap_or(text.len());
        for item in text[..split].split(';') {
            let Some((left, right)) = item.rsplit_once('=') else {
                continue;
            };
            let name = left.rfind('<').zip(left.rfind('>'));
            if let (Some((a, b)), Ok(code)) = (name, right.trim().parse::<u32>())
                && a < b
                && !left.contains("alias")
            {
                codes.insert(&left[a + 1..b], code);
            }
        }
        let mut rest = &text[split..];
        while let Some(at) = rest.find("key <") {
            rest = &rest[at + 5..];
            let (Some(end), Some(open)) = (rest.find('>'), rest.find('{')) else {
                break;
            };
            let Some(&code) = codes.get(&rest[..end]) else {
                continue;
            };
            let body = &rest[open + 1..];
            let close = body.find("};").unwrap_or(body.len());
            let groups = symbol_groups(&body[..close]);
            if code >= 8 && !groups.is_empty() {
                map.keys.insert(code - 8, groups);
            }
            rest = &body[close..];
        }
        map
    }

    pub fn press(&self, code: u32, mods: u32, group: u32) -> Press {
        let shift = mods & SHIFT != 0;
        let Some(groups) = self.keys.get(&code) else {
            let text = us_char(code, shift);
            return Press {
                key: special_code(code).or(text.map(|c| Key::Char(c.to_ascii_lowercase()))),
                text: text.filter(|_| self.keys.is_empty()),
            };
        };
        let syms = &groups[group as usize % groups.len()];
        let keypad = syms.iter().any(|s| s.starts_with("KP_"));
        let up = if keypad {
            mods & NUM_LOCK != 0 && !shift
        } else {
            shift
        };
        let level = up as usize + 2 * (mods & LEVEL3 != 0) as usize;
        let name = [level, up as usize, 0]
            .into_iter()
            .find_map(|l| syms.get(l).filter(|s| *s != "NoSymbol"));
        let Some(name) = name else {
            return Press {
                key: special_code(code),
                text: None,
            };
        };
        let mut text = symbol_char(name);
        if mods & LOCK != 0
            && let Some(c) = text.filter(|c| c.is_alphabetic())
        {
            text = if shift {
                c.to_lowercase().next()
            } else {
                c.to_uppercase().next()
            };
        }
        let shortcut = match text {
            Some(c) if c.is_ascii() => Some(c),
            Some(c) if c.is_alphabetic() => us_char(code, shift),
            _ => None,
        };
        // Non-Latin layouts name letters without a code point, e.g. `Cyrillic_a`.
        let shortcut = shortcut.or_else(|| {
            let named = name.contains('_') && !name.starts_with("XF86");
            (text.is_none() && (named || name.starts_with("0x")))
                .then(|| us_char(code, shift))
                .flatten()
        });
        Press {
            key: special(name).or(shortcut.map(|c| Key::Char(c.to_ascii_lowercase()))),
            text,
        }
    }
}

/// Bracketed symbol lists of one key, skipping `[Group1]` indexes and action lists.
fn symbol_groups(body: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(open) = body[pos..].find('[').map(|i| pos + i) {
        let Some(close) = body[open..].find(']').map(|i| open + i) else {
            break;
        };
        let index = body[close + 1..].trim_start().starts_with('=');
        let label = body[..open].rsplit(',').next().unwrap_or("");
        if !index && !label.contains("actions") {
            let list = body[open + 1..close].split(',');
            out.push(list.map(|s| canonical(s.trim())).collect());
        }
        pos = close + 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
xkb_keymap {
xkb_keycodes "(unnamed)" {
    minimum = 8;
    <ESC> = 9; <AE08> = 17; <AD01> = 24; <AC10> = 47; <CAPS> = 66; <KP7> = 79; <BKSL> = 51;
    alias <AB00> = <ESC>;
};
xkb_types "x" { type "ONE_LEVEL" { modifiers= none; level_name[1]= "Any"; }; };
xkb_symbols "de+ru" {
    name[Group1]="German";
    key <ESC> { [ Escape ] };
    key <AE08> { type= "FOUR_LEVEL", symbols[Group1]= [ 8, parenleft, bracketleft, less ],
                 symbols[Group2]= [ 8, asterisk ] };
    key <AD01> { symbols[Group1]= [ a, A ], symbols[Group2]= [ Cyrillic_shorti, Cyrillic_SHORTI ] };
    key <AC10> { [ odiaeresis, Odiaeresis ] };
    key <CAPS> { [ Escape, Caps_Lock ] };
    key <KP7> { [ KP_Home, KP_7 ] };
    key <BKSL> { [ 0x10020ac, U2122 ] };
    modifier_map Shift { <ESC> };
};
};"#;

    #[test]
    fn reads_layout_levels_groups_and_remapped_keys() {
        let m = Keymap::parse(SAMPLE);
        let ch = |code, mods, group| m.press(code, mods, group);
        assert_eq!(ch(16, 0, 0).key, Some(Key::Char('a')));
        assert_eq!(ch(16, SHIFT, 0).text, Some('A'));
        assert_eq!(ch(16, LOCK, 0).text, Some('A'));
        assert_eq!(ch(9, LEVEL3, 0).key, Some(Key::Char('[')));
        assert_eq!(ch(9, SHIFT, 1).text, Some('*'));
        assert_eq!(ch(58, 0, 0).key, Some(Key::Escape));
        assert_eq!(ch(71, NUM_LOCK, 0).text, Some('7'));
        assert_eq!(ch(39, 0, 0).text, Some('ö'));
        assert_eq!(ch(43, 0, 0).text, Some('€'));
        assert_eq!(ch(43, SHIFT, 0).text, Some('™'));
    }

    #[test]
    fn shortcuts_fall_back_to_key_position_on_non_latin_layouts() {
        let m = Keymap::parse(SAMPLE);
        assert_eq!(m.press(16, 0, 1).key, Some(Key::Char('q')));
        assert_eq!(m.press(16, 0, 1).text, None);
    }

    #[test]
    fn reads_keysyms_written_as_numbers() {
        let keymap = |sym: &str| {
            Keymap::parse(&format!(
                "xkb_keycodes {{ <K1> = 9; }}; xkb_symbols {{ key <K1> {{ [ {sym} ] }}; }};"
            ))
            .press(1, 0, 0)
        };
        let press = |key, text| Press { key, text };
        assert_eq!(keymap("0x6d"), press(Some(Key::Char('m')), Some('m')));
        assert_eq!(keymap("0xff1b"), press(Some(Key::Escape), None));
        assert_eq!(keymap("0xff53"), press(Some(Key::Right), None));
        assert_eq!(keymap("0xffff"), press(Some(Key::Delete), None));
        assert_eq!(keymap("0x20"), press(Some(Key::Space), Some(' ')));
        assert_eq!(keymap("0xffb7").text, Some('7'));
        assert_eq!(keymap("0xffe1"), press(None, None));
        assert_eq!(keymap("0x6c1").text, None);
        assert_eq!(keymap("0x10020ac").text, Some('€'));
    }

    #[test]
    fn unreadable_keymaps_behave_like_a_us_keyboard() {
        let m = Keymap::parse("garbage { [");
        assert_eq!(m.press(53, SHIFT, 0).key, Some(Key::Char('?')));
        assert_eq!(m.press(44, 0, 0).text, Some('z'));
        assert_eq!(m.press(105, 0, 0).key, Some(Key::Left));
        assert_eq!(m.press(13, 0, 0).key, Some(Key::Char('=')));
    }
}

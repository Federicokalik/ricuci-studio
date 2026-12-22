// SPDX-License-Identifier: AGPL-3.0-or-later

//! OpenType fonts with CFF outlines made by hand, for the tests of the work
//! limits: a small file whose charstrings cost a lot (ADR 0019, point 2).

#![allow(dead_code)]

/// `rlineto`, `callgsubr`, `return`, `endchar`, `rmoveto`, `roll`.
const LINE: u8 = 5;
const CALL_GLOBAL: u8 = 29;
const RETURN: u8 = 11;
const END: u8 = 14;
const MOVE: u8 = 21;
const ROLL: [u8; 2] = [12, 30];

/// A number of a charstring, −1131 to 1131.
fn number(value: i32) -> Vec<u8> {
    let long = |v: i32, base: i32| vec![(((v - 108) >> 8) + base) as u8, (v - 108) as u8];
    match value {
        -107..=107 => vec![(value + 139) as u8],
        108.. => long(value, 247),
        _ => long(-value, 251),
    }
}

fn pair(x: i32, y: i32, operator: u8) -> Vec<u8> {
    [number(x), number(y), vec![operator]].concat()
}

/// A stem 100 units wide and 700 tall, without `endchar`.
fn stem() -> Vec<u8> {
    [
        pair(100, 0, MOVE),
        pair(100, 0, LINE),
        pair(0, 700, LINE),
        pair(-100, 0, LINE),
    ]
    .concat()
}

/// What the hostile glyphs repeat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hostile {
    /// Segments of zero length: `skrifa` drops them before the pen.
    ZeroLines,
    /// `roll` over a long stack: hundreds of steps per operator.
    Rolls,
    /// Ordinary glyphs, a private DICT that says it is 2000 bytes long:
    /// read again for every glyph.
    BigPrivateDict,
}

/// A CFF INDEX with 4-byte offsets.
fn index(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = (items.len() as u16).to_be_bytes().to_vec();
    if items.is_empty() {
        return out;
    }
    out.push(4);
    let mut offset = 1u32;
    out.extend(offset.to_be_bytes());
    for item in items {
        offset += item.len() as u32;
        out.extend(offset.to_be_bytes());
    }
    out.extend(items.concat());
    out
}

fn cff(charstrings: &[Vec<u8>], subrs: &[Vec<u8>], private_size: u16) -> Vec<u8> {
    let head = [vec![1, 0, 4, 4], index(&[b"A".to_vec()])].concat();
    let tail = [index(&[]), index(subrs)].concat();
    // Entries with 5-byte numbers: the size does not depend on them.
    let five = |value: u32| [vec![29], value.to_be_bytes().to_vec()].concat();
    let top = |charstrings: u32, private: u32| {
        let mut dict = five(charstrings);
        dict.push(17);
        // Private DICT: its size and where it is.
        dict.extend(five(u32::from(private_size)));
        dict.extend(five(private));
        dict.push(18);
        index(&[dict])
    };
    let offset = head.len() + top(0, 0).len() + tail.len();
    let glyphs = index(charstrings);
    let private = (offset + glyphs.len()) as u32;
    // `StdHW 0` again and again: a valid DICT of `private_size` bytes.
    let dict = [139, 10].repeat(usize::from(private_size) / 2);
    [head, top(offset as u32, private), tail, glyphs, dict].concat()
}

/// A font file with the tables `tables`.
fn sfnt(mut tables: Vec<(&[u8; 4], Vec<u8>)>) -> Vec<u8> {
    tables.sort_by_key(|(tag, _)| **tag);
    let mut head = b"OTTO".to_vec();
    head.extend((tables.len() as u16).to_be_bytes());
    head.extend([0; 6]);
    let base = 12 + 16 * tables.len();
    let mut body = Vec::new();
    for (tag, data) in tables {
        head.extend(tag);
        head.extend([0; 4]);
        head.extend(((base + body.len()) as u32).to_be_bytes());
        head.extend((data.len() as u32).to_be_bytes());
        body.extend(&data);
        body.resize(body.len().next_multiple_of(4), 0);
    }
    head.extend(body);
    head
}

fn words(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

/// First character of the hostile glyphs; the others follow it.
pub const FIRST: u32 = 0x4E00;

/// `count` characters with a hostile glyph each.
pub fn hostile_text(count: u32) -> String {
    (FIRST..FIRST + count).filter_map(char::from_u32).collect()
}

/// A font with an ordinary «H» and `count` hostile glyphs, each just below
/// the 1 000 000 operations where `skrifa` stops; every glyph ends with a
/// stem, so it can be sewn.
pub fn hostile_font(kind: Hostile, count: u16) -> Vec<u8> {
    let (subr, calls) = match kind {
        Hostile::ZeroLines => {
            let mut line = number(0).repeat(48);
            line.push(LINE);
            (line.repeat(1300), 15)
        }
        Hostile::Rolls => {
            let roll = [number(400), number(1), ROLL.to_vec()].concat();
            (roll.repeat(13_000), 25)
        }
        Hostile::BigPrivateDict => (Vec::new(), 0),
    };
    let subr = [subr, vec![RETURN]].concat();
    let private_size = if matches!(kind, Hostile::BigPrivateDict) {
        2000
    } else {
        0
    };
    let call = [number(-107), vec![CALL_GLOBAL]].concat();
    let hostile = match kind {
        Hostile::ZeroLines => [pair(0, 0, MOVE), call.repeat(calls), stem()].concat(),
        // The moves clear the stack: `rmoveto` takes its last two numbers.
        Hostile::Rolls => [
            pair(0, 0, MOVE),
            number(0).repeat(400),
            call.repeat(calls),
            vec![MOVE],
            stem(),
        ]
        .concat(),
        Hostile::BigPrivateDict => [pair(0, 0, MOVE), stem()].concat(),
    };
    let mut charstrings = vec![vec![END], [stem(), vec![END]].concat()];
    charstrings.extend((0..count).map(|_| [hostile.clone(), vec![END]].concat()));
    let glyphs = charstrings.len() as u16;

    let mut head = vec![0; 54];
    head[..4].copy_from_slice(&[0, 1, 0, 0]);
    head[12..16].copy_from_slice(&[0x5f, 0x0f, 0x3c, 0xf5]);
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    let mut hhea = words(&[1, 0, 800, 0, 0, 300]);
    hhea.resize(34, 0);
    hhea.extend(glyphs.to_be_bytes());
    // Format 12: «H» is glyph 1, the hostile glyphs follow.
    let mut cmap = words(&[0, 1, 3, 10, 0, 12, 12, 0]);
    for value in [
        16 + 24,
        0,
        2,
        0x48,
        0x48,
        1,
        FIRST,
        FIRST + u32::from(count) - 1,
        2,
    ] {
        cmap.extend(value.to_be_bytes());
    }
    sfnt(vec![
        (b"CFF ", cff(&charstrings, &[subr], private_size)),
        (b"cmap", cmap),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", words(&[300, 100]).repeat(usize::from(glyphs))),
        (b"maxp", [vec![0, 0, 0x50, 0], words(&[glyphs])].concat()),
    ])
}

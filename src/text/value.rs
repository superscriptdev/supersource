//! A payload as text, written the way the shape of its kind says.

use crate::kinds::shape::{Field, Number, Record, Shape, Type, size_of};
use crate::kinds::{Kinds, Reads};
use crate::source::{LARGE, Lost, Payload};
use crate::{hex, read_hex_all};

/// A place in a line that is being read.
#[derive(Clone)]
pub struct Cursor<'a> {
    text: &'a str,
}

impl<'a> Cursor<'a> {
    pub fn new(text: &'a str) -> Cursor<'a> {
        Cursor { text: text.trim_start() }
    }

    pub fn rest(&self) -> &'a str {
        self.text
    }

    /// Goes past some bytes and the spaces after them.
    pub fn skip(&mut self, bytes: usize) {
        self.text = self.text[bytes..].trim_start();
    }

    pub fn eat(&mut self, what: &str) -> bool {
        let is_there = self.text.starts_with(what);
        if is_there {
            self.skip(what.len());
        }
        is_there
    }

    pub fn expect(&mut self, what: &str) -> Result<(), String> {
        if self.eat(what) { Ok(()) } else { Err(format!("`{what}` goes before {}", self.here())) }
    }

    /// Where it is, for a message.
    pub fn here(&self) -> String {
        let shown: String = self.text.chars().take(24).collect();
        if shown.is_empty() { "the end of the line".into() } else { format!("`{shown}`") }
    }

    fn word(&mut self) -> Option<&'a str> {
        let length = word_length(self.text);
        let word = &self.text[..length];
        self.skip(length);
        (length > 0).then_some(word)
    }

    /// A name, which is a word or stands in quotes.
    pub fn name(&mut self) -> Option<String> {
        if self.text.starts_with('"') { self.string().ok() } else { self.word().map(str::to_string) }
    }

    /// Text in double quotes.
    pub fn string(&mut self) -> Result<String, String> {
        let inside =
            self.text.strip_prefix('"').ok_or_else(|| format!("text stands in double quotes, and here is {}", self.here()))?;
        let mut made = String::new();
        let mut letters = inside.char_indices();
        while let Some((at, letter)) = letters.next() {
            match letter {
                '"' => {
                    self.skip(1 + at + 1);
                    return Ok(made);
                }
                '\\' => made.push(match letters.next().map(|(_, letter)| letter) {
                    Some('n') => '\n',
                    Some('t') => '\t',
                    Some('r') => '\r',
                    Some(same @ ('"' | '\\' | '/')) => same,
                    Some('u') => {
                        let digits: String = letters.by_ref().take(4).map(|(_, letter)| letter).collect();
                        let code = u32::from_str_radix(&digits, 16).ok().and_then(char::from_u32);
                        code.ok_or_else(|| format!("`\\u{digits}` is no letter"))?
                    }
                    other => return Err(format!("`\\{}` is nothing in text", other.map_or(String::new(), String::from))),
                }),
                _ => made.push(letter),
            }
        }
        Err("text that begins with a double quote ends with one".into())
    }

    fn bytes(&mut self) -> Result<Vec<u8>, String> {
        let digits =
            self.text.strip_prefix("0x").ok_or_else(|| format!("bytes are written as `0x`, and here is {}", self.here()))?;
        let length = digits.bytes().take_while(u8::is_ascii_hexdigit).count();
        let bytes = read_hex_all(&digits[..length]).ok_or("bytes are written with two digits each")?;
        self.skip(2 + length);
        Ok(bytes)
    }

    /// The letters of a number. A minus stands before one or before its power, so `1-->` is a number and an arrow.
    fn number(&mut self) -> &'a str {
        let mut before = ' ';
        let end = self.text.char_indices().find(|&(at, letter)| {
            let goes_on = || self.text[at + 1..].starts_with(|next: char| next.is_ascii_digit());
            let is_sign = matches!(letter, '-' | '+') && (at == 0 || before == 'e' && goes_on());
            before = letter;
            !(letter.is_ascii_alphanumeric() || letter == '.' || is_sign)
        });
        let number = &self.text[..end.map_or(self.text.len(), |(at, _)| at)];
        self.skip(number.len());
        number
    }
}

/// How long the word at the start of a text is: letters, digits and underscores, with single hyphens inside. One that could be an id
/// is none.
fn word_length(text: &str) -> usize {
    let mut letters = text.char_indices().peekable();
    let mut end = 0;
    while let Some((at, letter)) = letters.next() {
        let is_inside = match letter {
            '-' => at > 0 && letters.peek().is_some_and(|(_, next)| next.is_alphanumeric()),
            _ => letter == '_' || letter.is_alphanumeric() && (at > 0 || !letter.is_numeric()),
        };
        if !is_inside {
            break;
        }
        end = at + letter.len_utf8();
    }
    if super::id(&text[..end]).is_some() { 0 } else { end }
}

/// Writes a name as it is when it is one word, and in quotes otherwise.
pub fn name(out: &mut String, name: &str) {
    if !name.is_empty() && word_length(name) == name.len() { out.push_str(name) } else { quote(out, name) }
}

/// Writes text in double quotes on one line.
pub fn quote(out: &mut String, text: &str) {
    out.push('"');
    for letter in text.chars() {
        match letter {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\0'..='\x1f' | '\x7f' | '\u{85}' | '\u{2028}' | '\u{2029}' => out.push_str(&format!("\\u{:04x}", letter as u32)),
            _ => out.push(letter),
        }
    }
    out.push('"');
}

/// The most bytes that are shown as their digits where not everything is asked for.
const MOST_DIGITS: usize = 64;
/// How many numbers a row of a list has, where no side of a grid says.
const IN_A_ROW: usize = 16;

/// A payload as it goes on its node's line, with the rows that go under it. Reading it back gives the same bytes. Unless the
/// `whole` is asked for, a long body stands as how many bytes it has, and a field with its default is left out.
pub fn print(kinds: &Kinds, reads: Reads, payload: Payload, whole: bool) -> Result<(String, Vec<String>), Lost> {
    if payload.is_empty() {
        let line = match reads {
            Reads::Shape(at) if kinds.shapes()[at as usize].is_text() => "\"\"",
            Reads::Shape(_) if takes_nothing(kinds, reads) => "",
            Reads::Shape(_) => "raw 0x",
            _ => "0x",
        };
        return Ok((line.into(), Vec::new()));
    }
    let length = payload.len();
    if let Reads::Shape(at) = reads {
        let shape = &kinds.shapes()[at as usize];
        let size = shape.size();
        let body = body_of(shape);
        if length == size || body.is_some() && length > size {
            let is_kept = length > size && !whole && {
                let is_digits = body.is_some_and(|field| is_hex(&field.holds));
                length - size > if is_digits { MOST_DIGITS } else { LARGE } as u64
            };
            let bytes = match payload {
                Payload::Small(bytes) => std::borrow::Cow::Borrowed(bytes),
                Payload::Large(large) => large.read(0, if is_kept { size } else { length })?.into(),
            };
            let (head, tail) = bytes.split_at(size as usize);
            let tail = if is_kept { &[] } else { tail };
            if let Some(mut made) = (Printer { kinds, whole }).payload(shape, head, tail) {
                if is_kept {
                    made.0.push_str(&format!("{}<{} bytes>", if made.0.is_empty() { "" } else { " " }, length - size));
                }
                let lines: Vec<(usize, &str)> = made.1.iter().map(|row| (0, row.as_str())).collect();
                let back = read(kinds, reads, &mut Cursor::new(&made.0), &lines);
                let is_same =
                    |given: &Given| given.kept.is_some() == is_kept && bytes.get(..given.bytes.len()) == Some(&given.bytes[..]);
                let is_told = !made.0.is_empty() || !made.1.is_empty();
                if is_told && back.is_ok_and(|given| is_same(&given) && (is_kept || given.bytes.len() == bytes.len())) {
                    return Ok(made);
                }
            }
        }
    }
    let digits = if whole || length <= MOST_DIGITS as u64 {
        format!("0x{}", hex(&payload.to_vec()?))
    } else {
        return Ok((format!("<{length} bytes>"), Vec::new()));
    };
    Ok((if matches!(reads, Reads::Shape(_)) { format!("raw {digits}") } else { digits }, Vec::new()))
}

/// One field of a payload as the record its kind reads by has it: its name, empty for a record's one value, what it holds, its value as
/// `print` writes it, and where its bytes lie in the payload.
#[derive(Clone, PartialEq, Debug)]
pub struct FieldRead {
    pub name: String,
    pub holds: String,
    pub value: String,
    pub at: u64,
    pub size: u64,
}

/// The fields of a payload, read as `print` reads them: each field that lies in the record's own bytes, a field that is unset in a record
/// whose fields may be, with an empty value, and the body after them, whose value says how many bytes or items it holds unless it is text.
/// An enum is one field with no name. None for a payload that reads by no record or doesn't fit the one it reads by, which `print` writes
/// in hex, as it does a payload whose text wouldn't give the same bytes back.
pub fn fields(kinds: &Kinds, reads: Reads, payload: Payload) -> Result<Option<Vec<FieldRead>>, Lost> {
    let Reads::Shape(at) = reads else { return Ok(None) };
    let shapes = kinds.shapes();
    let shape = &shapes[at as usize];
    let size = shape.size();
    let length = payload.len();
    let body = body_of(shape);
    if length < size || length > size && body.is_none() {
        return Ok(None);
    }
    // Where `print` finds no text that gives the same bytes back, it writes them in hex, and so are they here.
    if print(kinds, reads, payload, length - size <= LARGE as u64)?.0.starts_with("raw ") {
        return Ok(None);
    }
    let head = match payload {
        Payload::Small(bytes) => bytes[..size as usize].to_vec(),
        Payload::Large(large) => large.read(0, size)?,
    };
    let printer = Printer { kinds, whole: true };
    let mut all = Vec::new();
    match shape {
        Shape::Enum(_) => {
            let mut value = String::new();
            if printer.shape(&mut value, shape, &head).is_none() {
                return Ok(None);
            }
            all.push(FieldRead { name: String::new(), holds: Type::Shape(at).word(shapes), value, at: 0, size });
        }
        Shape::Record(record) => {
            for (place, field, one) in flat(record, shapes) {
                let mut value = String::new();
                let is_unset = record.partial && head[place / 8] & 1 << (place % 8) == 0;
                if !is_unset && printer.field(&mut value, field, one, &head).is_none() {
                    return Ok(None);
                }
                let holds = field.holds.word(shapes);
                let holds = if field.count > 1 { format!("{holds} × {}", field.count) } else { holds };
                all.push(FieldRead { name: field.name.clone(), holds, value, at: field.offset, size: one * field.count });
            }
        }
    }
    if let Some(field) = body.filter(|_| length > size) {
        let tail = length - size;
        let value = match (&field.holds, payload) {
            (Type::Text, Payload::Small(bytes)) => match std::str::from_utf8(&bytes[size as usize..]) {
                Ok(text) => {
                    let mut quoted = String::new();
                    quote(&mut quoted, text);
                    quoted
                }
                Err(_) => format!("<{tail} bytes>"),
            },
            (Type::List(item), _) => match size_of(item, shapes).filter(|&one| one > 0) {
                Some(one) => format!("<{} items>", tail / one),
                None => format!("<{tail} bytes>"),
            },
            _ => format!("<{tail} bytes>"),
        };
        all.push(FieldRead { name: field.name.clone(), holds: field.holds.word(shapes), value, at: size, size: tail });
    }
    Ok(Some(all))
}

/// Whether a payload that reads one way has no bytes, so a line has no word of it.
pub(super) fn takes_nothing(kinds: &Kinds, reads: Reads) -> bool {
    matches!(reads, Reads::Shape(at) if matches!(&kinds.shapes()[at as usize], shape if shape.size() == 0 && body_of(shape).is_none()))
}

/// How many bytes lie before what `<200 bytes>` stands for.
pub(super) fn head_size(kinds: &Kinds, reads: Reads) -> u64 {
    if let Reads::Shape(at) = reads { kinds.shapes()[at as usize].size() } else { 0 }
}

fn body_of(shape: &Shape) -> Option<&Field> {
    match shape {
        Shape::Record(record) => record.fields.iter().find(|field| field.body),
        Shape::Enum(_) => None,
    }
}

/// Whether a body is written as its digits.
fn is_hex(holds: &Type) -> bool {
    matches!(holds, Type::Bytes) || *holds == Type::List(Box::new(Type::Number(Number::U8)))
}

/// The fields of a record that lie in its own bytes.
fn flat<'a>(record: &'a Record, shapes: &'a [Shape]) -> impl Iterator<Item = (usize, &'a Field, u64)> {
    record.fields.iter().enumerate().filter_map(|(at, field)| Some((at, field, field.in_place(shapes)?)))
}

/// The one field of a record that is nothing but a value, which is written without a name.
fn only<'a>(record: &'a Record, shapes: &'a [Shape]) -> Option<(usize, &'a Field, u64)> {
    let mut all = flat(record, shapes);
    all.next().filter(|(_, field, _)| !record.partial && field.name.is_empty() && all.next().is_none())
}

/// The record of a list's items, when each is a row with a column for each field.
fn in_columns<'a>(item: &Type, shapes: &'a [Shape]) -> Option<&'a Record> {
    let Type::Shape(at) = item else { return None };
    let Shape::Record(record) = &shapes[*at as usize] else { return None };
    (!record.partial && flat(record, shapes).next().is_some() && only(record, shapes).is_none()).then_some(record)
}

/// Values of a type as text, one after another where there are several.
pub fn one(kinds: &Kinds, holds: &Type, bytes: &[u8]) -> Option<String> {
    let size = size_of(holds, kinds.shapes()).filter(|&size| size > 0)? as usize;
    let mut line = String::new();
    for value in bytes.chunks_exact(size) {
        line.push_str(if line.is_empty() { "" } else { " " });
        Printer { kinds, whole: true }.value(&mut line, holds, value)?;
    }
    Some(line)
}

struct Printer<'a> {
    kinds: &'a Kinds,
    /// Fields with their default are written too.
    whole: bool,
}

impl Printer<'_> {
    /// `None` for bytes that have no text but their digits.
    fn payload(&self, shape: &Shape, head: &[u8], tail: &[u8]) -> Option<(String, Vec<String>)> {
        let shapes = self.kinds.shapes();
        let (mut line, mut rows) = (String::new(), Vec::new());
        let Shape::Record(record) = shape else {
            self.shape(&mut line, shape, head)?;
            return Some((line, rows));
        };
        if flat(record, shapes).next().is_some() || record.partial {
            self.shape(&mut line, shape, head)?;
        }
        let Some(field) = body_of(shape).filter(|_| !tail.is_empty()) else { return Some((line, rows)) };
        if !line.is_empty() {
            line.push(' ');
        }
        match &field.holds {
            Type::Text => quote(&mut line, std::str::from_utf8(tail).ok()?),
            holds if is_hex(holds) => line.push_str(&format!("0x{}", hex(tail))),
            Type::List(item) => {
                let size = size_of(item, shapes)? as usize;
                if !tail.len().is_multiple_of(size) {
                    return None;
                }
                if let Some(of_item) = in_columns(item, shapes) {
                    let mut names = String::new();
                    for (_, field, _) in flat(of_item, shapes) {
                        names.push_str(if names.is_empty() { "" } else { ", " });
                        name(&mut names, &field.name);
                    }
                    line.push_str(&format!("[{names}]"));
                    for item in tail.chunks(size) {
                        let mut row = String::new();
                        for (_, field, size) in flat(of_item, shapes) {
                            row.push_str(if row.is_empty() { "" } else { ", " });
                            self.field(&mut row, field, size, item)?;
                        }
                        rows.push(row);
                    }
                } else {
                    let columns = if matches!(**item, Type::Number(_)) { self.columns(record, field, head) } else { 1 };
                    for some in tail.chunks(size * columns) {
                        let mut row = String::new();
                        for value in some.chunks(size) {
                            row.push_str(if row.is_empty() { "" } else { " " });
                            self.value(&mut row, item, value)?;
                        }
                        rows.push(row);
                    }
                }
            }
            _ => return None,
        }
        Some((line.trim_end().to_string(), rows))
    }

    /// How many numbers a row has: as many as the grid is wide, where it is one and that fits on a line.
    fn columns(&self, record: &Record, field: &Field, head: &[u8]) -> usize {
        let width = field.says.sides.last().and_then(|&side| {
            let side = &record.fields[side as usize];
            let Type::Number(number) = side.holds else { return None };
            number.whole(&head[side.offset as usize..][..number.size() as usize])
        });
        width.filter(|width| (1..=64).contains(width)).map_or(IN_A_ROW, |width| width as usize)
    }

    fn shape(&self, out: &mut String, shape: &Shape, bytes: &[u8]) -> Option<()> {
        let shapes = self.kinds.shapes();
        match shape {
            Shape::Record(record) => {
                if let Some((_, field, size)) = only(record, shapes) {
                    return self.field(out, field, size, bytes);
                }
                out.push('{');
                let mut is_first = true;
                for (at, field, size) in flat(record, shapes) {
                    let is_left_out = if record.partial {
                        bytes[at / 8] & 1 << (at % 8) == 0
                    } else {
                        let lies = field.offset as usize..(field.offset + size * field.count) as usize;
                        !self.whole && field.says.default.as_deref() == Some(&bytes[lies])
                    };
                    if is_left_out {
                        continue;
                    }
                    out.push_str(if is_first { "" } else { ", " });
                    is_first = false;
                    name(out, &field.name);
                    out.push(' ');
                    self.field(out, field, size, bytes)?;
                }
                out.push('}');
            }
            Shape::Enum(enum_) => {
                let value = enum_.tag.whole(&bytes[..enum_.tag.size() as usize])?;
                let case = enum_.cases.iter().find(|case| case.value as i128 == value)?;
                let is_alone = enum_.cases.iter().filter(|other| other.name == case.name).count() == 1;
                if is_alone && !case.name.is_empty() {
                    name(out, &case.name)
                } else {
                    out.push_str(&value.to_string())
                }
                if let Some(of_case) = case.record {
                    let shape = &shapes[of_case as usize];
                    out.push(' ');
                    self.shape(out, shape, &bytes[enum_.room as usize..][..shape.size() as usize])?;
                }
            }
        }
        Some(())
    }

    fn field(&self, out: &mut String, field: &Field, size: u64, bytes: &[u8]) -> Option<()> {
        let bytes = &bytes[field.offset as usize..][..(size * field.count) as usize];
        if field.count == 1 {
            return self.value(out, &field.holds, bytes);
        }
        if field.holds == Type::Number(Number::U8) {
            out.push_str(&format!("0x{}", hex(bytes)));
            return Some(());
        }
        out.push('(');
        for at in 0..field.count as usize {
            out.push_str(if at == 0 { "" } else { " " });
            self.value(out, &field.holds, &bytes[at * size as usize..][..size as usize])?;
        }
        out.push(')');
        Some(())
    }

    fn value(&self, out: &mut String, holds: &Type, bytes: &[u8]) -> Option<()> {
        match holds {
            Type::Number(number) => out.push_str(&number.text(bytes)),
            Type::Raw(_) => out.push_str(&format!("0x{}", hex(bytes))),
            Type::Shape(at) => self.shape(out, &self.kinds.shapes()[*at as usize], bytes)?,
            _ => return None,
        }
        Some(())
    }
}

/// A payload that a text gives.
#[derive(Clone, Debug, PartialEq)]
pub struct Given {
    pub bytes: Vec<u8>,
    /// The bytes are the record's head alone, and its body of this length stays as it is.
    pub kept: Option<u64>,
}

/// Why a text gives no payload, with the number of the row it is in.
pub type Not = (Option<usize>, String);

/// Reads a payload from its line and its rows, each with its number.
pub fn read(kinds: &Kinds, reads: Reads, line: &mut Cursor, rows: &[(usize, &str)]) -> Result<Given, Not> {
    let reader = Reading { kinds };
    let given = reader.payload(reads, line, rows)?;
    if let Some(&(at, row)) = rows.first()
        && !reader.has_rows(reads)
    {
        return Err((Some(at), format!("its kind has no rows, and here is `{row}`")));
    }
    Ok(given)
}

struct Reading<'a> {
    kinds: &'a Kinds,
}

type Got = Result<(), String>;

impl Reading<'_> {
    fn has_rows(&self, reads: Reads) -> bool {
        let Reads::Shape(at) = reads else { return false };
        body_of(&self.kinds.shapes()[at as usize])
            .is_some_and(|field| matches!(field.holds, Type::List(_)) && !is_hex(&field.holds))
    }

    fn payload(&self, reads: Reads, line: &mut Cursor, rows: &[(usize, &str)]) -> Result<Given, Not> {
        let on_line = |why: String| (None, why);
        let given = |bytes| Ok(Given { bytes, kept: None });
        let Reads::Shape(at) = reads else {
            line.eat("raw ");
            if let Some(length) = kept(line) {
                return Ok(Given { bytes: Vec::new(), kept: Some(length) });
            }
            return given(line.bytes().map_err(on_line)?);
        };
        if line.rest().starts_with("raw 0x") {
            line.skip(4);
            return given(line.bytes().map_err(on_line)?);
        }
        let shapes = self.kinds.shapes();
        let shape = &shapes[at as usize];
        let mut bytes = self.default(shape);
        let Shape::Record(record) = shape else {
            self.shape(shape, line, &mut bytes).map_err(on_line)?;
            return given(bytes);
        };
        let has_head = flat(record, shapes).next().is_some() || record.partial;
        let is_head = !matches!(line.rest().as_bytes().first(), None | Some(b'"' | b'[' | b'<' | b'|'));
        let is_said = has_head && (is_head && only(record, shapes).is_some() || line.rest().starts_with('{'));
        if is_said {
            self.shape(shape, line, &mut bytes).map_err(on_line)?;
        }
        let Some((place, field)) = record.fields.iter().enumerate().find(|(_, field)| field.body) else { return given(bytes) };
        let before = bytes.len();
        let length = kept(line);
        if length.is_some() && !is_said {
            return Ok(Given { bytes: Vec::new(), kept: length });
        }
        if length.is_none() {
            match &field.holds {
                Type::Text if line.rest().starts_with('"') => bytes.extend(line.string().map_err(on_line)?.into_bytes()),
                holds if is_hex(holds) && line.rest().starts_with("0x") => bytes.extend(line.bytes().map_err(on_line)?),
                Type::List(item) if !is_hex(&field.holds) => self.rows(item, line, rows, &mut bytes)?,
                _ => {}
            }
        }
        if record.partial && (length.is_some() || bytes.len() > before) {
            bytes[place / 8] |= 1 << (place % 8);
        }
        Ok(Given { bytes, kept: length })
    }

    fn rows(&self, item: &Type, line: &mut Cursor, rows: &[(usize, &str)], bytes: &mut Vec<u8>) -> Result<(), Not> {
        let shapes = self.kinds.shapes();
        let size = size_of(item, shapes).unwrap_or(0) as usize;
        let Some(record) = in_columns(item, shapes) else {
            for &(at, row) in rows {
                let mut row = Cursor::new(row);
                while !row.rest().is_empty() {
                    let mut value = self.default_of(item, size);
                    self.value(item, &mut row, &mut value).map_err(|why| (Some(at), why))?;
                    bytes.extend(value);
                }
            }
            return Ok(());
        };
        let mut columns: Vec<(usize, &Field, u64)> = flat(record, shapes).collect();
        if line.eat("[") {
            let all = std::mem::take(&mut columns);
            while !line.eat("]") {
                let name = line.name().ok_or_else(|| (None, format!("a column has a name, and here is {}", line.here())))?;
                let column = all.iter().find(|(at, field, _)| field.name == name && columns.iter().all(|(used, ..)| used != at));
                columns.push(*column.ok_or_else(|| (None, format!("its rows have no column `{name}` left")))?);
                if !line.rest().starts_with(']') {
                    line.expect(",").map_err(|why| (None, why))?;
                }
            }
        }
        for &(at, row) in rows {
            let mut row = Cursor::new(row);
            let mut value = self.default_of(item, size);
            for (place, (_, field, size)) in columns.iter().enumerate() {
                let separated = if place == 0 { Ok(()) } else { row.expect(",") };
                separated.and_then(|()| self.field(field, *size, &mut row, &mut value)).map_err(|why| (Some(at), why))?;
            }
            if !row.rest().is_empty() {
                return Err((Some(at), format!("the row has {} values and goes on with {}", columns.len(), row.here())));
            }
            bytes.extend(value);
        }
        Ok(())
    }

    /// What the bytes of a shape are where nothing is said: the default of each field, and the first case of an enum that has
    /// none for zero.
    fn default(&self, shape: &Shape) -> Vec<u8> {
        let mut bytes = vec![0; shape.size() as usize];
        match shape {
            Shape::Record(record) if !record.partial => {
                for (_, field, size) in flat(record, self.kinds.shapes()) {
                    let into = &mut bytes[field.offset as usize..][..(size * field.count) as usize];
                    match &field.says.default {
                        Some(default) => into.copy_from_slice(default),
                        None if size > 0 => {
                            let one = self.default_of(&field.holds, size as usize);
                            into.chunks_mut(size as usize).for_each(|into| into.copy_from_slice(&one));
                        }
                        None => {}
                    }
                }
            }
            Shape::Enum(enum_) if !enum_.cases.iter().any(|case| case.value == 0) => {
                if let Some(value) = enum_.cases.first().and_then(|case| enum_.tag.of_whole(case.value as i128)) {
                    bytes[..value.len()].copy_from_slice(&value);
                }
            }
            _ => {}
        }
        bytes
    }

    fn default_of(&self, holds: &Type, size: usize) -> Vec<u8> {
        if let Type::Shape(at) = holds { self.default(&self.kinds.shapes()[*at as usize]) } else { vec![0; size] }
    }

    fn shape(&self, shape: &Shape, line: &mut Cursor, into: &mut [u8]) -> Got {
        let shapes = self.kinds.shapes();
        match shape {
            Shape::Record(record) => {
                if let Some((_, field, size)) = only(record, shapes) {
                    return self.field(field, size, line, into);
                }
                line.expect("{")?;
                let mut used = vec![false; record.fields.len()];
                while !line.eat("}") {
                    let name = line.name().ok_or_else(|| format!("a field has a name, and here is {}", line.here()))?;
                    let found = flat(record, shapes).find(|(at, field, _)| field.name == name && !used[*at]);
                    let (at, field, size) = found.ok_or_else(|| self.no_field(record, &name))?;
                    used[at] = true;
                    self.field(field, size, line, into)?;
                    if record.partial {
                        into[at / 8] |= 1 << (at % 8);
                    }
                    if !line.rest().starts_with('}') {
                        line.expect(",")?;
                    }
                }
                Ok(())
            }
            Shape::Enum(enum_) => {
                let start = line.clone();
                let case = match line.name() {
                    Some(name) => enum_.cases.iter().find(|case| case.name == name),
                    None => {
                        let value: Option<i64> = line.number().parse().ok();
                        enum_.cases.iter().find(|case| Some(case.value) == value)
                    }
                };
                let case = case.ok_or_else(|| {
                    let names: Vec<&str> = enum_.cases.iter().map(|case| case.name.as_str()).collect();
                    format!("it is one of {}, and here is {}", names.join(", "), start.here())
                })?;
                into.fill(0);
                let value = enum_.tag.of_whole(case.value as i128).ok_or("its value has no place in its enum")?;
                into[..value.len()].copy_from_slice(&value);
                let Some(of_case) = case.record.map(|at| &shapes[at as usize]) else { return Ok(()) };
                let into = &mut into[enum_.room as usize..][..of_case.size() as usize];
                into.copy_from_slice(&self.default(of_case));
                self.shape(of_case, line, into)
            }
        }
    }

    fn no_field(&self, record: &Record, name: &str) -> String {
        let names: Vec<&str> = flat(record, self.kinds.shapes()).map(|(_, field, _)| field.name.as_str()).collect();
        if names.contains(&name) {
            format!("`{name}` is said twice")
        } else {
            format!("its fields are {}, and none is `{name}`", names.join(", "))
        }
    }

    fn field(&self, field: &Field, size: u64, line: &mut Cursor, into: &mut [u8]) -> Got {
        let into = &mut into[field.offset as usize..][..(size * field.count) as usize];
        if field.count == 1 {
            return self.value(&field.holds, line, into);
        }
        if field.holds == Type::Number(Number::U8) {
            return exactly(line, into);
        }
        line.expect("(")?;
        for at in 0..field.count as usize {
            self.value(&field.holds, line, &mut into[at * size as usize..][..size as usize])?;
        }
        line.expect(")")
    }

    fn value(&self, holds: &Type, line: &mut Cursor, into: &mut [u8]) -> Got {
        match holds {
            Type::Number(number) => {
                let here = line.here();
                let text = line.number();
                let value = number.read(text).ok_or_else(|| format!("a {} goes here, and here is {here}", number.word()))?;
                into.copy_from_slice(&value);
                Ok(())
            }
            Type::Raw(_) => exactly(line, into),
            Type::Shape(at) => self.shape(&self.kinds.shapes()[*at as usize], line, into),
            _ => Err("it has no fixed size".into()),
        }
    }
}

fn exactly(line: &mut Cursor, into: &mut [u8]) -> Got {
    let bytes = line.bytes()?;
    if bytes.len() != into.len() {
        return Err(format!("{} bytes go here, and here are {}", into.len(), bytes.len()));
    }
    into.copy_from_slice(&bytes);
    Ok(())
}

/// `<200 bytes>`, which stands for a body that stays as it is.
fn kept(line: &mut Cursor) -> Option<u64> {
    let (count, after) = line.rest().strip_prefix('<')?.split_once(" bytes>")?;
    let length = count.parse().ok()?;
    line.skip(line.rest().len() - after.len());
    Some(length)
}

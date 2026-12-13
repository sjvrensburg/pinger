//! Tunable variants of a playtest matrix: `--tunables speed=60,90,120`.
//!
//! A variant sets fields of tunable files (`assets/tuning/<stem>.ron`) to
//! values. A key is `stem.field` (a nested field: `stem.outer.inner`), or an
//! alias ([`ALIASES`]: `speed` is `wave.sound_speed_mps`, the sound speed of
//! ADR 0004). The game gets each changed file as a session tunables override
//! (the whole RON text, so the run's `.pingrec` records it and replays it):
//! the shipped file with just that field's value replaced, comments and all
//! ([`set_field`]). The game validates the result when the session starts.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::Path;

/// Short names for the dials playtests turn most: `(alias, stem.field)`.
pub const ALIASES: [(&str, &str); 2] = [
    ("speed", "wave.sound_speed_mps"),
    ("courant", "wave.courant"),
];

/// A tunables key: which file, which field path.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct FieldKey {
    /// File stem (`wave`).
    pub stem: String,
    /// Field path inside it (`["sound_speed_mps"]`).
    pub path: Vec<String>,
}

impl FieldKey {
    /// `speed`, `wave.sound_speed_mps`, `creatures.latcher.body.radius_m`.
    pub fn parse(key: &str) -> Result<Self, String> {
        let full = ALIASES
            .iter()
            .find(|(a, _)| *a == key)
            .map_or(key, |(_, f)| *f);
        let mut parts = full.split('.');
        let stem = parts.next().unwrap_or_default();
        let path: Vec<String> = parts.map(str::to_owned).collect();
        let ident =
            |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !ident(stem) || path.is_empty() || !path.iter().all(|p| ident(p)) {
            return Err(format!(
                "tunables key `{key}`: expected stem.field (e.g. wave.sound_speed_mps) or one of {}",
                ALIASES.map(|(a, _)| a).join(", ")
            ));
        }
        Ok(Self {
            stem: stem.to_owned(),
            path,
        })
    }

    /// `stem.field.path`.
    pub fn dotted(&self) -> String {
        format!("{}.{}", self.stem, self.path.join("."))
    }
}

/// `a.{b,c}_x` → `a.b_x`, `a.c_x` (one brace group; none: the key itself).
pub fn expand_braces(key: &str) -> Vec<String> {
    match (key.find('{'), key.find('}')) {
        (Some(a), Some(b)) if a < b => key[a + 1..b]
            .split(',')
            .map(|alt| format!("{}{}{}", &key[..a], alt.trim(), &key[b + 1..]))
            .collect(),
        _ => vec![key.to_owned()],
    }
}

/// One `--tunables KEY=V1,V2,...` axis. The key may name several fields
/// with one brace group, set together:
/// `fauna.listener.brain.{patrol,investigate,hunt}_speed_mps=*0.7,*1.0`.
#[derive(Debug, Clone, PartialEq)]
pub struct Axis {
    /// What the user wrote before `=` (the label in reports).
    pub name: String,
    /// The fields it sets (one, or several from a `{a,b}` group in the
    /// key: each gets the same value).
    pub keys: Vec<FieldKey>,
    /// The values, as RON text.
    pub values: Vec<String>,
}

impl Axis {
    /// `speed=60,90,120`.
    pub fn parse(arg: &str) -> Result<Self, String> {
        let (name, values) = arg
            .split_once('=')
            .ok_or_else(|| format!("--tunables `{arg}`: expected KEY=V1,V2,..."))?;
        let name = name.trim();
        let values: Vec<String> = values
            .split(',')
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
            .collect();
        if values.is_empty() {
            return Err(format!("--tunables `{arg}`: no values"));
        }
        Ok(Self {
            name: name.to_owned(),
            keys: expand_braces(name)
                .iter()
                .map(|k| FieldKey::parse(k))
                .collect::<Result<_, _>>()?,
            values,
        })
    }
}

/// A named variant: several settings together, `NAME=KEY=V;KEY=V;...`
/// (`--variant slow=fauna.listener.brain.hunt_speed_mps=*0.7;...`).
#[derive(Debug, Clone, PartialEq)]
pub struct NamedVariant {
    /// Its label in reports.
    pub name: String,
    /// `(key text, field, value)`.
    pub settings: Vec<(String, FieldKey, String)>,
}

impl NamedVariant {
    /// `slow=fauna.listener.brain.hunt_speed_mps=*0.7;clatter.charges=5`;
    /// a bare `NAME` (no settings) is the shipped tunables under that name.
    pub fn parse(arg: &str) -> Result<Self, String> {
        let (name, rest) = arg.split_once('=').unwrap_or((arg, ""));
        let name = name.trim();
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c))
        {
            return Err(format!(
                "--variant `{arg}`: expected NAME=KEY=VALUE;KEY=VALUE... (NAME: letters, digits, _ - .)"
            ));
        }
        let mut settings = Vec::new();
        for part in rest.split(';').map(str::trim).filter(|p| !p.is_empty()) {
            let (key, value) = part
                .split_once('=')
                .ok_or_else(|| format!("--variant `{arg}`: `{part}` is not KEY=VALUE"))?;
            let value = value.trim();
            if value.is_empty() || value.contains(',') {
                return Err(format!("--variant `{arg}`: `{part}` needs one value"));
            }
            settings.push((
                key.trim().to_owned(),
                FieldKey::parse(key.trim())?,
                value.to_owned(),
            ));
        }
        Ok(Self {
            name: name.to_owned(),
            settings,
        })
    }
}

/// One cell of the tunables product: its label and the session overrides
/// (stem → RON text) that make it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Variant {
    /// `speed=60` (several axes: `speed=60 courant=0.7`); `default` with no
    /// axes.
    pub label: String,
    /// The settings, `(axis name, value)`, in axis order.
    pub settings: Vec<(String, String)>,
    /// Session tunables overrides: file stem → its whole RON text.
    pub overrides: BTreeMap<String, String>,
}

impl Variant {
    /// The label as a file-name fragment (`speed60`, `default`).
    pub fn slug(&self) -> String {
        if self.settings.is_empty() {
            return "default".into();
        }
        let slug = self
            .settings
            .iter()
            .map(|(k, v)| {
                let k = if k == "variant" { "" } else { k.as_str() };
                format!("{k}{v}")
                    .chars()
                    .map(|c| match c {
                        '*' => 'x',
                        c if c.is_ascii_alphanumeric() => c,
                        _ => '-',
                    })
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("_");
        if slug.len() <= SLUG_MAX {
            return slug;
        }
        // Long keys: a prefix and a hash of the whole label (unique, short).
        let hash = self.label.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
        });
        format!("{}-{:08x}", &slug[..SLUG_MAX - 9], hash as u32)
    }
}

/// The longest [`Variant::slug`] before it is shortened with a hash.
pub const SLUG_MAX: usize = 40;

/// Every combination of the axes' values (the first axis varies slowest),
/// each turned into overrides of the files read by `base` (stem → the
/// shipped RON text). No axes: the one `default` variant.
pub fn variants(
    axes: &[Axis],
    base: &dyn Fn(&str) -> Result<String, String>,
) -> Result<Vec<Variant>, String> {
    variants_with(&[], axes, base)
}

/// [`variants`] after the named variants: each named variant (or the
/// default, with none) times the product of the axes. A named variant's
/// label is its name (then the axis settings).
pub fn variants_with(
    named: &[NamedVariant],
    axes: &[Axis],
    base: &dyn Fn(&str) -> Result<String, String>,
) -> Result<Vec<Variant>, String> {
    let mut out = Vec::new();
    if named.is_empty() {
        out.push(Variant {
            label: "default".into(),
            ..Variant::default()
        });
    }
    for n in named {
        let mut w = Variant {
            label: n.name.clone(),
            settings: vec![("variant".into(), n.name.clone())],
            ..Variant::default()
        };
        for (_, key, value) in &n.settings {
            let text = match w.overrides.get(&key.stem) {
                Some(t) => t.clone(),
                None => base(&key.stem)?,
            };
            let patched = set_field(&text, &key.path, value)
                .map_err(|e| format!("variant {}: {}: {e}", n.name, key.dotted()))?;
            w.overrides.insert(key.stem.clone(), patched);
        }
        out.push(w);
    }
    for axis in axes {
        let mut next = Vec::new();
        for v in &out {
            for value in &axis.values {
                let mut w = v.clone();
                for key in &axis.keys {
                    let text = match w.overrides.get(&key.stem) {
                        Some(t) => t.clone(),
                        None => base(&key.stem)?,
                    };
                    let patched = set_field(&text, &key.path, value)
                        .map_err(|e| format!("{}: {e}", key.dotted()))?;
                    w.overrides.insert(key.stem.clone(), patched);
                }
                w.settings.push((axis.name.clone(), value.clone()));
                w.label = w
                    .settings
                    .iter()
                    .map(|(k, v)| {
                        if k == "variant" {
                            v.clone()
                        } else {
                            format!("{k}={v}")
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                next.push(w);
            }
        }
        out = next;
    }
    Ok(out)
}

/// Reads `<dir>/<stem>.ron`.
pub fn file_reader(dir: &Path) -> impl Fn(&str) -> Result<String, String> + '_ {
    move |stem: &str| {
        let path = dir.join(format!("{stem}.ron"));
        std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))
    }
}

/// `text` (a RON struct) with the value of the field at `path` replaced by
/// `value`; comments, layout and every other field kept.
pub fn set_field(text: &str, path: &[String], value: &str) -> Result<String, String> {
    let mut span = outer_struct(text).ok_or("not a RON struct `( ... )`")?;
    for (i, name) in path.iter().enumerate() {
        let v = find_field(text, span.clone(), name)
            .ok_or_else(|| format!("no field `{}`", path[..=i].join(".")))?;
        if i + 1 == path.len() {
            // `60` for a float field (`90.0`) is written `60.0`: RON keeps
            // integers and floats apart.
            let old = &text[v.clone()];
            let scaled;
            let value = match value.strip_prefix('*') {
                Some(factor) => {
                    let k: f64 = factor
                        .parse()
                        .map_err(|_| format!("`{value}`: expected *FACTOR, e.g. *0.7"))?;
                    let x: f64 = old.parse().map_err(|_| {
                        format!("`{}` is `{old}`, not a number to scale", path.join("."))
                    })?;
                    scaled = format_scaled(x * k, old.contains('.'));
                    scaled.as_str()
                }
                None => value,
            };
            let float_field = old.contains('.') && old.parse::<f64>().is_ok();
            let integer = !value.is_empty()
                && value
                    .trim_start_matches('-')
                    .chars()
                    .all(|c| c.is_ascii_digit());
            let value = if float_field && integer {
                format!("{value}.0")
            } else {
                value.to_owned()
            };
            let mut out = String::with_capacity(text.len() + value.len());
            out.push_str(&text[..v.start]);
            out.push_str(&value);
            out.push_str(&text[v.end..]);
            return Ok(out);
        }
        span = inner_struct(text, v.clone())
            .ok_or_else(|| format!("`{}` is not a struct", path[..=i].join(".")))?;
    }
    Err("empty field path".into())
}

/// `x` as RON: a float keeps a decimal point (at most 6 decimals); an
/// integer field is rounded.
fn format_scaled(x: f64, float: bool) -> String {
    if !float {
        return format!("{}", x.round() as i64);
    }
    let s = format!("{x:.6}");
    let s = s.trim_end_matches('0');
    if s.ends_with('.') {
        format!("{s}0")
    } else {
        s.to_owned()
    }
}

/// The value text of the field at `path` in `text` (a RON struct).
pub fn get_field(text: &str, path: &[String]) -> Option<String> {
    let mut span = outer_struct(text)?;
    for (i, name) in path.iter().enumerate() {
        let v = find_field(text, span.clone(), name)?;
        if i + 1 == path.len() {
            return Some(text[v].to_owned());
        }
        span = inner_struct(text, v)?;
    }
    None
}

/// Byte classes of RON text outside comments and strings.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Tok {
    Open,
    Close,
    Comma,
    Colon,
    Other,
}

/// The code characters of `text[range]` with their byte offsets, skipping
/// comments and string contents (a string is reported as one `Other`).
fn code(text: &str, range: Range<usize>) -> Vec<(usize, char, Tok)> {
    let s = &text[range.clone()];
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == b'/' && b.get(i + 1) == Some(&b'/') {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if c == b'/' && b.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                i += 1;
            }
            i += 2;
            continue;
        }
        if c == b'"' {
            out.push((range.start + i, '"', Tok::Other));
            i += 1;
            while i < b.len() && b[i] != b'"' {
                i += if b[i] == b'\\' { 2 } else { 1 };
            }
            i += 1;
            continue;
        }
        let ch = s[i..].chars().next().unwrap_or(' ');
        let tok = match ch {
            '(' | '[' | '{' => Tok::Open,
            ')' | ']' | '}' => Tok::Close,
            ',' => Tok::Comma,
            ':' => Tok::Colon,
            _ => Tok::Other,
        };
        out.push((range.start + i, ch, tok));
        i += ch.len_utf8();
    }
    out
}

/// The span of the outermost `( ... )` (its contents, without the parens).
fn outer_struct(text: &str) -> Option<Range<usize>> {
    inner_struct(text, 0..text.len())
}

/// Within `range` (a value such as `(a: 1)` or `Name(a: 1)`), the contents
/// of its first parenthesised group.
fn inner_struct(text: &str, range: Range<usize>) -> Option<Range<usize>> {
    let group = first_group(text, range)?;
    // `Some((a: 1))`: the struct is the one group inside the wrapper.
    let toks = code(text, group.clone());
    let solid: Vec<_> = toks.iter().filter(|t| !t.1.is_whitespace()).collect();
    if solid.first().is_some_and(|t| t.1 == '(') && solid.last().is_some_and(|t| t.1 == ')') {
        let inner = first_group(text, group.clone())?;
        if inner.end + 1 == solid.last().map_or(0, |t| t.0 + 1) {
            return Some(inner);
        }
    }
    Some(group)
}

/// Within `range`, the contents of its first parenthesised group.
fn first_group(text: &str, range: Range<usize>) -> Option<Range<usize>> {
    let toks = code(text, range);
    let open = toks.iter().position(|t| t.1 == '(')?;
    let mut depth = 0i32;
    for t in &toks[open..] {
        match t.2 {
            Tok::Open => depth += 1,
            Tok::Close => {
                depth -= 1;
                if depth == 0 {
                    return Some(toks[open].0 + 1..t.0);
                }
            }
            _ => {}
        }
    }
    None
}

/// In the struct contents `range`, the value span of field `name` (trimmed).
fn find_field(text: &str, range: Range<usize>, name: &str) -> Option<Range<usize>> {
    let toks = code(text, range.clone());
    let mut depth = 0i32;
    let mut i = 0;
    while i < toks.len() {
        let (at, ch, tok) = toks[i];
        match tok {
            Tok::Open => depth += 1,
            Tok::Close => depth -= 1,
            _ => {}
        }
        let starts_ident = depth == 0
            && (ch.is_ascii_alphabetic() || ch == '_')
            && (i == 0 || !is_ident(toks[i - 1].1) || toks[i - 1].0 + 1 != at);
        if starts_ident {
            let mut j = i;
            while j < toks.len() && is_ident(toks[j].1) && toks[j].0 == at + (j - i) {
                j += 1;
            }
            let ident = &text[at..at + (j - i)];
            let mut k = j;
            while k < toks.len() && toks[k].1.is_whitespace() {
                k += 1;
            }
            if ident == name && toks.get(k).is_some_and(|t| t.2 == Tok::Colon) {
                // The value: after the colon to the next comma or close at depth 0.
                let mut v = k + 1;
                while v < toks.len() && toks[v].1.is_whitespace() {
                    v += 1;
                }
                let start = toks.get(v).map_or(range.end, |t| t.0);
                let mut d = 0i32;
                let mut end = range.end;
                let mut last = start;
                for t in &toks[v..] {
                    match t.2 {
                        Tok::Open => d += 1,
                        Tok::Close if d == 0 => {
                            end = last;
                            break;
                        }
                        Tok::Close => d -= 1,
                        Tok::Comma if d == 0 => {
                            end = last;
                            break;
                        }
                        _ => {}
                    }
                    if !t.1.is_whitespace() {
                        last = t.0 + t.1.len_utf8();
                        // A string token stands for the whole literal.
                        if t.1 == '"' {
                            last = string_end(text, t.0);
                        }
                    }
                    end = last;
                }
                return Some(start..end);
            }
            i = j;
            continue;
        }
        i += 1;
    }
    None
}

fn is_ident(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// The byte after the string literal starting at `at` (its opening quote).
fn string_end(text: &str, at: usize) -> usize {
    let b = text.as_bytes();
    let mut i = at + 1;
    while i < b.len() && b[i] != b'"' {
        i += if b[i] == b'\\' { 2 } else { 1 };
    }
    (i + 1).min(b.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAVE: &str = "// Wave timing.\n// sound_speed_mps: 1.0 in a comment\n(\n    // Game sound speed.\n    sound_speed_mps: 90.0,\n    courant: 0.8,\n)\n";

    fn path(p: &str) -> Vec<String> {
        p.split('.').map(str::to_owned).collect()
    }

    #[test]
    fn keys_and_aliases() {
        let k = FieldKey::parse("speed").expect("alias");
        assert_eq!(expand_braces("f.{a, b}_x"), ["f.a_x", "f.b_x"]);
        assert_eq!(k.dotted(), "wave.sound_speed_mps");
        let k = FieldKey::parse("creatures.latcher.body.radius_m").expect("nested");
        assert_eq!(k.stem, "creatures");
        assert_eq!(k.path, ["latcher", "body", "radius_m"]);
        for bad in ["wave", "", "wave.", "wa ve.x", "a.b-c"] {
            assert!(FieldKey::parse(bad).is_err(), "{bad}");
        }
        let a = Axis::parse("speed=60, 90,120").expect("axis");
        assert_eq!(a.values, ["60", "90", "120"]);
        assert!(Axis::parse("speed").is_err());
        assert!(Axis::parse("speed=").is_err());
    }

    #[test]
    fn set_field_replaces_only_the_value() {
        let out = set_field(WAVE, &path("sound_speed_mps"), "60.0").expect("set");
        assert!(out.contains("    sound_speed_mps: 60.0,\n"), "{out}");
        assert!(out.contains("1.0 in a comment"), "comments kept: {out}");
        assert!(out.contains("courant: 0.8,"));
        let out = set_field(WAVE, &path("courant"), "0.7").expect("set");
        assert!(out.contains("courant: 0.7,"), "{out}");
        assert!(set_field(WAVE, &path("nope"), "1").is_err());
        assert_eq!(
            get_field(WAVE, &path("sound_speed_mps")).as_deref(),
            Some("90.0")
        );
        assert_eq!(get_field(WAVE, &path("nope")), None);
        assert!(set_field("90.0", &path("x"), "1").is_err());
    }

    #[test]
    fn set_field_handles_nesting_strings_and_last_fields() {
        let text = r#"(
    name: "a, (b)", // trailing ) comment
    spawns: [(species: Latcher, at: (x: 1.0, y: 2.0))],
    latcher: (
        body: (radius_m: 0.6, accel_mps2: 0.5),
        scrape: 115.0
    ),
    last: Some(3)
)"#;
        let out = set_field(text, &path("latcher.body.radius_m"), "0.9").expect("nested");
        assert!(
            out.contains("body: (radius_m: 0.9, accel_mps2: 0.5)"),
            "{out}"
        );
        let out = set_field(text, &path("latcher.scrape"), "100.0").expect("last in struct");
        assert!(out.contains("scrape: 100.0\n    ),"), "{out}");
        let out = set_field(text, &path("last"), "None").expect("last field");
        assert!(out.ends_with("last: None\n)"), "{out}");
        let out = set_field(text, &path("name"), r#""z""#).expect("string");
        assert!(out.contains(r#"name: "z", // trailing"#), "{out}");
        // `x` inside a nested struct is not a top-level field.
        assert!(set_field(text, &path("x"), "1").is_err());
        // Spawns' inner fields are not top level either.
        assert!(set_field(text, &path("species"), "Listener").is_err());
    }

    const FAUNA: &str = "(\n    listener: (\n        hearing: Some((\n            threshold_db: 60.0,\n            snr_min_db: 6.0,\n        )),\n        brain: (\n            patrol_speed_mps: 1.5,\n            hunt_speed_mps: 3.5,\n            arrive: Some(6.0),\n        ),\n    ),\n)\n";

    #[test]
    fn nested_fields_options_and_multipliers() {
        let out =
            set_field(FAUNA, &path("listener.hearing.threshold_db"), "65").expect("Some((..))");
        assert!(out.contains("threshold_db: 65.0,"), "{out}");
        let out = set_field(FAUNA, &path("listener.brain.hunt_speed_mps"), "*0.7").expect("scale");
        assert!(out.contains("hunt_speed_mps: 2.45,"), "{out}");
        let out = set_field(FAUNA, &path("listener.brain.patrol_speed_mps"), "*1").expect("x1");
        assert!(out.contains("patrol_speed_mps: 1.5,"), "{out}");
        let out = set_field("(charges: 3)", &path("charges"), "*1.5").expect("int");
        assert_eq!(out, "(charges: 5)");
        assert!(set_field(FAUNA, &path("listener.brain.arrive"), "*2").is_err());
        assert!(set_field(FAUNA, &path("listener.brain.hunt_speed_mps"), "*x").is_err());
        assert!(set_field(FAUNA, &path("listener.hearing.nope"), "1").is_err());
        assert_eq!(format_scaled(1.0, true), "1.0");
        assert_eq!(format_scaled(2.4500000001, true), "2.45");
    }

    #[test]
    fn named_variants_set_several_fields() {
        let base = |stem: &str| match stem {
            "fauna" => Ok(FAUNA.to_string()),
            "wave" => Ok(WAVE.to_string()),
            other => Err(format!("no {other}")),
        };
        let slow = NamedVariant::parse(
            "slow=fauna.listener.brain.patrol_speed_mps=*0.7; fauna.listener.brain.hunt_speed_mps=*0.7",
        )
        .expect("slow");
        assert_eq!(slow.settings.len(), 2);
        let normal = NamedVariant::parse("normal").expect("bare");
        assert!(normal.settings.is_empty());
        for bad in [
            "",
            "=x=1",
            "a b=x.y=1",
            "s=fauna.x",
            "s=fauna.x=1,2",
            "s=speed",
        ] {
            assert!(NamedVariant::parse(bad).is_err(), "{bad}");
        }
        let axes = [Axis::parse("speed=60,120").expect("speed")];
        let v = variants_with(&[slow, normal], &axes, &base).expect("variants");
        let labels: Vec<&str> = v.iter().map(|v| v.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "slow speed=60",
                "slow speed=120",
                "normal speed=60",
                "normal speed=120"
            ]
        );
        assert_eq!(v[0].slug(), "slow_speed60");
        let fauna = &v[0].overrides["fauna"];
        assert!(
            fauna.contains("patrol_speed_mps: 1.05,") && fauna.contains("hunt_speed_mps: 2.45,"),
            "{fauna}"
        );
        assert!(!v[2].overrides.contains_key("fauna"));
        assert!(v[3].overrides["wave"].contains("sound_speed_mps: 120.0"));
        let bad = NamedVariant::parse("b=fauna.listener.nope=1").expect("parses");
        assert!(variants_with(&[bad], &[], &base).is_err());
        let a =
            Axis::parse("fauna.listener.brain.{patrol,hunt}_speed_mps=*0.7,*1.0").expect("axis");
        assert_eq!(a.values, ["*0.7", "*1.0"]);
        assert_eq!(a.keys.len(), 2);
        assert_eq!(a.keys[1].dotted(), "fauna.listener.brain.hunt_speed_mps");
        let v = variants(&[a], &base).expect("braces");
        assert_eq!(
            v[0].label,
            "fauna.listener.brain.{patrol,hunt}_speed_mps=*0.7"
        );
        assert!(v[0].slug().len() <= SLUG_MAX, "{}", v[0].slug());
        assert_ne!(v[0].slug(), v[1].slug());
        let fauna = &v[0].overrides["fauna"];
        assert!(
            fauna.contains("patrol_speed_mps: 1.05,") && fauna.contains("hunt_speed_mps: 2.45,"),
            "{fauna}"
        );
        assert_eq!(expand_braces("a.b"), ["a.b"]);
    }

    /// The first difficulty sweep's levers resolve in the shipped files.
    #[test]
    fn shipped_difficulty_levers_resolve() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/tuning");
        let read = file_reader(&dir);
        let axes = [
            Axis::parse("fauna.listener.brain.{patrol,investigate,hunt}_speed_mps=*0.7,*1.0")
                .expect("speeds"),
            Axis::parse("fauna.listener.hearing.threshold_db=60,65").expect("hearing"),
            Axis::parse("clatter.charges=3,5").expect("charges"),
            Axis::parse("speed=60,90,120").expect("sound speed"),
        ];
        let v = variants(&axes, &read).expect("the shipped files have these fields");
        assert_eq!(v.len(), 2 * 2 * 2 * 3);
        let first = &v[0];
        let fauna = &first.overrides["fauna"];
        for want in [
            "patrol_speed_mps: 1.05,",
            "investigate_speed_mps: 1.75,",
            "hunt_speed_mps: 2.45,",
            "threshold_db: 60.0,",
        ] {
            assert!(fauna.contains(want), "{want} in {fauna}");
        }
        // The Latcher's speeds are its own.
        assert!(fauna.contains("patrol_speed_mps: 0.5,"), "{fauna}");
        assert!(first.overrides["clatter"].contains("charges: 3,"));
        let ids: std::collections::BTreeSet<String> = v.iter().map(Variant::slug).collect();
        assert_eq!(ids.len(), v.len(), "slugs are unique");
    }

    #[test]
    fn variants_are_the_product_of_the_axes() {
        let base = |stem: &str| match stem {
            "wave" => Ok(WAVE.to_string()),
            other => Err(format!("no {other}")),
        };
        let none = variants(&[], &base).expect("none");
        assert_eq!(none.len(), 1);
        assert_eq!(none[0].label, "default");
        assert!(none[0].overrides.is_empty());
        let axes = [
            Axis::parse("speed=60,120").expect("speed"),
            Axis::parse("courant=0.7,0.8").expect("courant"),
        ];
        let v = variants(&axes, &base).expect("product");
        let labels: Vec<&str> = v.iter().map(|v| v.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "speed=60 courant=0.7",
                "speed=60 courant=0.8",
                "speed=120 courant=0.7",
                "speed=120 courant=0.8"
            ]
        );
        assert_eq!(v[2].slug(), "speed120_courant0-7");
        let wave = &v[2].overrides["wave"];
        assert!(wave.contains("sound_speed_mps: 120.0,") && wave.contains("courant: 0.7,"));
        let bad = [Axis::parse("fauna.x=1").expect("axis")];
        assert!(variants(&bad, &base).is_err());
    }
}

//! Canonical UTF-8 records. Values precede families and are shared by index,
//! so detaching many users of a deleted style costs no extra payload copies.
use super::*;
use std::{collections::BTreeSet, fmt::Write};

fn reference(r: &Reference) -> String {
    match r {
        Reference::BuiltIn(key) => format!("b{}", key.0),
        Reference::Custom(id) => format!("c{}", id.0),
    }
}

pub(super) fn encode(last: u64, families: &Families) -> Result<String, Error> {
    let mut values = BTreeMap::new();
    for family in families.values() {
        for (_, value) in family.styles.values() {
            values.insert(value, 0);
        }
        for choice in family.choices.values() {
            if let Choice::Edited { value, .. } = choice {
                values.insert(value, 0);
            }
        }
    }
    // Undo keeps the high-water mark. Reserve all its digits so the old
    // state still fits even after allocating the next power of ten.
    let mut out = format!("styles 1 {last:020}\n");
    for (index, (value, slot)) in values.iter_mut().enumerate() {
        *slot = index;
        write!(out, "v {} ", value.version).expect("string");
        for byte in value.bytes() {
            write!(out, "{byte:02x}").expect("string");
        }
        out.push('\n');
    }
    for (key, family) in families {
        writeln!(out, "f {}", key.0).expect("string");
        for (id, (name, value)) in &family.styles {
            writeln!(out, "s {} {} {name}", id.0, values[value]).expect("string");
        }
        for (scope, choice) in &family.choices {
            let target = match scope {
                Scope::All => "all".into(),
                Scope::Type(key) => format!("t{}", key.0),
                Scope::File(id) => format!("f{id:032x}"),
            };
            match choice {
                Choice::Use(r) => writeln!(out, "a {target} {}", reference(r)),
                Choice::Edited { base, value } => {
                    let source = base.as_ref().map(reference).unwrap_or_else(|| "-".into());
                    writeln!(out, "a {target} {source} {}", values[value])
                }
            }
            .expect("string");
        }
    }
    if out.len() > MAX_BYTES {
        return Err(Error::TooLarge);
    }
    Ok(out)
}

fn parse_ref(token: &str) -> Option<Reference> {
    if let Some(key) = token.strip_prefix('b') {
        Some(Reference::BuiltIn(Key::new(key).ok()?))
    } else {
        Some(Reference::Custom(StyleId(
            token.strip_prefix('c')?.parse().ok()?,
        )))
    }
}

fn parse_scope(token: &str) -> Option<Scope> {
    if token == "all" {
        Some(Scope::All)
    } else if let Some(key) = token.strip_prefix('t') {
        Some(Scope::Type(Key::new(key).ok()?))
    } else {
        Some(Scope::File(
            u128::from_str_radix(token.strip_prefix('f')?, 16).ok()?,
        ))
    }
}

fn parse(text: &str) -> Option<(u64, Families)> {
    let mut lines = text.lines();
    let last = lines.next()?.strip_prefix("styles 1 ")?.parse().ok()?;
    let mut families = Families::new();
    let mut current = None;
    let mut values = Vec::new();
    let mut ids = BTreeSet::new();
    let mut names = BTreeSet::new();
    for line in lines {
        let (tag, fields) = line.split_once(' ')?;
        let value = |index: &str| values.get(index.parse::<usize>().ok()?).cloned();
        match tag {
            "v" => {
                let (version, hex) = fields.split_once(' ')?;
                if hex.len() > MAX_VALUE_BYTES * 2
                    || !hex.is_ascii()
                    || !hex.len().is_multiple_of(2)
                {
                    return None;
                }
                let bytes = (0..hex.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
                    .collect::<Option<Vec<_>>>()?;
                values.push(Value::new(version.parse().ok()?, &bytes).ok()?);
            }
            "f" => {
                names.clear();
                let key = Key::new(fields).ok()?;
                if families.insert(key.clone(), Family::default()).is_some() {
                    return None;
                }
                current = Some(key);
            }
            "s" => {
                let family = families.get_mut(current.as_ref()?)?;
                let (id, rest) = fields.split_once(' ')?;
                let (slot, name) = rest.split_once(' ')?;
                let id = StyleId(id.parse().ok()?);
                if id.0 == 0 || id.0 > last || !ids.insert(id) || !names.insert(name.to_lowercase())
                {
                    return None;
                }
                validate_name(name).ok()?;
                family.styles.insert(id, (name.into(), value(slot)?));
            }
            "a" => {
                let family = families.get_mut(current.as_ref()?)?;
                let (target, source) = fields.split_once(' ')?;
                let choice = match source.split_once(' ') {
                    Some((base, slot)) => Choice::Edited {
                        base: if base == "-" {
                            None
                        } else {
                            Some(parse_ref(base)?)
                        },
                        value: value(slot)?,
                    },
                    None => Choice::Use(parse_ref(source)?),
                };
                family.check(&choice).ok()?;
                if family
                    .choices
                    .insert(parse_scope(target)?, choice)
                    .is_some()
                {
                    return None;
                }
            }
            _ => return None,
        }
    }
    if families
        .values()
        .any(|f| f.styles.is_empty() && f.choices.is_empty())
    {
        return None;
    }
    Some((last, families))
}

pub(super) fn decode(text: &str) -> Result<(u64, Families), Error> {
    let (last, families) = parse(text).ok_or(Error::Invalid)?;
    // Reject noncanonical, unused or reordered records rather than silently
    // discarding data on the next change.
    if encode(last, &families)? != text {
        return Err(Error::Invalid);
    }
    Ok((last, families))
}

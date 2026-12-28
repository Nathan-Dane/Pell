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
        for applied in family.choices.values() {
            if let Choice::Edited { value, .. } = &applied.choice {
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
    // A detached record replaces the custom token with a value index.
    // Reserve any extra digits for every direct user at admission. Deletion
    // can only remove values, so surviving sorted indices never increase.
    let mut reserve = 0;
    for (key, family) in families {
        writeln!(out, "f {}", key.0).expect("string");
        for (id, (name, value)) in &family.styles {
            writeln!(out, "s {} {} {name}", id.0, values[value]).expect("string");
        }
        for (scope, applied) in &family.choices {
            let target = match scope {
                Scope::All => "all".into(),
                Scope::Type(key) => format!("t{}", key.0),
                Scope::File(id) => match &applied.edit_kind {
                    Some(kind) => format!("f{id:032x}:{}", kind.0),
                    None => format!("f{id:032x}"),
                },
            };
            match &applied.choice {
                Choice::Use(r) => {
                    let token = reference(r);
                    if let Reference::Custom(id) = r {
                        let slot = values[&family.styles[id].1];
                        reserve += slot.to_string().len().saturating_sub(token.len());
                    }
                    writeln!(out, "a {target} {token}")
                }
                Choice::Edited { base: None, value } => {
                    writeln!(out, "d {target} {}", values[value])
                }
                Choice::Edited {
                    base: Some(base),
                    value,
                } => {
                    writeln!(out, "a {target} {} {}", reference(base), values[value])
                }
            }
            .expect("string");
        }
    }
    if out.len() + reserve > MAX_BYTES {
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
            "a" | "d" => {
                let family = families.get_mut(current.as_ref()?)?;
                let (target, source) = fields.split_once(' ')?;
                let choice = if tag == "d" {
                    Choice::Edited {
                        base: None,
                        value: value(source)?,
                    }
                } else if let Some((base, slot)) = source.split_once(' ') {
                    Choice::Edited {
                        base: Some(parse_ref(base)?),
                        value: value(slot)?,
                    }
                } else {
                    Choice::Use(parse_ref(source)?)
                };
                family.check(&choice).ok()?;
                let (scope, edit_kind) = match target.split_once(':') {
                    Some((file, kind)) => (parse_scope(file)?, Some(Key::new(kind).ok()?)),
                    None => (parse_scope(target)?, None),
                };
                if edit_kind.is_some() != (matches!(scope, Scope::File(_)) && choice.edits_custom())
                {
                    return None;
                }
                if family
                    .choices
                    .insert(scope, Applied { choice, edit_kind })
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

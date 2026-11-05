//! Narrow body-paragraph section formatting, without admitting story references.
//! This is intentionally separate from the older final-section/story subset.
use super::*;

fn unsupported_section() -> Error {
    unsupported("Unsupported body paragraph section declaration; layout and auxiliary stories are not inferred")
}
fn attributes(n: &Node, allowed: &[&str]) -> Result<(), Error> {
    if n.attrs
        .keys()
        .any(|(ns, key)| ns != W || !allowed.contains(&key.as_str()))
    {
        return Err(unsupported_section());
    }
    Ok(())
}
fn value<'a>(n: &'a Node, key: &str) -> Option<&'a str> {
    n.attrs.get(&(W.into(), key.into())).map(String::as_str)
}
fn integer(v: &str, min: i32, max: i32) -> Result<(), Error> {
    let digits = if min < 0 {
        v.strip_prefix('-').unwrap_or(v)
    } else {
        v
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(unsupported_section());
    }
    if !v.parse::<i32>().is_ok_and(|n| (min..=max).contains(&n)) {
        return Err(unsupported_section());
    }
    Ok(())
}
fn enumeration(n: &Node, key: &str, allowed: &[&str]) -> Result<(), Error> {
    if value(n, key).is_some_and(|v| !allowed.contains(&v)) {
        return Err(unsupported_section());
    }
    Ok(())
}
fn number(n: &Node, key: &str, min: i32, max: i32) -> Result<(), Error> {
    if let Some(v) = value(n, key) {
        integer(v, min, max)?;
    }
    Ok(())
}
const BOOLEAN: &[&str] = &["true", "false", "on", "off", "1", "0"];

fn declaration(n: &Node) -> Result<(), Error> {
    // No r:id, reference children, extensions, change records or arbitrary text.
    const CHILDREN: &[&str] = &["type", "pgSz", "pgMar", "cols", "titlePg", "docGrid"];
    only(n, CHILDREN)?;
    attributes(n, &["rsidRPr", "rsidDel", "rsidR", "rsidSect"])?;
    for v in n.attrs.values() {
        if v.len() != 8 || !v.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(unsupported_section());
        }
    }
    let mut previous = None;
    for c in &n.children {
        let order = CHILDREN
            .iter()
            .position(|name| *name == c.name)
            .ok_or_else(unsupported_section)?;
        if previous.is_some_and(|p| order <= p) {
            return Err(invalid());
        }
        previous = Some(order);
        structural(c)?;
        if !c.children.is_empty() {
            return Err(unsupported_section());
        }
        match c.name.as_str() {
            "type" => {
                attributes(c, &["val"])?;
                enumeration(
                    c,
                    "val",
                    &[
                        "nextPage",
                        "nextColumn",
                        "continuous",
                        "evenPage",
                        "oddPage",
                    ],
                )?;
            }
            "pgSz" => {
                attributes(c, &["w", "h", "orient", "code"])?;
                number(c, "w", 0, 31680)?;
                number(c, "h", 0, 31680)?;
                number(c, "code", 0, 65535)?;
                enumeration(c, "orient", &["portrait", "landscape"])?;
            }
            "pgMar" => {
                const KEYS: &[&str] = &[
                    "top", "right", "bottom", "left", "header", "footer", "gutter",
                ];
                attributes(c, KEYS)?;
                for key in KEYS {
                    let v = value(c, key).ok_or_else(invalid)?;
                    integer(
                        v,
                        if ["top", "bottom"].contains(key) {
                            -31680
                        } else {
                            0
                        },
                        31680,
                    )?;
                }
            }
            "cols" => {
                attributes(c, &["equalWidth", "space", "num", "sep"])?;
                number(c, "space", 0, 31680)?;
                number(c, "num", 1, 45)?;
                enumeration(c, "equalWidth", BOOLEAN)?;
                enumeration(c, "sep", BOOLEAN)?;
            }
            "titlePg" => {
                attributes(c, &["val"])?;
                enumeration(c, "val", BOOLEAN)?;
            }
            "docGrid" => {
                attributes(c, &["type", "linePitch", "charSpace"])?;
                enumeration(
                    c,
                    "type",
                    &["default", "lines", "linesAndChars", "snapToChars"],
                )?;
                number(c, "linePitch", 0, 31680)?;
                number(c, "charSpace", i32::MIN, i32::MAX)?;
            }
            _ => return Err(unsupported_section()),
        }
    }
    Ok(())
}

pub(super) fn discard_body_declarations(root: &mut Node) -> Result<(), Error> {
    // Full package XML/relationship admission has already run. Only remove a
    // fully validated formatting node; never a paragraph, run or story node.
    let body = root
        .children
        .iter_mut()
        .find(|n| n.is(W, "body"))
        .ok_or_else(invalid)?;
    for paragraph in body.children.iter_mut().filter(|n| n.is(W, "p")) {
        unique(paragraph, "pPr")?;
        if let Some(props) = paragraph.children.iter_mut().find(|n| n.is(W, "pPr")) {
            if let Some(section) = unique(props, "sectPr")? {
                if !props.children.last().is_some_and(|n| n.is(W, "sectPr")) {
                    return Err(invalid());
                }
                declaration(section)?;
            }
            props.children.retain(|n| !n.is(W, "sectPr"));
        }
    }
    Ok(())
}

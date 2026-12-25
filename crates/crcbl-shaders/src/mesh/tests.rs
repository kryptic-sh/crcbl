//! Shared helpers for `mesh`'s tests.

mod geometry;
mod layouts;
mod shader_copies;
mod shadow_filter;
mod views;

/// A `static const float` (or `float3`) declared in a shader source, by
/// name.
///
/// Reads the *shader's* number rather than restating it here, which is the
/// whole point of every threshold check below: a constant written twice is
/// one that can drift, and the copy in a test is the one nobody looks at.
fn shader_float(source: &str, name: &str) -> f32 {
    let literal = source
        .split_once(&format!("static const float {name} = "))
        .unwrap_or_else(|| panic!("the source declares `{name}`"))
        .1
        .split_once(';')
        .expect("a declaration ends in a semicolon")
        .0;
    literal
        .parse()
        .unwrap_or_else(|_| panic!("`{literal}` is not a float"))
}

/// Whether `line` names `word` as a whole identifier.
///
/// Substring matching will not do here: `instances_3` is a substring of
/// `visible_instances_3`, so a plain `contains` would read the store of one
/// as a mention of the other and the check below would report a read that
/// is not there.
fn names(line: &str, word: &str) -> bool {
    line.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .any(|found| found == word)
}

/// Pulls every `float2(x, y)` literal out of one `static const` table in
/// `shaders/mesh.slang`.
///
/// The two table tests below both need this and neither can ask the shader
/// compiler for it, so the tables are read the only way a host test can read
/// them: out of the source, between the declaration and its closing brace.
fn shader_table(name: &str) -> Vec<(f64, f64)> {
    let source = include_str!("../../shaders/mesh.slang");
    let start = source
        .find(&format!("{name}["))
        .unwrap_or_else(|| panic!("mesh.slang has no {name} table"));
    let body = &source[start..];
    let end = body.find("};").expect("an unterminated table");
    body[..end]
        .split("float2(")
        .skip(1)
        .map(|tail| {
            let (pair, _) = tail.split_once(')').expect("an unclosed float2");
            let (x, y) = pair.split_once(',').expect("a float2 of one component");
            (
                x.trim().parse().expect("a float2 x that is not a number"),
                y.trim().parse().expect("a float2 y that is not a number"),
            )
        })
        .collect()
}

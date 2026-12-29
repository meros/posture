//! Values as Nix has them written, for "Copy as Nix".

use serde_json::Value;

/// A JSON value as Nix would have it written, its later lines indented by
/// `indent` spaces. An attrset and a list of attrsets (`displays.profiles`)
/// take a line per item; a list of anything else stays on one.
pub fn literal(value: &Value, indent: usize) -> String {
    let lines = |open: char, close: char, lines: Vec<String>| {
        let pad = " ".repeat(indent);
        let body: String = lines.iter().map(|l| format!("{pad}  {l}\n")).collect();
        format!("{open}\n{body}{pad}{close}")
    };
    match value {
        Value::String(s) => string(s),
        Value::Array(items) if items.is_empty() => "[ ]".to_string(),
        Value::Array(items) => {
            let literal = |v: &Value| match literal(v, indent + 2) {
                // A list has no unary minus of its own.
                n if n.starts_with('-') => format!("({n})"),
                other => other,
            };
            let literals: Vec<String> = items.iter().map(literal).collect();
            if items.iter().any(Value::is_object) {
                lines('[', ']', literals)
            } else {
                format!("[ {} ]", literals.join(" "))
            }
        }
        Value::Object(fields) => {
            let field = |(key, value): (&String, &Value)| {
                format!("{} = {};", name(key), literal(value, indent + 2))
            };
            lines('{', '}', fields.iter().map(field).collect())
        }
        // Nix wants a point before the exponent: `1e-7` is no number to it.
        Value::Number(n) => match n.to_string().split_once('e') {
            Some((digits, power)) if !digits.contains('.') => format!("{digits}.0e{power}"),
            _ => n.to_string(),
        },
        other => other.to_string(),
    }
}

/// `s` as a Nix string.
pub fn string(s: &str) -> String {
    let s = s
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace("${", "\\${")
        .replace('\n', "\\n")
        // Nix reads one that is not escaped as a line break.
        .replace('\r', "\\r");
    format!("\"{s}\"")
}

/// The words Nix does not take as the name of an attribute, and `or`, which
/// it takes and treats differently.
const KEYWORDS: [&str; 10] = [
    "if", "then", "else", "assert", "with", "let", "in", "rec", "inherit", "or",
];

/// `key` as the name of an attribute: in quotes when Nix needs them.
fn name(key: &str) -> String {
    let plain = key.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '\'' | '-'))
        && !KEYWORDS.contains(&key);
    if plain { key.to_string() } else { string(key) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nix_value_is_one_nix_reads_back() {
        use serde_json::json;
        let nix = |v| literal(&v, 0);
        assert_eq!(nix(json!("a\"b")), r#""a\"b""#);
        assert_eq!(nix(json!(r"a\${b}")), r#""a\\\${b}""#);
        assert_eq!(nix(json!([])), "[ ]");
        // `[ 0 -5 ]` is a syntax error in Nix.
        assert_eq!(nix(json!([0, -5])), "[ 0 (-5) ]");
        assert_eq!(nix(json!(-5)), "-5");
        assert_eq!(
            nix(json!([{"name": "desk", "outputs": [{"position": [0, -5]}]}])),
            "[\n  {\n    name = \"desk\";\n    outputs = [\n      {\n        \
             position = [ 0 (-5) ];\n      }\n    ];\n  }\n]"
        );
    }
}

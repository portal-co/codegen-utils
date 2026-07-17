#![no_std]

//! Generic, allocation-backed host property name resolution for JavaScript
//! code generators.  This crate intentionally knows no consuming runtime's
//! method enums: each consumer supplies an `Input: Display` whose output is
//! its canonical ABI key.

extern crate alloc;

use alloc::collections::BTreeMap;
use alloc::string::{String, ToString};
use core::fmt::{self, Display, Write};

/// A JavaScript property key represented in a form that is safe to emit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JsMemberName {
    /// An ASCII JavaScript `IdentifierName`, emitted as `.name`.
    Dot(String),
    /// Any other property key, emitted as an escaped `[...]` string access.
    Computed(String),
}

impl JsMemberName {
    /// Validate and classify a property key for source emission.
    pub fn new(key: impl Into<String>) -> Self {
        let key = key.into();
        if is_identifier_name(&key) {
            Self::Dot(key)
        } else {
            Self::Computed(key)
        }
    }

    /// Append a member expression for `receiver` to `out`.
    pub fn emit_on(&self, receiver: &str, out: &mut String) {
        out.push_str(receiver);
        match self {
            Self::Dot(name) => {
                out.push('.');
                out.push_str(name);
            }
            Self::Computed(name) => {
                out.push('[');
                push_js_string(name, out);
                out.push(']');
            }
        }
    }

    /// Append a member call for `receiver` and pre-rendered `args_js` to `out`.
    pub fn emit_call(&self, receiver: &str, args_js: &str, out: &mut String) {
        self.emit_on(receiver, out);
        out.push('(');
        out.push_str(args_js);
        out.push(')');
    }

    /// Render a member expression into an owned string.
    pub fn on(&self, receiver: &str) -> String {
        let mut out = String::new();
        self.emit_on(receiver, &mut out);
        out
    }

    /// Render a member call into an owned string.
    pub fn call(&self, receiver: &str, args_js: &str) -> String {
        let mut out = String::new();
        self.emit_call(receiver, args_js, &mut out);
        out
    }
}

/// Property-access renderer returned by a [`HostMethodNames`] implementation.
pub trait PropertyAccess {
    fn emit_on(&self, receiver: &str, out: &mut String);
    fn emit_call(&self, receiver: &str, args_js: &str, out: &mut String);

    fn on(&self, receiver: &str) -> String {
        let mut out = String::new();
        self.emit_on(receiver, &mut out);
        out
    }

    fn call(&self, receiver: &str, args_js: &str) -> String {
        let mut out = String::new();
        self.emit_call(receiver, args_js, &mut out);
        out
    }
}

impl PropertyAccess for JsMemberName {
    fn emit_on(&self, receiver: &str, out: &mut String) {
        JsMemberName::emit_on(self, receiver, out)
    }

    fn emit_call(&self, receiver: &str, args_js: &str, out: &mut String) {
        JsMemberName::emit_call(self, receiver, args_js, out)
    }
}

/// A mapping did not contain the requested dependent-owned canonical key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingHostMethod {
    pub key: String,
}

impl Display for MissingHostMethod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "host method mapping has no entry for {:?}", self.key)
    }
}

/// Resolve a dependent-owned semantic ABI key to safe JavaScript access.
///
/// Consumers define their own input enum and its `Display` implementation;
/// this crate deliberately does not depend on any consumer's ABI inventory.
pub trait HostMethodNames<Input: Display>: Clone + 'static {
    type Property: PropertyAccess;

    fn property(&self, input: Input) -> Result<Self::Property, MissingHostMethod>;
}

/// The zero-sized standard ABI implementation.
#[derive(Clone, Copy, Debug, Default)]
pub struct CanonicalHostMethodNames;

impl<Input: Display> HostMethodNames<Input> for CanonicalHostMethodNames {
    type Property = JsMemberName;

    fn property(&self, input: Input) -> Result<Self::Property, MissingHostMethod> {
        Ok(JsMemberName::new(input.to_string()))
    }
}

/// A host-selected canonical-key to actual-property-key mapping.
#[derive(Clone, Debug, Default)]
pub struct MappedHostMethodNames {
    names: BTreeMap<String, JsMemberName>,
}

impl MappedHostMethodNames {
    pub fn new(names: impl IntoIterator<Item = (String, String)>) -> Self {
        Self {
            names: names
                .into_iter()
                .map(|(canonical, actual)| (canonical, JsMemberName::new(actual)))
                .collect(),
        }
    }

    pub fn insert(&mut self, canonical: impl Into<String>, actual: impl Into<String>) {
        self.names
            .insert(canonical.into(), JsMemberName::new(actual));
    }

    pub fn contains(&self, canonical: &str) -> bool {
        self.names.contains_key(canonical)
    }
}

impl<Input: Display> HostMethodNames<Input> for MappedHostMethodNames {
    type Property = JsMemberName;

    fn property(&self, input: Input) -> Result<Self::Property, MissingHostMethod> {
        let key = input.to_string();
        self.names
            .get(&key)
            .cloned()
            .ok_or(MissingHostMethod { key })
    }
}

fn is_identifier_name(key: &str) -> bool {
    let mut chars = key.bytes();
    match chars.next() {
        Some(b'$' | b'_') | Some(b'a'..=b'z') | Some(b'A'..=b'Z') => {}
        _ => return false,
    }
    chars.all(|c| matches!(c, b'$' | b'_' | b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9'))
}

fn push_js_string(value: &str, out: &mut String) {
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy)]
    enum Key {
        Get,
    }
    impl Display for Key {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("get")
        }
    }

    #[test]
    fn canonical_uses_dot_access() {
        let name = CanonicalHostMethodNames.property(Key::Get).unwrap();
        assert_eq!(name.call("tenant", "a, b"), "tenant.get(a, b)");
    }

    #[test]
    fn mapped_uses_dot_or_escaped_computed_access() {
        let dot = MappedHostMethodNames::new([(String::from("get"), String::from("a"))]);
        assert_eq!(dot.property(Key::Get).unwrap().on("tenant"), "tenant.a");
        let escaped =
            MappedHostMethodNames::new([(String::from("get"), String::from("not-a\\\"name"))]);
        assert_eq!(
            escaped.property(Key::Get).unwrap().on("tenant"),
            "tenant[\"not-a\\\\\\\"name\"]"
        );
    }

    #[test]
    fn missing_mapping_is_reported() {
        assert_eq!(
            MappedHostMethodNames::default()
                .property(Key::Get)
                .unwrap_err()
                .key,
            "get"
        );
    }
}

//! What a check runs on: the inputs, with a request for evidence after the Lean spec.
use pr00fview_core::domain::{freshness::Snapshot, symbols::is_simple_name};

use crate::verify::LEAN_SPEC;

/// Every input with its path. The only change is in the Lean spec, which gets a
/// `#print axioms` line for each theorem; the checkout is never written.
pub(super) fn files(inputs: &Snapshot, names: &[String]) -> Vec<(String, Vec<u8>)> {
    let staged = inputs.iter().map(|(path, bytes)| {
        let mut bytes = bytes.clone();
        if path.as_str() == LEAN_SPEC {
            if !bytes.is_empty() && !bytes.ends_with(b"\n") {
                bytes.push(b'\n');
            }
            for name in names.iter().filter(|name| is_simple_name(name)) {
                bytes.extend_from_slice(format!("#print axioms {name}\n").as_bytes());
            }
        }
        (path.to_string(), bytes)
    });
    staged.collect()
}

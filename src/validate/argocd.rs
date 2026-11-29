// The Argo CD binding (layout specification §12): the `argocd.yaml` file.
use serde_yaml_ng::{Mapping, Value};

use super::Findings;
use super::config::{Document, check_mapping, check_non_empty_strings, check_strings};

pub(super) const ARGOCD: Document = Document {
    file_name: "argocd.yaml",
    root_key: "argocd",
    root_section: "§10.5",
    mapping_section: "§12.3",
    check_fields,
};

/// The fields of `argocd` (layout specification §12.3).
pub(super) const FIELDS: [&str; 4] = [
    "project",
    "syncOptions",
    "managedNamespaceMetadata",
    "ignoreDifferences",
];

fn check_fields(argocd: &Mapping, file: &str, out: &mut Findings) {
    check_strings(argocd, &["project"], "§12.3", file, out);
    check_mapping(argocd, "managedNamespaceMetadata", "§12.3", file, out);
    check_sequence(
        argocd,
        "syncOptions",
        "strings",
        Value::is_string,
        file,
        out,
    );
    check_sequence(
        argocd,
        "ignoreDifferences",
        "mappings",
        Value::is_mapping,
        file,
        out,
    );
}

fn check_sequence(
    argocd: &Mapping,
    name: &str,
    items_name: &str,
    is_item: fn(&Value) -> bool,
    file: &str,
    out: &mut Findings,
) {
    match argocd.get(name) {
        None | Some(Value::Null) => {}
        Some(Value::Sequence(items)) if items.iter().all(is_item) => {}
        Some(_) => out.push(
            file,
            "§12.3",
            format!("`{name}` must be a sequence of {items_name}"),
        ),
    }
}

pub(super) fn check_effective(effective: &Mapping, file: &str, out: &mut Findings) {
    check_non_empty_strings(
        effective,
        &["project"],
        "effective `argocd` configuration",
        "§12.3",
        file,
        out,
    );
}

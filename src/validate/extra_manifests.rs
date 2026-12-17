//! An app's `extra-manifests/` that is a Kustomize directory (layout
//! specification §6.8): the kustomizations it reaches, checked without
//! running `kustomize`.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;
use serde_yaml_ng::Value;

use super::config::{Loaded, load};
use super::manifests::KUSTOMIZATION;
use super::source::{KUSTOMIZATION_FILES, is_remote, normalise, stays_inside};
use super::{Findings, is_dir, is_file, relative, unreadable};

const SECTION: &str = "§6.8";

/// The keys of a kustomization listing files or directories it builds from,
/// and whether a kustomization they reach builds generators, transformers or
/// validators rather than resources.
const LISTS: [(&str, Role); 9] = [
    ("resources", Role::Inherit),
    ("bases", Role::Inherit),
    ("components", Role::Inherit),
    ("generators", Role::Plugins),
    ("transformers", Role::Plugins),
    ("validators", Role::Plugins),
    ("crds", Role::File),
    ("configurations", Role::File),
    ("patchesStrategicMerge", Role::File),
];

/// The keys of a kustomization listing entries that name a file in `path`.
const PATHS: [&str; 3] = ["patches", "patchesJson6902", "replacements"];

const GENERATORS: [&str; 2] = ["configMapGenerator", "secretGenerator"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// What the reaching kustomization builds: resources or plugin configs.
    Inherit,
    /// Generator, transformer or validator configurations.
    Plugins,
    /// A file read as data, never a kustomization.
    File,
}

/// Checks `dir`, an app's `extra-manifests/` holding `kustomization.yaml`,
/// and every kustomization that one reaches.
pub(super) fn check(catalog: &Path, dir: &Path, out: &mut Findings) -> Result<()> {
    for name in KUSTOMIZATION_FILES
        .into_iter()
        .filter(|name| *name != KUSTOMIZATION)
    {
        let path = dir.join(name);
        if is_file(&path)? {
            out.push(
                &relative(catalog, &path),
                SECTION,
                format!(
                    "a Kustomize `extra-manifests/` holds `{KUSTOMIZATION}` and must not also hold `{name}`"
                ),
            );
        }
    }
    let mut walk = Walk {
        catalog,
        root: normalise(dir),
        seen: BTreeSet::new(),
        out,
    };
    walk.kustomization(&dir.join(KUSTOMIZATION), false)
}

struct Walk<'a> {
    catalog: &'a Path,
    /// The `extra-manifests/` directory, which every reference stays under.
    root: PathBuf,
    seen: BTreeSet<PathBuf>,
    out: &'a mut Findings,
}

impl Walk<'_> {
    /// Checks the kustomization file `path`; `plugins` when what it builds
    /// are generator, transformer or validator configurations.
    fn kustomization(&mut self, path: &Path, plugins: bool) -> Result<()> {
        if !self.seen.insert(normalise(path)) {
            return Ok(());
        }
        let file = relative(self.catalog, path);
        let value = match load(path)? {
            Loaded::Missing => return Ok(()),
            Loaded::Unparsable(error) => {
                self.out
                    .push(&file, SECTION, format!("unparsable YAML: {error}"));
                return Ok(());
            }
            Loaded::Value(value) => value,
        };
        if value.get("namespace").is_some_and(|v| !v.is_null()) {
            self.out.push(
                &file,
                SECTION,
                "sets `namespace`, which would override the namespace of each instance: \
                 a resource may carry its own namespace instead",
            );
        }
        if value.get("helmCharts").is_some_and(|v| !v.is_null()) {
            self.out.push(
                &file,
                SECTION,
                "sets `helmCharts`, which `kustomize build` renders only with `--enable-helm`: \
                 a Kustomize `extra-manifests/` builds with the default options",
            );
        }
        let dir = path.parent().unwrap_or(path);
        for (key, role) in LISTS {
            let Some(Value::Sequence(items)) = value.get(key) else {
                continue;
            };
            for item in items.iter().filter_map(Value::as_str) {
                if item.contains('\n') {
                    // An inline patch, or an inline plugin configuration.
                    if role == Role::Plugins {
                        self.plugin_configs(item, &file);
                    }
                    continue;
                }
                let plugins = match role {
                    Role::Inherit => plugins,
                    Role::Plugins => true,
                    Role::File => {
                        self.reference(dir, item, &file)?;
                        continue;
                    }
                };
                if let Some(target) = self.reference(dir, item, &file)? {
                    self.target(&target, plugins)?;
                }
            }
        }
        for key in PATHS {
            if let Some(Value::Sequence(entries)) = value.get(key) {
                for item in entries.iter().filter_map(|e| e.get("path")?.as_str()) {
                    self.reference(dir, item, &file)?;
                }
            }
        }
        for key in GENERATORS {
            if let Some(Value::Sequence(generators)) = value.get(key) {
                for generator in generators {
                    for item in generator_files(generator) {
                        self.reference(dir, item, &file)?;
                    }
                }
            }
        }
        if let Some(item) = value
            .get("openapi")
            .and_then(|o| o.get("path"))
            .and_then(Value::as_str)
        {
            self.reference(dir, item, &file)?;
        }
        Ok(())
    }

    /// The local path `reference`, from a kustomization in `dir`, once it is
    /// known to exist under `extra-manifests/`.
    fn reference(&mut self, dir: &Path, reference: &str, file: &str) -> Result<Option<PathBuf>> {
        let message = if is_remote(reference) {
            format!(
                "`{reference}` is a remote resource: a Kustomize `extra-manifests/` references \
                 only the files under it"
            )
        } else if stays_inside(dir, reference, &self.root) {
            let target = normalise(&dir.join(reference));
            if is_file(&target)? || is_dir(&target)? {
                return Ok(Some(target));
            }
            format!("`{reference}` does not exist: `kustomize build` fails")
        } else {
            format!(
                "`{reference}` reads files outside `{}/`: a Kustomize `extra-manifests/` \
                 references only the files under it",
                relative(self.catalog, &self.root)
            )
        };
        self.out.push(file, SECTION, message);
        Ok(None)
    }

    /// A resource, component, generator, transformer or validator entry: a
    /// directory holding a kustomization, or, for `plugins`, a file of
    /// plugin configurations.
    fn target(&mut self, target: &Path, plugins: bool) -> Result<()> {
        if is_dir(target)? {
            for name in KUSTOMIZATION_FILES {
                let path = target.join(name);
                if is_file(&path)? {
                    return self.kustomization(&path, plugins);
                }
            }
        } else if plugins {
            let text = fs::read_to_string(target).with_context(|| unreadable(target))?;
            self.plugin_configs(&text, &relative(self.catalog, target));
        }
        Ok(())
    }

    /// Checks the generator, transformer or validator configurations `text`
    /// holds: built-in ones only, and no `NamespaceTransformer`.
    fn plugin_configs(&mut self, text: &str, file: &str) {
        for document in serde_yaml_ng::Deserializer::from_str(text) {
            let Ok(config) = Value::deserialize(document) else {
                self.out
                    .push(file, SECTION, "unparsable plugin configuration");
                return;
            };
            let kind = config.get("kind").and_then(Value::as_str).unwrap_or("");
            // `kustomize build` loads a configuration as a built-in plugin
            // only with this `apiVersion`; any other one is an external
            // plugin, which needs `--enable-alpha-plugins`.
            let builtin = config.get("apiVersion").and_then(Value::as_str) == Some("builtin");
            let message = if !builtin {
                format!(
                    "`{kind}` is not a built-in plugin (`apiVersion: builtin`): `kustomize build` \
                     runs exec and KRM-function plugins only with options a Kustomize \
                     `extra-manifests/` does not get"
                )
            } else if kind == "NamespaceTransformer" {
                "uses a `NamespaceTransformer`, which would override the namespace of each \
                 instance: a resource may carry its own namespace instead"
                    .to_owned()
            } else if kind == "HelmChartInflationGenerator" {
                "uses a `HelmChartInflationGenerator`, which `kustomize build` runs only with \
                 `--enable-helm`: a Kustomize `extra-manifests/` builds with the default options"
                    .to_owned()
            } else {
                continue;
            };
            self.out.push(file, SECTION, message);
        }
    }
}

/// The files a `configMapGenerator` or `secretGenerator` entry reads:
/// `files`, as `<path>` or `<key>=<path>`, `envs` and `env`.
fn generator_files(generator: &Value) -> Vec<&str> {
    let mut files: Vec<&str> = Vec::new();
    if let Some(Value::Sequence(items)) = generator.get("files") {
        files.extend(
            items
                .iter()
                .filter_map(Value::as_str)
                .map(|item| item.split_once('=').map_or(item, |(_, path)| path)),
        );
    }
    if let Some(Value::Sequence(items)) = generator.get("envs") {
        files.extend(items.iter().filter_map(Value::as_str));
    }
    files.extend(generator.get("env").and_then(Value::as_str));
    files
}

#[cfg(test)]
mod tests {
    use serde_yaml_ng::Value;

    use super::generator_files;

    #[test]
    fn reads_the_path_of_a_keyed_generator_file() {
        let generator: Value = serde_yaml_ng::from_str(
            "name: code\nfiles:\n- main.py\n- app.py=src/app.py\nenvs:\n- a.env\nenv: b.env\n",
        )
        .unwrap();

        let files = generator_files(&generator);

        assert_eq!(files, ["main.py", "src/app.py", "a.env", "b.env"]);
    }
}

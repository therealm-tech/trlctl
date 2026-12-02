//! `trlctl sbom`: the charts and container images each cluster deploys, as a
//! `CycloneDX` document per cluster, read from what `render` renders.

pub mod cyclonedx;
pub mod image;
pub mod workloads;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;
use tracing::debug;

use self::cyclonedx::{
    Bom, Component, ComponentType, Dependency, ExternalReference, Hash, Metadata, Property,
    ReferenceType, Tools,
};
use self::image::Image;
use crate::docs::model::{Export, Instance};
use crate::output;
use crate::render::Rendered;
use crate::urls::to_https;
use crate::validate::unreadable;

/// The `CycloneDX` document of each cluster, keyed by cluster name.
///
/// # Errors
///
/// When the `Chart.yaml` of a chart of the repo catalogue at `catalog` cannot
/// be read.
pub fn documents(
    model: &Export,
    rendered: &[Rendered],
    catalog: &Path,
) -> Result<BTreeMap<String, Bom>> {
    let mut boms: BTreeMap<String, Bom> = BTreeMap::new();
    for instance in rendered {
        let id = instance.id();
        let Some(resolved) = model.instances.get(&id) else {
            continue;
        };
        let bom = boms
            .entry(instance.cluster.clone())
            .or_insert_with(|| empty(&instance.cluster));
        bom.components
            .push(component(&id, resolved, instance, catalog)?);
        let mut depends_on = resolved.dependencies.clone();
        depends_on.sort();
        bom.dependencies.push(Dependency {
            reference: id,
            depends_on,
        });
    }
    Ok(boms)
}

/// The output file of the document of `cluster`.
#[must_use]
pub fn file(cluster: &str) -> String {
    format!("{cluster}.cdx.json")
}

/// Refuses `out` before the layout is rendered: the whole directory, or
/// only the file of `cluster` when one is given, beside the others.
///
/// # Errors
///
/// As [`output::check`] or [`output::check_file`] refuse it.
pub fn check(
    out: &Path,
    cluster: Option<&str>,
    clean: bool,
    catalog: &Path,
    platform: &Path,
) -> Result<()> {
    let roots = [catalog, platform];
    match cluster {
        Some(cluster) => output::check_file(out, &roots, &file(cluster), clean),
        None => output::check(out, &roots, clean),
    }
}

/// Writes each document to `<out>/<cluster>.cdx.json` and returns the files
/// written, relative to `out`. With `cluster`, the other files of `out` stay.
///
/// # Errors
///
/// As [`check`] refuses `out`, and when a file cannot be written.
pub fn write(
    documents: &BTreeMap<String, Bom>,
    out: &Path,
    cluster: Option<&str>,
    clean: bool,
    catalog: &Path,
    platform: &Path,
) -> Result<Vec<PathBuf>> {
    check(out, cluster, clean, catalog, platform)?;
    output::prepare(out, clean && cluster.is_none())?;
    let mut written = Vec::new();
    for (cluster, bom) in documents {
        let file = file(cluster);
        output::write(out, &file, &(serde_json::to_string_pretty(bom)? + "\n"))?;
        written.push(PathBuf::from(file));
    }
    debug!(count = written.len(), out = %out.display(), "documents written");
    Ok(written)
}

fn empty(cluster: &str) -> Bom {
    let mut tool = Component::new(ComponentType::Application, "trlctl");
    tool.version = Some(env!("CARGO_PKG_VERSION").to_owned());
    let mut subject = Component::new(ComponentType::Platform, cluster);
    subject.bom_ref = Some(cluster.to_owned());
    Bom {
        schema: cyclonedx::SCHEMA,
        bom_format: "CycloneDX",
        spec_version: cyclonedx::SPEC_VERSION,
        version: 1,
        metadata: Metadata {
            tools: Tools {
                components: vec![tool],
            },
            component: subject,
        },
        components: Vec::new(),
        dependencies: Vec::new(),
    }
}

fn component(
    id: &str,
    resolved: &Instance,
    rendered: &Rendered,
    catalog: &Path,
) -> Result<Component> {
    let source = &resolved.source;
    let mut component = Component::new(
        ComponentType::Application,
        format!("{}/{}", resolved.app, resolved.instance),
    );
    component.bom_ref = Some(id.to_owned());
    component.group = Some(resolved.env.clone());
    if let Some(namespace) = &rendered.namespace {
        component
            .properties
            .push(Property::new("trlctl:namespace", namespace));
    }
    if let Some(kind) = &source.kind {
        component
            .properties
            .push(Property::new("trlctl:source:type", kind));
    }
    if let Some(path) = &source.path {
        component
            .properties
            .push(Property::new("trlctl:source:path", path));
    }
    component
        .properties
        .push(Property::new("trlctl:source:revision", &source.revision));
    match chart(id, resolved, catalog)? {
        Some(chart) => component.components.push(chart),
        None => component.external_references.push(ExternalReference {
            kind: ReferenceType::Vcs,
            url: git_url(&source.repository),
        }),
    }
    component.components.extend(images(id, rendered));
    Ok(component)
}

/// The chart the instance's source names, from a chart repository or an OCI
/// registry, or of the repo catalogue; `None` for any other source.
fn chart(id: &str, resolved: &Instance, catalog: &Path) -> Result<Option<Component>> {
    let source = &resolved.source;
    let (name, version, reference) = if let Some(chart) = &source.chart {
        let url = if source.repository.contains("://") {
            source.repository.clone()
        } else {
            format!("oci://{}", source.repository)
        };
        (
            chart.clone(),
            source.revision.clone(),
            ExternalReference {
                kind: ReferenceType::Distribution,
                url,
            },
        )
    } else if source.held_by_catalog && source.kind.as_deref() == Some("helm") {
        let path = catalog
            .join(source.path.as_deref().unwrap_or_default())
            .join("Chart.yaml");
        let text = fs::read_to_string(&path).with_context(|| unreadable(&path))?;
        let metadata: ChartMetadata =
            serde_yaml_ng::from_str(&text).with_context(|| unreadable(&path))?;
        (
            metadata.name,
            metadata.version,
            ExternalReference {
                kind: ReferenceType::Vcs,
                url: git_url(&source.repository),
            },
        )
    } else {
        return Ok(None);
    };
    let mut component = Component::new(ComponentType::Application, name);
    component.bom_ref = Some(format!("{id}#chart"));
    component.version = Some(version);
    component.external_references.push(reference);
    component
        .properties
        .push(Property::new("trlctl:kind", "helm-chart"));
    Ok(Some(component))
}

#[derive(Deserialize)]
struct ChartMetadata {
    name: String,
    version: String,
}

/// One component per image the instance's workloads run, with the workloads
/// that run it.
fn images(id: &str, rendered: &Rendered) -> Vec<Component> {
    let mut used: BTreeMap<Image, BTreeSet<String>> = BTreeMap::new();
    for object in &rendered.objects {
        for reference in workloads::images(object) {
            let Some(image) = Image::parse(reference) else {
                debug!(%id, kind = %object.kind, name = %object.name, "empty image reference");
                continue;
            };
            used.entry(image)
                .or_default()
                .insert(format!("{}/{}", object.kind, object.name));
        }
    }
    used.into_iter()
        .map(|(image, workloads)| {
            let mut component = Component::new(ComponentType::Container, image.name());
            component.bom_ref = Some(format!("{id}#{image}"));
            component.version = image.tag.clone().or_else(|| image.digest.clone());
            if let Some((alg, content)) = image.hash() {
                component.hashes.push(Hash {
                    alg,
                    content: content.to_owned(),
                });
            }
            component.purl = image.purl();
            component.properties = workloads
                .into_iter()
                .map(|workload| Property::new("trlctl:workload", workload))
                .collect();
            component
        })
        .collect()
}

/// A Git repository URL as a `CycloneDX` URL: an scp-like `user@host:path` is
/// no URI, so it takes its `https://` form.
fn git_url(repository: &str) -> String {
    to_https(repository)
        .filter(|_| !repository.contains("://"))
        .unwrap_or_else(|| repository.to_owned())
}

//! `trlctl sbom`: the charts and container images each cluster deploys, as a
//! `CycloneDX` document per cluster, read from what `render` renders and from
//! what each instance declares in `sbom`.

pub mod cyclonedx;
pub mod declared;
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
use self::declared::Declared;
use self::image::Image;
use crate::docs::model::{Export, Instance};
use crate::output;
use crate::render::Rendered;
use crate::urls::to_https;
use crate::validate::config::pointer_token;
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
    let effective: serde_yaml_ng::Value = serde_yaml_ng::to_value(&resolved.config.effective)?;
    let declared = effective
        .as_mapping()
        .map(|effective| Declared::read(effective).0)
        .unwrap_or_default();
    let provenance = &resolved.config.provenance;
    component
        .components
        .extend(declared_charts(id, &declared, provenance));
    component
        .components
        .extend(images(id, rendered, &declared, provenance));
    Ok(component)
}

/// The chart the instance's source names, from a chart repository or an OCI
/// registry, or of the repo catalogue; `None` for any other source.
fn chart(id: &str, resolved: &Instance, catalog: &Path) -> Result<Option<Component>> {
    let source = &resolved.source;
    let (name, version, reference) = if let Some(chart) = &source.chart {
        (
            chart.clone(),
            source.revision.clone(),
            distribution(&source.repository),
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

/// A chart repository or an OCI registry, written as in `app.yaml`, as the
/// reference a chart is pulled from.
fn distribution(repository: &str) -> ExternalReference {
    let url = if repository.contains("://") {
        repository.to_owned()
    } else {
        format!("oci://{repository}")
    };
    ExternalReference {
        kind: ReferenceType::Distribution,
        url,
    }
}

/// The file of the level that sets the leaf at `pointer` of the effective
/// configuration.
fn declared_in(provenance: &BTreeMap<String, String>, pointer: &str) -> Property {
    Property::new(
        "trlctl:declared",
        provenance.get(pointer).cloned().unwrap_or_default(),
    )
}

/// One component per chart the instance declares, with the file declaring
/// its version.
fn declared_charts(
    id: &str,
    declared: &Declared,
    provenance: &BTreeMap<String, String>,
) -> Vec<Component> {
    declared
        .charts
        .iter()
        .map(|(name, chart)| {
            let mut component = Component::new(ComponentType::Application, name);
            component.bom_ref = Some(format!("{id}#chart:{name}"));
            component.version = Some(chart.version.clone());
            component.external_references.push(distribution(&chart.url));
            component.properties = vec![
                Property::new("trlctl:kind", "helm-chart"),
                declared_in(
                    provenance,
                    &format!("/sbom/charts/{}/version", pointer_token(name)),
                ),
            ];
            component
        })
        .collect()
}

#[derive(Deserialize)]
struct ChartMetadata {
    name: String,
    version: String,
}

#[derive(Default)]
struct Use {
    workloads: BTreeSet<String>,
    declared_in: Option<Property>,
}

/// One component per image the instance's workloads run or the instance
/// declares, with the workloads that run it and the file declaring it.
fn images(
    id: &str,
    rendered: &Rendered,
    declared: &Declared,
    provenance: &BTreeMap<String, String>,
) -> Vec<Component> {
    let mut used: BTreeMap<Image, Use> = BTreeMap::new();
    for object in &rendered.objects {
        for reference in workloads::images(object) {
            let Some(image) = Image::parse(reference) else {
                debug!(%id, kind = %object.kind, name = %object.name, "empty image reference");
                continue;
            };
            used.entry(image)
                .or_default()
                .workloads
                .insert(format!("{}/{}", object.kind, object.name));
        }
    }
    for (key, image) in &declared.images {
        used.entry(image.clone()).or_default().declared_in = Some(declared_in(
            provenance,
            &format!("/sbom/images/{}", pointer_token(key)),
        ));
    }
    used.into_iter()
        .map(|(image, used)| {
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
            component.properties = used
                .workloads
                .into_iter()
                .map(|workload| Property::new("trlctl:workload", workload))
                .chain(used.declared_in)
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

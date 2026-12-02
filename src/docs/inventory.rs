//! Reads back the `<cluster>.cdx.json` documents `trlctl sbom` writes, into
//! the `sbom` of each instance of the model.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use tracing::debug;

use super::model::{
    ClusterChart, ClusterImage, ClusterInventory, Export, Instance, Inventory, InventoryChart,
    InventoryImage, LevelFile,
};
use crate::sbom::image::Image;
use crate::validate::unreadable;

const CHART_KIND: &str = "helm-chart";

#[derive(Deserialize)]
struct Bom {
    #[serde(default)]
    components: Vec<Component>,
}

#[derive(Deserialize)]
struct Component {
    #[serde(rename = "type")]
    kind: String,
    #[serde(rename = "bom-ref")]
    bom_ref: Option<String>,
    name: String,
    version: Option<String>,
    #[serde(default, rename = "externalReferences")]
    external_references: Vec<ExternalReference>,
    #[serde(default)]
    properties: Vec<Property>,
    #[serde(default)]
    components: Vec<Component>,
}

#[derive(Deserialize)]
struct ExternalReference {
    url: String,
}

#[derive(Deserialize)]
struct Property {
    name: String,
    value: String,
}

impl Component {
    fn properties<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.properties
            .iter()
            .filter(move |property| property.name == name)
            .map(|property| property.value.as_str())
    }
}

/// Sets the `sbom` of every instance of `model` from the documents in `dir`:
/// a cluster without one has none, since `trlctl sbom` inventories a cluster
/// at a time.
///
/// # Errors
///
/// When a document is unreadable, or when it and the model do not hold the
/// same instances of its cluster: an inventory of another state of the
/// layout would show what that state ran.
pub fn attach(model: &mut Export, dir: &Path) -> Result<()> {
    if !dir.is_dir() {
        bail!(
            "{} is no directory: write the inventory with `trlctl sbom --out {}`",
            dir.display(),
            dir.display()
        );
    }
    let mut clusters: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (id, instance) in &model.instances {
        clusters
            .entry(instance.cluster.as_str())
            .or_default()
            .insert(id.as_str());
    }
    let mut inventories = BTreeMap::new();
    let mut covered = Vec::new();
    for (cluster, ids) in clusters {
        let file = dir.join(format!("{cluster}.cdx.json"));
        let text = match fs::read_to_string(&file) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                debug!(%cluster, file = %file.display(), "no inventory");
                continue;
            }
            Err(error) => return Err(error).with_context(|| unreadable(&file)),
        };
        covered.push(cluster.to_owned());
        let bom: Bom = serde_json::from_str(&text).with_context(|| unreadable(&file))?;
        let mut components: BTreeMap<&str, &Component> = BTreeMap::new();
        for component in &bom.components {
            let id = component.bom_ref.as_deref().unwrap_or_default();
            if !ids.contains(id) {
                bail!(stale(
                    &file,
                    &format!("has a component `{id}` the layout has no instance of on `{cluster}`")
                ));
            }
            components.insert(id, component);
        }
        for (id, instance) in ids
            .iter()
            .filter_map(|id| Some((*id, model.instances.get(*id)?)))
        {
            let Some(component) = components.get(id) else {
                bail!(stale(
                    &file,
                    &format!("has no component for the instance `{id}`")
                ));
            };
            inventories.insert(id.to_owned(), inventory(id, component, instance, &file)?);
        }
        debug!(%cluster, file = %file.display(), "inventory read");
    }
    for (id, inventory) in inventories {
        if let Some(instance) = model.instances.get_mut(&id) {
            instance.sbom = Some(inventory);
        }
    }
    for cluster in &covered {
        let summary = summary(model, cluster);
        if let Some(entry) = model.platform.clusters.get_mut(cluster) {
            entry.sbom = Some(summary);
        }
    }
    model.inventoried_clusters = Some(covered);
    Ok(())
}

/// An image by name, tag and digest.
type ImageKey<'a> = (&'a str, Option<&'a str>, Option<&'a str>);

/// Every chart and image the instances of `cluster` run, each once.
fn summary(model: &Export, cluster: &str) -> ClusterInventory {
    let mut charts: BTreeMap<(&str, &str, &str), BTreeSet<&str>> = BTreeMap::new();
    let mut images: BTreeMap<ImageKey, BTreeSet<&str>> = BTreeMap::new();
    for (id, instance) in &model.instances {
        let Some(inventory) = instance
            .sbom
            .as_ref()
            .filter(|_| instance.cluster == cluster)
        else {
            continue;
        };
        for chart in &inventory.charts {
            charts
                .entry((&chart.name, &chart.version, &chart.url))
                .or_default()
                .insert(id);
        }
        for image in &inventory.images {
            images
                .entry((&image.name, image.tag.as_deref(), image.digest.as_deref()))
                .or_default()
                .insert(id);
        }
    }
    let ids = |instances: BTreeSet<&str>| instances.into_iter().map(str::to_owned).collect();
    ClusterInventory {
        charts: charts
            .into_iter()
            .map(|((name, version, url), instances)| ClusterChart {
                name: name.to_owned(),
                version: version.to_owned(),
                url: url.to_owned(),
                instances: ids(instances),
            })
            .collect(),
        images: images
            .into_iter()
            .map(|((name, tag, digest), instances)| ClusterImage {
                name: name.to_owned(),
                tag: tag.map(str::to_owned),
                digest: digest.map(str::to_owned),
                instances: ids(instances),
            })
            .collect(),
    }
}

fn stale(file: &Path, what: &str) -> String {
    format!(
        "{} {what}: it inventories another state of the layout; write it again with `trlctl sbom`",
        file.display()
    )
}

fn inventory(
    id: &str,
    component: &Component,
    instance: &Instance,
    file: &Path,
) -> Result<Inventory> {
    let mut inventory = Inventory::default();
    for part in &component.components {
        let declared_in = match part.properties("trlctl:declared").next() {
            Some(path) => Some(level_file(instance, path).ok_or_else(|| {
                anyhow::anyhow!(stale(
                    file,
                    &format!("names `{path}`, which no level of `{id}` reads")
                ))
            })?),
            None => None,
        };
        if part
            .properties("trlctl:kind")
            .any(|kind| kind == CHART_KIND)
        {
            inventory.charts.push(InventoryChart {
                name: part.name.clone(),
                version: part.version.clone().unwrap_or_default(),
                url: part
                    .external_references
                    .first()
                    .map(|reference| reference.url.clone())
                    .unwrap_or_default(),
                declared_in,
            });
        } else if part.kind == "container" {
            let reference = part
                .bom_ref
                .as_deref()
                .and_then(|bom_ref| bom_ref.split_once('#'))
                .map_or(part.name.as_str(), |(_, reference)| reference);
            let Some(image) = Image::parse(reference) else {
                continue;
            };
            inventory.images.push(InventoryImage {
                name: image.name(),
                tag: image.tag,
                digest: image.digest,
                workloads: part
                    .properties("trlctl:workload")
                    .map(str::to_owned)
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect(),
                declared_in,
            });
        }
    }
    inventory
        .charts
        .sort_by_key(|chart| chart.declared_in.is_some());
    inventory
        .images
        .sort_by(|a, b| (&a.name, &a.tag, &a.digest).cmp(&(&b.name, &b.tag, &b.digest)));
    Ok(inventory)
}

/// The level of the instance whose `app.yaml` is at `path`.
fn level_file(instance: &Instance, path: &str) -> Option<LevelFile> {
    instance
        .config
        .history
        .values()
        .flatten()
        .find(|step| step.file == path)
        .map(|step| LevelFile {
            level: step.level,
            path: path.to_owned(),
        })
}

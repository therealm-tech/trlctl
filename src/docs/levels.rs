//! The `levels` template function: the four level directories an instance
//! stacks, and the files of each that set something for it.

use std::collections::BTreeSet;

use serde_json::{Value, json};

/// The levels, least specific first, as the model names them.
const LEVELS: [&str; 4] = ["catalogue", "env", "clusterApp", "instance"];

/// The levels of `instance`, an instance of the model, whose catalogue app
/// is `app`: for each, its `level`, the `name` a reader knows it by, the
/// `role` and `dir` of its directory (ending with `/`), the `files` of it that
/// set a value, a values file or plain manifests (`extra-manifests/`,
/// `manifests/`), sorted, and whether it is `documented`. Like a catalogue
/// value a more specific level overrides, `extra-manifests/` is listed for an
/// instance that leaves it out.
pub fn levels(instance: &Value, app: &Value) -> Value {
    let field = |key: &str| {
        instance
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
    };
    let (cluster, env, app_name, name) = (
        field("cluster"),
        field("env"),
        field("app"),
        field("instance"),
    );
    let app_dir = format!("apps/{app_name}/");
    let instance_dir = format!("clusters/{cluster}/envs/{env}/apps/{app_name}/{name}/");
    let places = [
        ("catalogue", "catalog", app_dir.clone()),
        (env, "platform", format!("envs/{env}/apps/{app_name}/")),
        (
            cluster,
            "platform",
            format!("clusters/{cluster}/apps/{app_name}/"),
        ),
        (name, "platform", instance_dir.clone()),
    ];
    let mut files = files_by_level(instance, &instance_dir);
    if !array(app, "extraManifests").is_empty() || app["extraManifestsKustomization"].is_string() {
        files[0].insert(format!("{app_dir}extra-manifests/"));
    }
    let levels: Vec<Value> = LEVELS
        .iter()
        .zip(places)
        .zip(files)
        .map(|((level, (label, role, dir)), files)| {
            json!({
                "level": level,
                "name": label,
                "role": role,
                "dir": dir,
                "files": files.into_iter().collect::<Vec<_>>(),
                "documented": documented(instance, level),
            })
        })
        .collect();
    Value::from(levels)
}

fn files_by_level(instance: &Value, instance_dir: &str) -> [BTreeSet<String>; 4] {
    let mut files: [BTreeSet<String>; 4] = Default::default();
    let mut add = |level: Option<&str>, file: Option<&str>| {
        let index = level.and_then(|level| LEVELS.iter().position(|l| *l == level));
        if let (Some(index), Some(file)) = (index, file) {
            files[index].insert(file.to_owned());
        }
    };
    let resolved = instance.get("config").into_iter().chain(
        instance
            .get("bindings")
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|bindings| bindings.values()),
    );
    for history in resolved.filter_map(|r| r.get("history").and_then(Value::as_object)) {
        for step in history.values().filter_map(Value::as_array).flatten() {
            add(
                step.get("level").and_then(Value::as_str),
                step.get("file").and_then(Value::as_str),
            );
        }
    }
    for file in array(instance, "valuesFiles") {
        add(
            file.get("level").and_then(Value::as_str),
            file.get("path").and_then(Value::as_str),
        );
    }
    if !array(instance, "manifests").is_empty() {
        add(Some("instance"), Some(&format!("{instance_dir}manifests/")));
    }
    files
}

fn documented(instance: &Value, level: &str) -> bool {
    array(instance, "documentation").iter().any(|entry| {
        entry.get("level").and_then(Value::as_str) == Some(level)
            && entry.get("documentation").is_some_and(|d| {
                d.get("readme").is_some_and(|r| !r.is_null()) || !array(d, "docs").is_empty()
            })
    })
}

fn array<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::levels;

    #[test]
    fn lists_the_files_each_level_sets_for_the_instance() {
        let instance = json!({
            "cluster": "lab", "env": "prod", "app": "web", "instance": "blue",
            "config": { "history": { "/revision": [
                { "file": "apps/web/app.yaml", "level": "catalogue", "value": "1" },
                { "file": "clusters/lab/envs/prod/apps/web/blue/app.yaml", "level": "instance", "value": "2" },
            ] } },
            "bindings": { "argocd": { "history": { "/project": [
                { "file": "apps/web/argocd.yaml", "level": "catalogue", "value": "default" },
            ] } } },
            "valuesFiles": [
                { "level": "catalogue", "path": "apps/web/values.yaml" },
                { "level": "clusterApp", "path": "clusters/lab/apps/web/values.yaml" },
            ],
            "extraManifests": [],
            "manifests": ["clusters/lab/envs/prod/apps/web/blue/manifests/role/a.yaml"],
            "documentation": [
                { "level": "env", "documentation": { "readme": { "path": "envs/prod/apps/web/README.md" }, "docs": [] } },
                { "level": "instance", "documentation": { "readme": null, "docs": [] } },
            ],
        });
        let app = json!({ "extraManifests": ["apps/web/extra-manifests/policy.yaml"] });
        let levels = levels(&instance, &app);
        let view: Vec<_> = levels
            .as_array()
            .unwrap()
            .iter()
            .map(|level| {
                (
                    level["name"].as_str().unwrap().to_owned(),
                    level["dir"].as_str().unwrap().to_owned(),
                    level["files"].clone(),
                    level["documented"].as_bool().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            view,
            [
                (
                    "catalogue".to_owned(),
                    "apps/web/".to_owned(),
                    json!([
                        "apps/web/app.yaml",
                        "apps/web/argocd.yaml",
                        "apps/web/extra-manifests/",
                        "apps/web/values.yaml"
                    ]),
                    false
                ),
                (
                    "prod".to_owned(),
                    "envs/prod/apps/web/".to_owned(),
                    json!([]),
                    true
                ),
                (
                    "lab".to_owned(),
                    "clusters/lab/apps/web/".to_owned(),
                    json!(["clusters/lab/apps/web/values.yaml"]),
                    false
                ),
                (
                    "blue".to_owned(),
                    "clusters/lab/envs/prod/apps/web/blue/".to_owned(),
                    json!([
                        "clusters/lab/envs/prod/apps/web/blue/app.yaml",
                        "clusters/lab/envs/prod/apps/web/blue/manifests/"
                    ]),
                    false
                ),
            ]
        );
        assert_eq!(levels[0]["role"], "catalog");
        assert_eq!(levels[3]["level"], "instance");
    }

    #[test]
    fn lists_a_kustomize_extra_manifests_on_the_catalogue_level() {
        let instance = json!({ "cluster": "lab", "env": "prod", "app": "web", "instance": "blue" });
        let app = json!({
            "extraManifests": [],
            "extraManifestsKustomization": "apps/web/extra-manifests/kustomization.yaml",
        });

        let levels = levels(&instance, &app);

        assert_eq!(levels[0]["files"], json!(["apps/web/extra-manifests/"]));
    }
}

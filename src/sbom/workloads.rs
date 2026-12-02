//! The container images of the workloads an instance deploys.

use serde_json::Value;

use crate::render::Object;

const CONTAINER_LISTS: [&str; 3] = ["initContainers", "containers", "ephemeralContainers"];

/// The pod spec of `object`, for the workload kinds whose pods the inventory
/// reads; `None` for any other object.
fn pod_spec(object: &Object) -> Option<&Value> {
    let path: &[&str] = match (object.group(), object.kind.as_str()) {
        ("", "Pod") => &["spec"],
        ("apps", "Deployment" | "StatefulSet" | "DaemonSet" | "ReplicaSet") | ("batch", "Job") => {
            &["spec", "template", "spec"]
        }
        ("batch", "CronJob") => &["spec", "jobTemplate", "spec", "template", "spec"],
        _ => return None,
    };
    path.iter()
        .try_fold(&object.manifest, |value, key| value.get(key))
}

/// The `image` of every container of `object`'s pod spec, in the order the
/// spec lists them.
#[must_use]
pub fn images(object: &Object) -> Vec<&str> {
    let Some(spec) = pod_spec(object) else {
        return Vec::new();
    };
    CONTAINER_LISTS
        .iter()
        .filter_map(|list| spec.get(list)?.as_array())
        .flatten()
        .filter_map(|container| container.get("image")?.as_str())
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::images;
    use crate::render::Object;

    fn object(api_version: &str, kind: &str, manifest: Value) -> Object {
        Object {
            api_version: api_version.to_owned(),
            kind: kind.to_owned(),
            namespace: None,
            name: "x".to_owned(),
            manifest,
        }
    }

    fn pod_spec() -> Value {
        json!({
            "initContainers": [{"name": "init", "image": "busybox:1"}],
            "containers": [{"name": "app", "image": "app:1"}, {"name": "sidecar", "image": "proxy:2"}],
            "ephemeralContainers": [{"name": "debug", "image": "debug:3"}]
        })
    }

    const ALL: [&str; 4] = ["busybox:1", "app:1", "proxy:2", "debug:3"];

    fn templated(api_version: &str, kind: &str) -> Object {
        object(
            api_version,
            kind,
            json!({"spec": {"template": {"spec": pod_spec()}}}),
        )
    }

    #[test]
    fn reads_a_pod() {
        assert_eq!(
            images(&object("v1", "Pod", json!({"spec": pod_spec()}))),
            ALL
        );
    }

    #[test]
    fn reads_a_deployment() {
        assert_eq!(images(&templated("apps/v1", "Deployment")), ALL);
    }

    #[test]
    fn reads_a_stateful_set() {
        assert_eq!(images(&templated("apps/v1", "StatefulSet")), ALL);
    }

    #[test]
    fn reads_a_daemon_set() {
        assert_eq!(images(&templated("apps/v1", "DaemonSet")), ALL);
    }

    #[test]
    fn reads_a_replica_set() {
        assert_eq!(images(&templated("apps/v1", "ReplicaSet")), ALL);
    }

    #[test]
    fn reads_a_job() {
        assert_eq!(images(&templated("batch/v1", "Job")), ALL);
    }

    #[test]
    fn reads_a_cron_job() {
        let manifest =
            json!({"spec": {"jobTemplate": {"spec": {"template": {"spec": pod_spec()}}}}});
        assert_eq!(images(&object("batch/v1", "CronJob", manifest)), ALL);
    }

    #[test]
    fn reads_no_other_kind_nor_a_workload_of_another_group() {
        assert_eq!(images(&templated("v1", "ConfigMap")), Vec::<&str>::new());
        assert_eq!(
            images(&templated("example.com/v1", "Deployment")),
            Vec::<&str>::new()
        );
        assert_eq!(images(&object("v1", "Pod", json!({}))), Vec::<&str>::new());
    }
}

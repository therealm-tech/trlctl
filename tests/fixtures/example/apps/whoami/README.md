# whoami

A small HTTP service that answers each request with what it knows about the
request and the pod serving it. It checks that a workload gets scheduled and
answers through its Service.

Its namespace denies ingress to its pods, except from the same namespace and
to their HTTP port: the NetworkPolicies under `extra-manifests/` ship with
the chart to every instance.

When it does not answer, see [troubleshooting](docs/troubleshooting.md).

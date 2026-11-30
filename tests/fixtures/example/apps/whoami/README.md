# whoami

A small HTTP service that answers each request with what it knows about the
request and the pod serving it. It checks that a workload gets scheduled and
answers through its Service.

Its namespace denies ingress to its pods, except from the same namespace,
and to their HTTP port from the namespaces labelled `example.com/ingress:
"true"`. Every instance deploys these NetworkPolicies, from
`extra-manifests/`, unless its env or cluster turns them off.

When it does not answer, see [troubleshooting](docs/troubleshooting.md).

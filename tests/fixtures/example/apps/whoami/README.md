# whoami

A small HTTP service that answers each request with what it knows about the
request and the pod serving it. It checks that a workload gets scheduled and
answers through its Service.

When it does not answer, see [troubleshooting](docs/troubleshooting.md).

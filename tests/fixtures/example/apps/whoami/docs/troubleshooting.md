# Troubleshooting whoami

- **No pod is ready.** The namespace enforces the restricted Pod Security
  profile in staging and production: `kubectl get events -n <namespace>`
  shows the pod spec it rejected.
- **The Service answers nothing.** Its selector must match the labels of the
  Deployment's pods: `kubectl get endpoints whoami -n <namespace>` lists
  none when they differ.

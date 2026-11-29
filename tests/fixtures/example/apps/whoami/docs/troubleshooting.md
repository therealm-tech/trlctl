# Troubleshooting whoami

- **No pod is ready.** Wherever its namespace keeps the restricted Pod
  Security label of the catalogue, a pod spec that breaks the profile is
  rejected: `kubectl get events -n <namespace>` shows it.
- **The Service answers nothing.** Its selector must match the labels of the
  Deployment's pods: `kubectl get endpoints whoami -n <namespace>` lists
  none when they differ.

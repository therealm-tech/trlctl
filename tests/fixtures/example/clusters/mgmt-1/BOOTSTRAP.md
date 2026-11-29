# Bootstrapping Argo CD on mgmt-1

1. Install Argo CD in the `argocd` namespace of mgmt-1.
2. Register nonprod-1 and prod-eu-1 with Argo CD, each through a cluster
   `Secret` named after its directory under `clusters/`.
3. Apply `root.yaml` once, from the layout root:

   ```sh
   kubectl apply -f clusters/mgmt-1/root.yaml
   ```

From then on, Argo CD manages its own installation and the root
`Application` of every cluster through the `bootstrap` `Application`.

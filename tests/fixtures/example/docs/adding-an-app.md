# Adding an app

1. Create `apps/<app>/app.yaml` with its source: a `chart` from a registry,
   or a `path` under `apps/<app>/`.
2. Create `apps/<app>/argocd.yaml` with its Argo CD `project`, and the sync
   options and namespace metadata it needs: no cluster here sets a default
   project.
3. Put what every instance needs and the source does not render, such as
   its NetworkPolicies, under `apps/<app>/extra-manifests/`: plain
   manifests, deployed alongside the source. One that carries no namespace
   lands in the namespace of each instance.
4. Describe it in `apps/<app>/README.md`, without anything specific to an env
   or a cluster: the catalogue is shared by every cluster.
5. Deploy it by creating
   `clusters/<cluster>/envs/<env>/apps/<app>/<instance>/app.yaml`, empty when
   the catalogue's configuration is enough.

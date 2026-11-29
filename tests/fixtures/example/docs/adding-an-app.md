# Adding an app

1. Create `apps/<app>/app.yaml` with its source: a `chart` from a registry,
   or a `path` under `apps/<app>/`.
2. Describe it in `apps/<app>/README.md`, without anything specific to an env
   or a cluster: the catalogue is shared by every cluster.
3. Deploy it by creating
   `clusters/<cluster>/envs/<env>/apps/<app>/<instance>/app.yaml`, empty when
   the catalogue's configuration is enough.

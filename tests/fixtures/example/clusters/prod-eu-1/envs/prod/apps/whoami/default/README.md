# whoami in production

Scales with its HorizontalPodAutoscaler, so Argo CD ignores the replica
count of the Deployment. The PodDisruptionBudget keeps two pods serving while
nodes are drained.

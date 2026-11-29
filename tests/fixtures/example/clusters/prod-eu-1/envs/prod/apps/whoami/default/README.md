# whoami in production

Scales with its HorizontalPodAutoscaler, so Argo CD ignores the replica
count of the Deployment. The PodDisruptionBudget keeps one pod serving while
nodes are drained.

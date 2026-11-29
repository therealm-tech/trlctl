# team-network-policies

Isolates each team's namespace: its pods accept ingress traffic only from
namespaces of the same team. The teams and the label they share come from
`lib/team.libsonnet`.

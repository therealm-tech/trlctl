# dev

Where changes land first, on nonprod-1. Nothing deployed in it is expected
to stay up.

Its instances of `whoami` leave out the NetworkPolicies of the catalogue, so
that a pod of any namespace can reach them while debugging.

### Added

- An environment's container can join a user-defined This PC Docker
  bridge after approval. Settings lists remembered network grants and
  lets you revoke them per environment. The review shows which services
  a container can reach, and Luna scopes join grants to the network's
  Docker ID and prefixes container DNS names on joined networks. Compose
  can discover an external network after approval, with only the
  environment's own endpoints visible. Joins refuse DNS name collisions,
  and start and restart requests recheck the recorded network IDs.

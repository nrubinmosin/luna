### Fixed

- In a Docker environment, `docker pull`, `docker run` and Compose accept an
  image pinned by digest, such as `name:tag@sha256:...`, instead of refusing
  it as an invalid image name. The pull writes no tag, so the environment
  gains no claim on the tag in the name.

### Security

- An environment can no longer remove an image that This PC or another
  environment pinned by digest. Removing the environment's own tag of such
  an image used to delete the pin too. Remove these images from This PC.

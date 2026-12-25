### None

The Docker guard this removes was never on in a release: the Docker API proxy has long done its work. CI does not run the Docker environment acceptance, whose scripts this changes, so the author runs it on a Windows PC with Docker Desktop before the merge.

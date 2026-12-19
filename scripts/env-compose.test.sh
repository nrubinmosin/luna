# An ordinary Compose project through an environment's Docker proxy, with the
# Compose the image ships: two networks, a published loopback port, a
# healthcheck another service waits for, ten named volumes, a tmpfs, and a
# recreated container, which Compose renames before its first start.
# $1: a local image with /bin/sh and BusyBox or Bash, $2: the run's name,
# $3...: labels (key=value) on everything made here.
set -euo pipefail
IMAGE=$1 PROJECT=$2-stack
shift 2
labels=$(printf '"%s",' "$@")
dir=$(mktemp -d)
compose() { timeout 60 docker compose -p "$PROJECT" -f "$dir/compose.yaml" "$@"; }
cleanup() {
    compose down -v --timeout 1 || :
    rm -r "$dir"
}
trap cleanup EXIT
write() {
    cat > "$dir/compose.yaml" <<YAML
x-labels: &labels [${labels%,}]
services:
  db:
    image: $IMAGE
    entrypoint: ["/bin/sh", "-c", "touch /v1/ready; exec sleep 180"]
    stop_grace_period: 1s
    environment: {ROUND: "$1"}
    labels: *labels
    ports: ["127.0.0.1::8080"]
    networks: [front, back]
    healthcheck: {test: ["CMD", "test", "-e", "/v1/ready"], interval: 1s, timeout: 5s, retries: 20}
    volumes: [$(printf 'v%s:/v%s,' 1 1 2 2 3 3 4 4 5 5 6 6 7 7 8 8 9 9 10 10)]
  app:
    image: $IMAGE
    entrypoint: ["/bin/sh", "-c", "grep -q . /etc/resolv.conf && getent hosts db && grep -q ' /memory tmpfs ' /proc/mounts && echo reached; exec sleep 180"]
    stop_grace_period: 1s
    labels: *labels
    networks: [back]
    tmpfs: ["/memory:size=16m"]
    depends_on: {db: {condition: service_healthy}}
networks:
  front: {labels: *labels}
  back: {labels: *labels}
volumes:
$(printf '  v%s: {labels: *labels}\n' 1 2 3 4 5 6 7 8 9 10)
YAML
}
write first
compose up -d --pull never
for _ in {1..50}; do
    if compose logs app | grep -q reached; then break; fi
    sleep .2
done
compose logs app | grep reached
compose port db 8080 | grep -E '^127\.0\.0\.1:[0-9]+$'
test "$(compose ps -q | wc -l)" = 2
test "$(docker volume ls -q --filter "label=com.docker.compose.project=$PROJECT" | wc -l)" = 10
first=$(compose ps -q db)
write second
compose up -d --pull never
second=$(compose ps -q db)
test "$first" != "$second"
test "$(docker inspect -f '{{.Name}} {{.State.Running}}' "$second")" = "/$PROJECT-db-1 true"
compose stop --timeout 1
compose start
test "$(docker inspect -f '{{.State.Running}}' "$second")" = true
compose down -v --timeout 1
for list in 'ps -aq' 'volume ls -q' 'network ls -q'; do
    # shellcheck disable=SC2086
    left=$(docker $list --filter "label=com.docker.compose.project=$PROJECT")
    test -z "$left"
done
echo 'Compose project passed'

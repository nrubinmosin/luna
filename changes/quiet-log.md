### Fixed

- Luna keeps ordinary quit and restart messages out of its fault diagnostics
  and records confirmed Windows shutdown for its detached core.
- Docker environment polling avoids a redundant container lookup. Guest
  accounts reload when the link connects, and the log describes engine
  outages once when a guest is expected to run. An open attachment checks
  for guest faults after Docker returns.
- Slow settings saves distinguish lock acquisition from the write, and
  typing diagnostics identify time spent waiting for CLI output.
- Persistent guest attachment failures and interrupted helpers that stay
  stopped warn. A retryable attachment failure can take about 46 seconds
  to warn. The window allows up to 250 ms for the shutdown notice before
  reattaching. Control admission contention stays quiet for 60 seconds
  after a successful operation. Restart progress, including the automatic
  restart countdown, reports at INFO.

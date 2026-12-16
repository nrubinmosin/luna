### Changed

- Work in a Docker environment keeps the PC awake and delays scheduled
  power actions. Power names the sessions and any targets Luna cannot check.
  Typing in a guest pane during final checks cancels the attempt and
  prompts you to retype.
- Tray Quit ends sessions in connected environments before This PC and
  leaves the containers running. Check `luna.log` for unconfirmed stops.

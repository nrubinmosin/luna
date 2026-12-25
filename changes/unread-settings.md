### Fixed

- When Luna's settings file cannot be read as Luna starts, no chat or helper
  starts and no account is offered until it can be. Before, Luna went on with
  its defaults: helpers could run on accounts closed to them, more of them than
  allowed, with skills kept from them. A line across the top of the board says
  what is wrong with the file, with **Open the file** and **Try again**, and work
  starts by itself once the file is repaired. If the damaged file is moved away
  or deleted, Luna asks before it goes on with its defaults, after a restart too,
  and a file that goes while Luna runs no longer resets the settings.

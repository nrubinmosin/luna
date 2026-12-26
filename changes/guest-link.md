### Fixed

- A Library that an environment takes long to write no longer cuts Luna's
  link to it, and no longer holds up its activity, a stop or keep awake.
- **Remove** of an environment no longer comes into the middle of a Library
  delivery, after which its Library edits could not be saved. It says that Luna
  is still writing the Library there.
- One missed answer from an environment is no longer a warning in the log.
  A second one is, and the log says what kind of failure it was.
- The offer to update an environment no longer goes missing after an update
  that was taken back.
- Where **Stop**, **Update** or **Remove** of an environment fails, the message
  puts what the environment itself reported in quotes, such as the name of a
  program that holds it, apart from what Luna says.
- On Linux, a program of a helper whose first thread has ended while others
  still work ends with the helper like any other.

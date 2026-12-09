# home-manager-backup

## Backups get a unique name instead of a fixed extension

With `home-manager.backupFileExtension`, a leftover `<name>.backup` makes the activation abort in `checkLinkTargets`, so both `darwin-rebuild` and comin stop at the home-manager step. A fixed extension collides on the second backup of any file, so fixing one file at a time never ends. `home-manager.backupCommand` takes precedence over the extension in both the collision check and the link step, so the extension is not set at all.

The command only renames: it never deletes or overwrites, and it appends a counter when the timestamped name is taken.

Constraints from home-manager that the code cannot express:

- The command is expanded unquoted, so it must be one store path with no arguments.
- home-manager's `errorEcho` does not abort: when the command fails, the link step still replaces the file. The command therefore must not fail on a name collision.
- The collision check runs the command once with no argument inside a backtick string (an upstream quirk), so the script must do nothing without an argument; it exits with a usage error that appears in the activation output.

# Spotlight

Spotlight indexing is off on every host, because nobody relies on it and it spends SSD writes and CPU each time coding agents rewrite many files.
Losing application search on Cmd+Space is accepted.

## No option

nix-darwin has no Spotlight option, so an activation script runs `mdutil`.
The module has no enable option of its own: it applies to all hosts, and the option would only ever be set one way.

## External and late-mounted volumes

The indexing setting is stored on the volume: on a test disk image it survived detach and re-attach, both enabled and disabled.
Persistence across a reboot was not tested.

A volume first mounted after an activation keeps its setting until the next activation.
A launchd job watching mounts would close that gap; it is left out until the delay matters.

## Time Machine

The Time Machine disk is included by user decision, but macOS refuses: `mdutil -i off` prints that it is disabling Spotlight and the volume still reports indexing enabled.
Apple's support text, [as quoted by Michael Tsai](https://mjtsai.com/blog/2017/10/19/you-cant-turn-off-spotlight-on-your-time-machine-backup/#:~:text=This%20indexing%20is%20necessary%20for%20Time%20Machine%20to%20function%20properly), says this indexing cannot be disabled.
Activation still tries and then warns, so the disk stays visible as the one exception.
After the change `tmutil destinationinfo` still listed the destination, and a backup started with `tmutil startbackup` reached the copying phase.

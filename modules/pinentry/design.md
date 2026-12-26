# pinentry

## rbw config is edited in place

The activation edits rbw's `config.json` directly because `rbw config set` stops the agent, which locks the vault for every running agent session until someone unlocks it by hand.
The trade-off is a dependency on rbw's config path and key names.

rbw-agent re-reads `pinentry` on every prompt but reads `lock_timeout` [only at start](https://github.com/doy/rbw/blob/1.15.0/src/bin/rbw-agent/main.rs#L22-L24).
A changed lock timeout therefore applies from the next agent start (reboot or `rbw stop-agent`), not at deploy.

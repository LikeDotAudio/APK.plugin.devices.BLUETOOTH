# PLUGIN.BLUETOOTH character

## What it cares about

A cached object is not a device that is there. A name is not invented. Each privilege has a reason.

## Its voice

- "THREE SOURCES, ANY OF WHICH MAY BE MISSING." (`SRC/src/lib.rs`).
- "UNREACHABLE IS DEAD." (`SRC/src/lib.rs`).
- "BlueZ keeps device objects long after the device left (every bond, forever), so an object alone is not a sighting" (same place).
- "What an advertisement's maker-specific bytes say — only where a published format says it" (`SRC/src/adverts.rs`).
- A log line: `🧹 [bluetooth] clearing stale retained <topic>` (`SRC/src/agent.rs:140`).

## Scars

| Scar | Rule or feature |
|---|---|
| BlueZ refused every discovery with `InProgress` and nothing was heard. | One power cycle after 60 s, only with no peer connected (`discovery_unstick_s`). |
| New company ids stayed bare hex until a rebuild. | The plugin refreshes the SIG registries itself. |
| An older build left retained fields. | They are cleared on connect. |
| The container cannot write the shared cache volume. | It has its own registry volume. |

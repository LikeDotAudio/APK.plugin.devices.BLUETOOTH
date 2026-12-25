# PLUGIN.BLUETOOTH development ideas

Directions that the code and history show. Work items are only in the monorepo `roadmap.htm`; the code cites `ROAD-3437`, `ROAD-3478`, `ROAD-3634`, `ROAD-3635`, `ROAD-3636`, `ROAD-3663` and `ROAD-3758`.

- **Port from Python to Rust, same contract.** The controller leaves of the old script are kept one for one.
- **Heard, not listed.** Presence comes from a moving RSSI, a connection or a raw advertisement.
- **Decode only what is published.** Apple and Fast Pair bytes are read as far as public documents allow; the rest stays raw.
- **Registries live at run time.** A compiled table gives a start, and a file from the SIG replaces it.

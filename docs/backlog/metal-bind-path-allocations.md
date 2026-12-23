# Metal frames are CPU-bound on the bind path

2026-09-11

An M3 Pro profile of headless lantern at 720p: about 1.16 ms of GPU a frame
against 3.9 to 6.9 ms of wall, `malloc` 33% of samples, and the hottest
`crcbl-mtl` code is `close_open` and `binding::apply`. `BindCache` is made anew
per encoder and `entry` grows each table on first use, so every encoder
allocates again. Size the tables from the pipeline layout (`plan_layout` bounds
it) or keep them across encoders. Nothing was changed.

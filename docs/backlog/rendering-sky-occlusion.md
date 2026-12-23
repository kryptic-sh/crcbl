# The sky light has no occlusion

2026-10-29

Reported by EW, who wants to be told when it lands. An indoor surface is lit by,
and reflects, open sky in both the specular and the diffuse term, so no material
setting is a clean stopgap. It needs a sky-visibility term for both, from the
probes' visibility maps or an AO-style bent cone. EW also saw a held gun lit
lighter and bluer than the same steel on a table with reflections off; probably
probes and sky sampled at the held position, not verified.

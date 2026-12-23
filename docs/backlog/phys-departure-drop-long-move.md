# A move ending past a rounded edge's reach falls from the top

2026-10-26

`CharacterController::departure_drop` brings a move that ends over an edge's
rounding down to where shorter moves left it. A move ending more than a radius
past the edge reaches no rounding, so the character stays at the top's height.
EW cuts its updates where `grounded` turns false and does not see it.

A sweep back along the move that finds the edge it left, and drops to that
edge's departure height, would close it. Worth doing only if a caller hits it.
Declined: dropping on every lost support, since a character whose floor is
removed must keep the whole fall (EW tests that).

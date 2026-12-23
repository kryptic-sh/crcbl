# The forward shader still spills on ANV

2026-10-27

On Intel under Mesa the forward fragment stage is built at SIMD8 only and spills
registers. The area light's specular LTC call and the probe grid are the largest
shares left. [Trials not to repeat](../notes/rendering.md); ANV's code
generation swings widely on small source changes, so time a change (with
`INTEL_DEBUG=fs` for why), never infer it from instruction counts.

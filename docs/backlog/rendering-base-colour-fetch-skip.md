# The base-colour page fetch skip is still owed

2026-09-11

`mro_texel` and `emissive_texel` skip the page fetch with `SampleGrad`; the
base-colour page keeps an implicit `Sample`, because explicit gradients lose
anisotropic filtering on lavapipe (`tiling_e2e`'s grazing floor reads 8.0 at 8x
against 8.0 at 1x). It returns by showing that is a driver defect, or with a
form that keeps the implicit `Sample` and still skips. See
[the Metal material sampling record](../notes/metal-material-sampling.md).

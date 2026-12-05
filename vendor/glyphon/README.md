Vendored from [Glyphon 0.12.0](https://crates.io/crates/glyphon/0.12.0).

The local shader uses a separate fragment input structure. This keeps the
vertex position invariant and avoids emitting an invariant fragment input,
which OpenGL ES shader compilers reject.

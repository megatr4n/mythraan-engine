# Changelog

## Unreleased

- ECS entity generations start at 1 (previously 0). On x86-64,
  `Option<Entity>` occupies 8 bytes (previously 12).
- `SparseSet` debug output shows occupied slots as `(dense_index, generation)`
  and empty slots as `None`.
- Restored the four-argument `WriteQuery` dense-visit call. Dense traversal
  hooks are hidden from the generated API documentation.

- GPU queries `Gpu::capabilities()` and `Gpu::retired_resource_count()`
  return `Result<Capabilities, GpuError>` and `Result<usize, GpuError>`,
  respectively. Handle or propagate their errors.

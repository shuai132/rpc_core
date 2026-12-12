# AGENTS.md

Guidance for coding agents working on `rpc_core`.

## Repository layout

- `include/rpc_core/`: header-only C++14 RPC core and binary serialization (`test/` for C++ tests).
- `rust/`: Rust `rpc-core` crate (optional `net` feature for Tokio TCP).
- Keep C++ and Rust core protocol/lifecycle semantics aligned unless a change is explicitly language-specific.

## Design principles & non-goals

- **Minimal protocol core**: Only implement the RPC protocol, dispatch, request lifecycle, and serialization. Keep transport I/O, timers, and schedulers injected by callers. Do not add non-STL dependencies to the C++ core.
- **Explicit over implicit**:
  - Do not throw exceptions in C++ core RPC paths; report errors through `result` / `finally_t` (`FinallyType` in Rust).
  - Do not add hidden session handshakes, automatic reply caching/replay, or delivery acknowledgements. Transport adapters explicitly choose reconnect (`set_ready`) vs. new logical session (`reset_session`).
  - Do not add internal threads or mutexes. C++ core assumes caller-managed concurrency; Rust core is single-threaded (`Rc`/`RefCell`).
- **Simple data structures & predictable cost**:
  - Prefer small, direct structures over extra indexing containers or complex heuristics. For example, `dispose` / `Dispose` intentionally uses append-only `push_back`/`push` of weak references with explicit `remove()`—do not turn `add()` into an O(n) scan or add hash sets.
  - Avoid unnecessary copies and allocations on hot paths (reserve exact encoded sizes, reuse serialized payloads across calls/retries, skip response serialization for one-way calls).
- **Deterministic lifecycle & reentrant safety**:
  - At most one active call per `request`; snapshot call options on `call()`; invoke `finally` once per accepted call.
  - Detach active call state before running user callbacks (`rsp`, `finally`, `timeout`, `reset`) and retain weak references in timers/callbacks/`dispose`, so callbacks can safely cancel, unsubscribe, reset sessions, destroy owners, or reuse requests.
  - Handle inline/synchronous timer expiry iteratively (no unbounded recursion; `retry(-1)` finishes with `timeout` on inline expiry).
- **Wire format discipline**: Keep C++ serialization compact and dependency-free; do not silently change wire layouts or break framing validation.

## Build & test requirements

Run relevant checks before finishing:

- **C++** (C++14 baseline; C++20 only for `RPC_CORE_FEATURE_CO_ASIO`; CI enforces `-DCMAKE_COMPILE_WARNING_AS_ERROR=ON`):
  ```sh
  cmake -S . -B build -DCMAKE_BUILD_TYPE=Debug -DCMAKE_COMPILE_WARNING_AS_ERROR=ON
  cmake --build build -j && ctest --test-dir build --output-on-failure
  ```
  Also test `-DRPC_CORE_FEATURE_CODER_VARINT=ON` when touching coder or framing code.
- **Rust**:
  ```sh
  cd rust && cargo fmt -- --check && cargo test --all-features
  ```

## Change hygiene

- Keep diffs minimal and scoped to the task; avoid speculative abstractions or unrelated refactors.
- Update `README.md` / `rust/README.md` only when user-facing behavior or contracts actually change.

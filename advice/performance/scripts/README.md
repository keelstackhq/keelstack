# metrics.mjs

Measures performance numbers without any service; writes (or merges into `--out`) one flat JSON.

```
node advice/performance/scripts/metrics.mjs --out metrics.json \
  --gzip js_initial_gzip=dist/assets --gzip lib_gzip=dist/index.js \
  --bytes rust_cli_artifact_bytes=target/release/bosun \
  --time rust_cli_startup_ms='target/release/bosun --version'   # --runs N, default 10
```

Measured here: `js_initial_gzip`, `astro_js_gzip`, `worker_gzip`, `lib_gzip`, `npm_cli_bundle_gzip`, `rust_cli_artifact_bytes`, `tauri_installer_bytes`, `rust_cli_startup_ms`, `npm_cli_startup_ms`.
Need a browser or running service (add to the same JSON from Lighthouse CI or a load tool): `lcp_ms`, `inp_ms`, `cls`, `p99_ms`.
